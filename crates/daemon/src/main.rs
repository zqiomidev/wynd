//! Wynd daemon — the long-running backend process.
//!
//! Owns the protocol backend, export table, metadata store, audit log and the
//! event bus. Serves CLI / GUI over a localhost TCP IPC socket (no UAC needed
//! for local testing). The NFS service can be started/stopped independently of
//! the daemon process.

use std::io::BufReader;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wynd_core::audit::AuditLog;
use wynd_core::bus::EventBus;
use wynd_core::config::{self, AppConfig, LogRotate, StorageStrategy};
use wynd_core::error::ServiceError;
use wynd_core::exports::{normalize_export, validate_export, ExportTable};
use wynd_core::ipc::{self, Request, Response};
use wynd_core::meta;
use wynd_core::metadata::{MetaRecord, MetaStore};
use wynd_core::protocol::{now_ms, ModeStore, NfsProtocolBackend, ProtocolFactory};
use wynd_core::types::{ExportConfig, ExportItem, NfsEvent, NfsVersion};
use wynd_core::{net, paths, ServiceError as CoreError};

/// `[<binary>] message` diagnostics on stderr (captured in daemon.out.log).
macro_rules! dlog {
    ($($arg:tt)*) => {
        eprintln!("[{}] {}", meta::BIN_DAEMON, format_args!($($arg)*))
    };
}

/// Bridges the daemon's persisted chmod metadata into the protocol backend so
/// client-set NFS modes survive a service/daemon restart.
struct DaemonModeStore(Arc<MetaStore>);

impl ModeStore for DaemonModeStore {
    fn get_mode(&self, export_id: &str, file_index: u64) -> Option<u32> {
        self.0
            .get(export_id, file_index)
            .ok()
            .flatten()
            .map(|r| r.nfs_mode)
    }

    fn invalidate(&self, export_id: &str, file_index: u64) {
        let _ = self.0.invalidate(export_id, file_index);
    }
}

struct AppState {
    config: Mutex<AppConfig>,
    table: ExportTable,
    backend: Mutex<Option<Arc<dyn NfsProtocolBackend>>>,
    factory: ProtocolFactory,
    meta: Arc<MetaStore>,
    audit: AuditLog,
    bus: EventBus,
    start_ts: Mutex<Option<Instant>>,
    daemon_start: Instant,
    /// Serialises configuration / export mutations across IPC worker threads.
    /// Without it, concurrent requests can race on `config.json.tmp` and
    /// compute `restart_needed` from a stale snapshot.
    write_lock: Mutex<()>,
}

impl AppState {
    fn new(_port: u16) -> Result<Self> {
        let mut config = AppConfig::load_or_default();
        // A hand-edited or legacy config.json may carry shell metacharacters
        // in the mount args that never went through `sanitize_config`. Fall
        // back to the built-in defaults on load too, so no path can generate
        // an injectable mount command.
        if wynd_core::mount::validate_mount_args(&config.mount_point, &config.mount_options)
            .is_err()
        {
            dlog!("warning: invalid mount args in config.json; using defaults");
            let defaults = AppConfig::default();
            config.mount_point = defaults.mount_point;
            config.mount_options = defaults.mount_options;
        }
        // Materialise the default config on first run so the file is visible and
        // editable without having to change a setting first.
        if !config::config_path().exists() {
            let _ = config.save();
        }
        let table = ExportTable::new();
        table.replace(config.exports.clone());

        let meta = match config.storage_strategy {
            StorageStrategy::Sled => match MetaStore::open_sled(&config::meta_sled_dir()) {
                Ok(s) => s,
                Err(_) => {
                    // sled 损坏兜底：回退到 json，避免启动失败
                    MetaStore::open_json(&config::meta_json_path())?
                }
            },
            StorageStrategy::DebouncedJson => MetaStore::open_json(&config::meta_json_path())?,
        };
        let meta = Arc::new(meta);

        let audit = AuditLog::with_file(
            config.log_max_lines,
            &config::logs_dir(),
            match config.log_rotate {
                LogRotate::Size => config.log_max_bytes,
                _ => 0,
            },
            config.log_rotate == LogRotate::Daily,
            config.log_keep_files,
        )?;

        Ok(Self {
            config: Mutex::new(config),
            table,
            backend: Mutex::new(None),
            factory: ProtocolFactory::new(),
            meta,
            audit,
            bus: EventBus::new(),
            start_ts: Mutex::new(None),
            daemon_start: Instant::now(),
            write_lock: Mutex::new(()),
        })
    }

    fn running(&self) -> bool {
        self.backend
            .lock()
            .unwrap()
            .as_ref()
            .map(|b| b.is_running())
            .unwrap_or(false)
    }

    fn uptime_ms(&self) -> u64 {
        self.start_ts
            .lock()
            .unwrap()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
    }

    fn daemon_uptime_ms(&self) -> u64 {
        self.daemon_start.elapsed().as_millis() as u64
    }

    fn route_event(state: Arc<Self>, ev: NfsEvent) {
        // Audit log level filter: error -> denied only; warn -> denied + chmod;
        // info -> everything. Metadata persistence is never filtered.
        let level = state.config.lock().unwrap().log_level.clone();
        let denied = ev.result.starts_with("denied");
        let keep = match level.as_str() {
            "error" => denied,
            "warn" => denied || ev.op == "chmod",
            _ => true,
        };
        if keep {
            state.audit.append(ev.clone());
        }
        if let Some(chmod) = &ev.chmod {
            let export_id = ev.export_path.clone();
            let rec = MetaRecord {
                export_id,
                file_index: chmod.win_file_index,
                nfs_mode: chmod.nfs_mode,
                last_modify_ts: ev.ts,
                client_ip: ev.client_ip.clone(),
            };
            let _ = state.meta.put(rec);
        }
        // The live stream (GUI tail / CLI logs stream) obeys the same level
        // filter as the audit buffer; metadata above is never filtered.
        if keep {
            state.bus.publish(&ev);
        }
    }

    fn start_service(self: &Arc<Self>) -> Response {
        if self.running() {
            return err_resp(ServiceError::AlreadyRunning);
        }
        let (version, exports, listen_port, default_allow_all) = {
            let c = self.config.lock().unwrap();
            (
                c.version,
                c.exports.clone(),
                c.listen_port,
                c.default_allow_all,
            )
        };
        let backend = match self.factory.create(version) {
            Ok(b) => b,
            Err(e) => return err_resp(e),
        };
        let state = Arc::clone(self);
        backend.subscribe_events(Arc::new(move |ev| {
            Self::route_event(Arc::clone(&state), ev)
        }));
        backend.attach_mode_store(Arc::new(DaemonModeStore(Arc::clone(&self.meta))));
        let cfg = ExportConfig {
            listen_port,
            default_allow_all,
            exports: exports.clone(),
        };
        match backend.start(&cfg) {
            Ok(()) => {
                *self.backend.lock().unwrap() = Some(backend);
                *self.start_ts.lock().unwrap() = Some(Instant::now());
                Response::Ok
            }
            Err(e) => err_resp(e),
        }
    }

    fn stop_service(&self) -> Response {
        let backend = self.backend.lock().unwrap().take();
        if let Some(b) = backend {
            let _ = b.stop();
        }
        *self.start_ts.lock().unwrap() = None;
        Response::Ok
    }

    fn push_exports_to_backend(&self, exports: &[ExportItem]) {
        if let Some(b) = self.backend.lock().unwrap().as_ref() {
            let _ = b.reload_exports(exports);
        }
    }

    fn apply_audit_policy(&self, config: &AppConfig) {
        self.audit.reconfigure(
            config.log_max_lines,
            if config.log_rotate == LogRotate::Size {
                config.log_max_bytes
            } else {
                0
            },
            config.log_rotate == LogRotate::Daily,
            config.log_keep_files,
        );
    }

    /// Persist `config` first, then make it authoritative in memory and in the
    /// running backend. Every in-memory mutation happens strictly after a
    /// successful save so a failed write (read-only disk, full disk, file
    /// lock) can never leave the export table diverging from `config.json`.
    /// Callers hold `write_lock`.
    fn commit_config(self: &Arc<Self>, config: AppConfig) -> Response {
        let old = self.config.lock().unwrap().clone();
        if let Err(e) = config.save() {
            return err_resp(CoreError::Other(format!("保存配置失败：{}", e)));
        }
        let restart_needed = old.version != config.version
            || old.listen_port != config.listen_port
            || old.default_allow_all != config.default_allow_all;
        *self.config.lock().unwrap() = config.clone();
        self.table.replace(config.exports.clone());
        self.apply_audit_policy(&config);
        if self.running() {
            if restart_needed {
                // 影响监听/协议/策略的字段：重启后端使其生效
                self.stop_service();
                match self.start_service() {
                    Response::Ok => Response::Ok,
                    Response::Error { message, code } => {
                        // Restart failed (e.g. occupied listen port or an
                        // unimplemented version). Roll back both disk and
                        // memory and try to bring the old backend back up so
                        // a rejected setting never leaves the service down
                        // with bad config persisted.
                        let _ = old.save();
                        *self.config.lock().unwrap() = old.clone();
                        self.table.replace(old.exports.clone());
                        self.apply_audit_policy(&old);
                        let _ = self.start_service();
                        Response::Error {
                            message: format!("{}（已回滚原配置）", message),
                            code,
                        }
                    }
                    _ => Response::Ok,
                }
            } else {
                self.push_exports_to_backend(&config.exports);
                Response::Ok
            }
        } else {
            Response::Ok
        }
    }

    /// Persist a new export list through the authoritative config commit path.
    /// Callers hold `write_lock`.
    fn apply_exports(self: &Arc<Self>, exports: &[ExportItem]) -> Response {
        let mut c = self.config.lock().unwrap().clone();
        c.exports = exports.to_vec();
        self.commit_config(c)
    }

    fn handle_request(self: &Arc<Self>, req: Request, stream: &mut TcpStream) -> Result<()> {
        match req {
            Request::Status => {
                // Copy the few needed fields and release the config mutex
                // before calling other locks / OS network helpers.
                let (version, listen_port) = {
                    let c = self.config.lock().unwrap();
                    (c.version.to_string(), c.listen_port)
                };
                let resp = Response::Status {
                    running: self.running(),
                    version,
                    exports: self.table.len(),
                    uptime_ms: self.uptime_ms(),
                    daemon_uptime_ms: self.daemon_uptime_ms(),
                    pid: std::process::id(),
                    listen_port,
                    server_ips: net::server_ip_candidates(),
                    error: None,
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::DaemonStart => {
                let resp = self.start_service();
                ipc::write_msg(stream, &resp)?;
            }
            Request::DaemonStop => {
                let resp = self.stop_service();
                ipc::write_msg(stream, &resp)?;
            }
            Request::DaemonShutdown => {
                // Reply first so the client does not see a dropped connection,
                // then let main() run the graceful cleanup.
                ipc::write_msg(stream, &Response::Ok)?;
                SHUTDOWN.store(true, Ordering::Relaxed);
            }
            Request::ExportList => {
                let resp = Response::ExportList {
                    exports: self.table.list(),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ExportAdd { mut item } => {
                let _w = self.write_lock.lock().unwrap();
                normalize_export(&mut item);
                let resp = match validate_export(&item) {
                    Err(msg) => err_resp(CoreError::InvalidConfig(msg)),
                    Ok(()) => {
                        let path = item.export_path.clone();
                        // Stage on a detached table so the authoritative table
                        // is only touched after a successful config save.
                        let staging = ExportTable::new();
                        staging.replace(self.table.list());
                        if staging.add(item) {
                            self.apply_exports(&staging.list())
                        } else {
                            err_resp(CoreError::Other(format!("导出节点已存在：{}", path)))
                        }
                    }
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ExportUpdate {
                old_export_path,
                mut item,
            } => {
                let _w = self.write_lock.lock().unwrap();
                normalize_export(&mut item);
                let resp = match validate_export(&item) {
                    Err(msg) => err_resp(CoreError::InvalidConfig(msg)),
                    Ok(()) => {
                        let staging = ExportTable::new();
                        staging.replace(self.table.list());
                        if staging.update(&old_export_path, item.clone()) {
                            self.apply_exports(&staging.list())
                        } else if !staging
                            .list()
                            .iter()
                            .any(|e| e.export_path == old_export_path)
                        {
                            err_resp(CoreError::NotFound(old_export_path))
                        } else {
                            err_resp(CoreError::Other(format!(
                                "导出节点已存在：{}",
                                item.export_path
                            )))
                        }
                    }
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ExportRemove { export_path } => {
                let _w = self.write_lock.lock().unwrap();
                let staging = ExportTable::new();
                staging.replace(self.table.list());
                let resp = if staging.remove(&export_path) {
                    self.apply_exports(&staging.list())
                } else {
                    err_resp(CoreError::NotFound(export_path))
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ReloadExports => {
                let _w = self.write_lock.lock().unwrap();
                let resp = match AppConfig::load() {
                    Ok(mut disk) => match sanitize_config(&mut disk) {
                        Ok(()) => {
                            // `disk` is already persisted; apply it to memory
                            // and the backend without rewriting the file.
                            *self.config.lock().unwrap() = disk.clone();
                            self.table.replace(disk.exports.clone());
                            self.apply_audit_policy(&disk);
                            if self.running() {
                                self.push_exports_to_backend(&disk.exports);
                            }
                            Response::Config { config: disk }
                        }
                        Err(e) => err_resp(e),
                    },
                    Err(e) => err_resp(CoreError::Other(format!("读取配置失败：{}", e))),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ConfigGet => {
                let resp = Response::Config {
                    config: self.config.lock().unwrap().clone(),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::ConfigSet { mut config } => {
                let _w = self.write_lock.lock().unwrap();
                let resp = match sanitize_config(&mut config) {
                    Err(e) => err_resp(e),
                    Ok(()) => self.commit_config(config),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::LogsSubscribe => {
                self.stream_logs(stream)?;
            }
            Request::MetaList => {
                let resp = match self.meta.list() {
                    Ok(records) => Response::MetaList { records },
                    Err(e) => err_resp(e),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::MetaClear => {
                let resp = match self.meta.clear() {
                    Ok(()) => Response::Ok,
                    Err(e) => err_resp(e),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::MetaStats => {
                let resp = match self.meta.stats() {
                    Ok(stats) => Response::MetaStatsResponse { stats },
                    Err(e) => err_resp(e),
                };
                ipc::write_msg(stream, &resp)?;
            }
            Request::LogsClear => {
                self.audit.clear();
                ipc::write_msg(stream, &Response::Ok)?;
            }
        }
        Ok(())
    }

    fn stream_logs(&self, stream: &mut TcpStream) -> Result<()> {
        // The guard unregisters this subscriber on disconnect, even if the
        // daemon emits no further events to trigger lazy cleanup.
        let (_guard, rx) = self.bus.subscribe();
        // first flush recent buffered history
        for ev in self.audit.list(500) {
            if ipc::write_msg(stream, &Response::LogEvent { event: ev }).is_err() {
                return Ok(());
            }
        }
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(ev) => {
                    if ipc::write_msg(stream, &Response::LogEvent { event: ev }).is_err() {
                        return Ok(());
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Ok(()),
            }
        }
    }
}

/// Validate/normalize a whole config before it becomes authoritative.
fn sanitize_config(c: &mut AppConfig) -> std::result::Result<(), ServiceError> {
    if c.listen_port == 0 {
        return Err(ServiceError::InvalidConfig(
            "NFS 监听端口必须在 1–65535 之间".into(),
        ));
    }
    if c.ipc_port == 0 {
        return Err(ServiceError::InvalidConfig(
            "IPC 端口必须在 1–65535 之间".into(),
        ));
    }
    if c.listen_port == c.ipc_port {
        return Err(ServiceError::InvalidConfig(
            "NFS 监听端口不能与 IPC 端口相同".into(),
        ));
    }
    c.log_max_lines = c.log_max_lines.max(1);
    c.log_max_bytes = c.log_max_bytes.max(64 * 1024);
    c.log_keep_files = c.log_keep_files.clamp(1, 100);
    wynd_core::mount::validate_mount_args(&c.mount_point, &c.mount_options)
        .map_err(ServiceError::InvalidConfig)?;
    let mut seen = std::collections::HashSet::new();
    for item in c.exports.iter_mut() {
        normalize_export(item);
        validate_export(item).map_err(ServiceError::InvalidConfig)?;
        if !seen.insert(item.export_path.clone()) {
            return Err(ServiceError::InvalidConfig(format!(
                "导出节点重复：{}",
                item.export_path
            )));
        }
    }
    Ok(())
}

fn err_resp(e: ServiceError) -> Response {
    let code = match e {
        ServiceError::NotRunning => 2,
        ServiceError::AlreadyRunning => 4,
        ServiceError::NotFound(_) => 5,
        _ => 1,
    };
    Response::Error {
        message: e.to_string(),
        code,
    }
}

fn handle_client(state: Arc<AppState>, mut stream: TcpStream, allow_subscribe: bool) {
    // Idle one-shot connections must not pin a worker thread forever.
    // Saturated/control-only connections get a shorter grace period.
    let _ = stream.set_read_timeout(Some(if allow_subscribe {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(3)
    }));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    loop {
        let line = match ipc::read_line(&mut reader) {
            Ok(Some(l)) => l,
            Ok(None) => break, // EOF
            Err(_) => break,
        };
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(_) => {
                let _ = ipc::write_msg(
                    &mut stream,
                    &Response::Error {
                        message: "bad request".into(),
                        code: 1,
                    },
                );
                continue;
            }
        };
        // LogsSubscribe blocks the connection and may idle for minutes
        // between events; lift the read timeout only for that stream.
        let is_subscribe = matches!(req, Request::LogsSubscribe);
        if is_subscribe && !allow_subscribe {
            let _ = ipc::write_msg(
                &mut stream,
                &Response::Error {
                    message: "server busy: too many log subscribers".into(),
                    code: 1,
                },
            );
            break;
        }
        if is_subscribe {
            let _ = stream.set_read_timeout(None);
        }
        if state.handle_request(req, &mut stream).is_err() {
            break;
        }
        if is_subscribe {
            break;
        }
    }
}

fn main() -> Result<()> {
    // Portable layout: <root>\data (state) and <root>\share (default export).
    paths::ensure_layout().context("create data/ and share/ directories")?;

    // Only one daemon per data dir. The named mutex is kernel-owned, so a crash
    // never leaves a stale lock behind.
    let _instance = instance::acquire(&instance::name_for(&paths::data_dir()));
    if _instance.is_none() {
        let port = ipc::advertised_port()
            .map(|p| format!("127.0.0.1:{}", p))
            .unwrap_or_else(|| "unknown port".into());
        dlog!(
            "already running at {} (data dir: {})",
            port,
            paths::data_dir().display()
        );
        std::process::exit(3);
    }

    // A fresh daemon run cancels any previous clean-stop marker.
    wynd_core::service::clear_clean_stop();

    // Bind on the preferred port; fall back to an ephemeral port (recorded in
    // ipc.port) when the preferred one is in a Windows reserved range.
    let (listener, port) =
        ipc::bind_listener(ipc::daemon_preferred_port()).context("bind IPC listener")?;
    let state = Arc::new(AppState::new(port).context("init daemon state")?);
    let pid = std::process::id();

    // Start accepting BEFORE advertising readiness: `ipc.port` is the file
    // clients probe with Status, so publishing it before the accept loop is
    // live would let a concurrent `cleanup_stale_files()` delete our port file.
    const MAX_CLIENTS: usize = 64;
    let _ = now_ms(); // ensure linked
    let shutting_down = Arc::new(AtomicBool::new(false));
    let sd = Arc::clone(&shutting_down);
    let accept_state = Arc::clone(&state);
    let active_clients = Arc::new(AtomicUsize::new(0));
    let active_accept = Arc::clone(&active_clients);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if sd.load(Ordering::Relaxed) {
                break;
            }
            match stream {
                Ok(s) => {
                    // Bound concurrent log subscribers so a local peer cannot
                    // exhaust the daemon with idle loopback connections. Even
                    // when saturated, still serve short control requests
                    // (Status / DaemonShutdown) so graceful stop cannot be
                    // blocked by existing subscribers.
                    let n = active_accept.fetch_add(1, Ordering::SeqCst);
                    let saturated = n >= MAX_CLIENTS;
                    if saturated {
                        active_accept.fetch_sub(1, Ordering::SeqCst);
                    }
                    let state = Arc::clone(&accept_state);
                    let active = Arc::clone(&active_accept);
                    std::thread::spawn(move || {
                        handle_client(state, s, !saturated);
                        if !saturated {
                            active.fetch_sub(1, Ordering::SeqCst);
                        }
                    });
                }
                Err(e) => dlog!("accept error: {}", e),
            }
        }
    });

    // Readiness advertisement: only after state is fully initialised AND the
    // accept loop is running, so a Status probe on this port always succeeds.
    if let Err(e) = wynd_core::service::advertise_ready(port, pid) {
        dlog!(
            "warning: could not advertise readiness ({}); \
             clients may still connect via --port or the default port",
            e
        );
    }

    // `--autostart` is used by the HKCU Run entry at logon: start the daemon
    // and bring the NFS service up without opening the GUI.
    let autostart = std::env::args().any(|a| a == "--autostart");
    if autostart {
        match state.start_service() {
            Response::Ok => dlog!("--autostart: NFS service started"),
            Response::Error { message, .. } => {
                dlog!("--autostart: start failed: {}", message)
            }
            _ => {}
        }
    }

    dlog!("listening on 127.0.0.1:{}", port);
    dlog!("data dir: {}", paths::data_dir().display());
    dlog!("share dir: {}", paths::share_dir().display());
    dlog!("versions available: {:?}", state.factory.available());

    // Park main thread; clean up on Ctrl-C, console close or `daemon kill`.
    wait_for_shutdown();
    shutting_down.store(true, Ordering::Relaxed);
    state.stop_service();
    let _ = state.meta.flush();
    ipc::clear_port_file();
    wynd_core::service::clear_pid_file(pid);
    wynd_core::service::mark_clean_stop();
    dlog!("stopped");
    Ok(())
}

/// Set when the process should exit: console control events or an IPC
/// `daemon_shutdown` request from `wynd daemon kill`.
static SHUTDOWN: AtomicBool = AtomicBool::new(false);

fn wait_for_shutdown() {
    #[cfg(windows)]
    {
        // Minimal Ctrl-C handling without extra deps: listen for console events.
        unsafe extern "system" fn handler(ctrl_type: u32) -> i32 {
            if ctrl_type == 0 || ctrl_type == 1 || ctrl_type == 2 {
                // CTRL_C / CTRL_BREAK / CLOSE -> graceful shutdown below.
                SHUTDOWN.store(true, Ordering::Relaxed);
                // Returning TRUE tells Windows we handled the event, so the
                // default handler does not kill the process before main()
                // flushes metadata and removes ipc.port / daemon.pid.
                return 1;
            }
            0
        }
        unsafe {
            let _ = winapi_set_console_ctrl_handler(Some(handler), 1);
        }
    }
    // Poll instead of park(): the handler cannot wake a parked thread.
    while !SHUTDOWN.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(windows)]
unsafe fn winapi_set_console_ctrl_handler(
    handler: Option<unsafe extern "system" fn(u32) -> i32>,
    add: i32,
) -> i32 {
    // Minimal FFI to kernel32 SetConsoleCtrlHandler to avoid pulling a crate.
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    unsafe { SetConsoleCtrlHandler(handler, add) }
}

/// Single-instance guard scoped to one data directory.
#[cfg(windows)]
mod instance {
    use std::ffi::c_void;
    use std::path::Path;

    const ERROR_ALREADY_EXISTS: u32 = 183;

    extern "system" {
        fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn GetLastError() -> u32;
    }

    /// Kernel-owned mutex handle. It disappears with the process, so a crashed
    /// daemon never leaves a stale lock file behind (unlike a pid file).
    pub struct InstanceGuard(isize);

    /// Stable name per data dir. `Local\` scopes it to the logon session.
    pub fn name_for(data_dir: &Path) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in data_dir.to_string_lossy().to_lowercase().bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("Local\\{}-{:016x}", wynd_core::meta::BIN_DAEMON, hash)
    }

    pub fn acquire(name: &str) -> Option<InstanceGuard> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        if handle == 0 {
            // Mutex unavailable (restricted environment): do not block startup.
            return Some(InstanceGuard(0));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(InstanceGuard(handle))
    }

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
}

#[cfg(not(windows))]
mod instance {
    use std::path::Path;

    pub struct InstanceGuard;

    pub fn name_for(_data_dir: &Path) -> String {
        String::new()
    }

    pub fn acquire(_name: &str) -> Option<InstanceGuard> {
        Some(InstanceGuard)
    }
}

#[allow(dead_code)]
fn _version_marker() -> NfsVersion {
    NfsVersion::V3
}
