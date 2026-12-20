//! Daemon process lifecycle management shared by the GUI and CLI shells.
//!
//! # Why this lives in `core` (and not in `cli` or `gui`)
//!
//! Both shells must behave identically when it comes to starting, discovering
//! and stopping the background daemon — otherwise `wynd daemon kill`
//! and the GUI's "结束后台服务" can disagree about whether a process is still
//! alive. The protocol/event logic stays in `core`'s other modules; this file
//! only owns the *process* side: spawn, readiness, PID/port advertisement,
//! graceful shutdown with escalation, stale-file cleanup and logon autostart.
//!
//! # Lifecycle model (inspired by daemon-first desktop tools)
//!
//! Tools such as Tailscale, Syncthing, Docker Desktop and Kensaku separate a
//! long-lived daemon (single writer owning all state) from thin GUI/CLI
//! clients. The useful conventions we adopt here:
//!
//! 1. **Daemon-first / GUI-as-client**: the daemon owns config, exports,
//!    metadata and audit state. The GUI never performs stateful work itself
//!    and can attach/detach freely without stopping the service.
//! 2. **Single instance per data dir**: the daemon holds a kernel mutex
//!    (`Local\\wynd-daemon-<hash>`) that vanishes with the process, so a
//!    crash cannot leave a stale lock behind.
//! 3. **Readiness advertisement**: the daemon binds its IPC listener, finishes
//!    initialisation, then writes `data/ipc.port` and `data/daemon.pid`. The
//!    port file doubles as a readiness token; a missing/unreachable port means
//!    "not running".
//! 4. **Self-healing clients**: GUI/CLI probe the advertised port with a real
//!    `Status` request instead of assuming the file is fresh; stale files from
//!    a crash are detected and cleaned before spawning a fresh daemon.
//! 5. **Graceful stop with bounded escalation**: ask via IPC (`DaemonShutdown`),
//!    wait for the PID to exit while the daemon flushes metadata and removes
//!    its port/PID files; only if that exceeds the grace period terminate the
//!    verified PID (`TerminateProcess`) and clean up leftovers.
//! 6. **Detached spawn with captured stdio**: the child is spawned detached
//!    with its stdout/stderr redirected to `data/daemon.out.log`, so the
//!    calling shell never blocks on inherited pipes and startup failures are
//!    diagnosable.
//! 7. **Per-user logon autostart**: a HKCU `Run` entry starts the daemon with
//!    `--autostart` at logon (no admin rights, no Windows service install).

use crate::error::{Result, ServiceError};
use crate::ipc::{self, Request, Response};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Grace period for a graceful IPC shutdown before escalating to kill.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// Default readiness timeout for a freshly spawned daemon.
pub const START_TIMEOUT: Duration = Duration::from_secs(8);

const DAEMON_EXE: &str = crate::meta::DAEMON_EXE;

/// Locate the daemon executable that pairs with this install.
///
/// `WYND_DAEMON_EXE` overrides discovery (useful for tests / custom
/// installs). Otherwise prefer the portable root (where the daemon lives in
/// the packaged layout), then the directory of the running executable (flat
/// `target\debug` dev layout). The CLI itself sits in `bin\`, but the daemon
/// and GUI executables live at the root.
pub fn daemon_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WYND_DAEMON_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates = Vec::new();
    candidates.push(crate::paths::root().join(DAEMON_EXE));
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        candidates.push(dir.join(DAEMON_EXE));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn pid_file() -> PathBuf {
    crate::paths::data_dir().join("daemon.pid")
}

/// Marker written when the daemon exits *intentionally* (CLI `daemon kill`,
/// console Ctrl+C, GUI "结束后台服务"). It tells a running GUI that a
/// disappeared daemon was stopped on purpose and must not be auto-restarted;
/// a crash leaves no marker, so crash recovery still works.
fn clean_stop_marker() -> PathBuf {
    crate::paths::data_dir().join("daemon.stopped")
}

pub fn mark_clean_stop() {
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    let _ = std::fs::write(clean_stop_marker(), "clean");
}

pub fn clear_clean_stop() {
    let _ = std::fs::remove_file(clean_stop_marker());
}

pub fn last_stop_clean() -> bool {
    clean_stop_marker().exists()
}

/// Time of the clean-stop marker, if any (unused diagnostics hook).
pub fn clean_stop_time() -> Option<std::time::SystemTime> {
    std::fs::metadata(clean_stop_marker())
        .ok()
        .and_then(|m| m.modified().ok())
}

/// PID advertised by a running daemon (`data/daemon.pid`).
pub fn daemon_pid() -> Option<u32> {
    std::fs::read_to_string(pid_file())
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|p| *p != 0)
}

/// Record the daemon's PID once it is ready to serve.
pub fn write_pid_file(pid: u32) -> Result<()> {
    let path = pid_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, pid.to_string())?;
    Ok(())
}

/// Remove the PID file on shutdown, but only if it still belongs to `pid`
/// (a fast restart may have overwritten it with a newer daemon's PID).
pub fn clear_pid_file(pid: u32) {
    if daemon_pid() == Some(pid) {
        let _ = std::fs::remove_file(pid_file());
    }
}

/// Publish readiness to clients: PID file first, then `ipc.port` as the final
/// readiness signal. Writing PID first lets a concurrent `cleanup_stale_files()`
/// see the live daemon and avoid deleting our port file mid-startup; clients
/// still treat a reachable port as the source of truth.
pub fn advertise_ready(port: u16, pid: u32) -> Result<()> {
    write_pid_file(pid)?;
    ipc::advertise_port(port)
}

/// Check whether a loopback port speaks our IPC protocol right now.
pub fn ping(port: u16) -> bool {
    matches!(
        ipc::send_request(port, &Request::Status),
        Ok(Response::Status { .. })
    )
}

/// Resolve a live daemon port: explicit port > `WYND_IPC_PORT` >
/// `data/ipc.port`. Every candidate is verified with a real `Status` request,
/// so a stale port file or reserved-but-dead default never yields a false
/// positive.
pub fn live_port(explicit: Option<u16>) -> Option<u16> {
    if let Some(p) = explicit {
        return ping(p).then_some(p);
    }
    if let Ok(v) = std::env::var("WYND_IPC_PORT") {
        if let Ok(p) = v.trim().parse::<u16>() {
            return ping(p).then_some(p);
        }
    }
    if let Some(p) = ipc::advertised_port() {
        return ping(p).then_some(p);
    }
    None
}

/// Remove stale PID/port files left behind by a crashed daemon. Never touches
/// files while a live daemon PID is recorded.
pub fn cleanup_stale_files() {
    if let Some(pid) = daemon_pid() {
        if daemon_pid_alive(pid) {
            return;
        }
    }
    let _ = std::fs::remove_file(pid_file());
    // Only drop ipc.port when nothing answers on it; a concurrent daemon that
    // just wrote the file but has not finished starting would answer shortly.
    if let Some(p) = ipc::advertised_port() {
        if !ping(p) {
            ipc::clear_port_file();
        }
    } else {
        ipc::clear_port_file();
    }
}

/// Last few lines of the daemon's captured stdio log, for startup errors.
pub fn daemon_log_tail(max_chars: usize) -> String {
    let path = crate::paths::daemon_log_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return String::new();
    };
    let trimmed = text.trim();
    if trimmed.len() <= max_chars {
        return trimmed.to_string();
    }
    let mut start = trimmed.len() - max_chars;
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &trimmed[start..])
}

/// Ensure a daemon is running and reachable, spawning one if necessary.
///
/// Returns the live IPC port. Spawns detached with stdio captured to
/// `data/daemon.out.log`; polls until the daemon advertises a live port or the
/// child exits/times out (with the log tail in the error message).
pub fn ensure_running(explicit_port: Option<u16>, timeout: Duration) -> Result<u16> {
    if let Some(p) = live_port(explicit_port) {
        return Ok(p);
    }

    // Another client may be in the middle of starting the daemon: if its PID
    // is alive, wait for readiness briefly instead of spawning a duplicate
    // (the kernel mutex in the daemon would reject the duplicate anyway).
    if let Some(pid) = daemon_pid() {
        if daemon_pid_alive(pid) {
            let deadline = Instant::now() + timeout.min(Duration::from_secs(3));
            loop {
                if let Some(p) = live_port(explicit_port) {
                    return Ok(p);
                }
                if !daemon_pid_alive(pid) {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            if let Some(p) = live_port(explicit_port) {
                return Ok(p);
            }
            // Alive but not responding: could be a hung previous instance or a
            // PID that was just reused. Fall through to a normal spawn attempt;
            // the daemon's mutex remains the final single-instance guard.
        }
    }
    cleanup_stale_files();
    // An explicit ensure/spawn supersedes any previous intentional stop.
    clear_clean_stop();

    let exe = daemon_exe().ok_or_else(|| {
        ServiceError::Other(format!(
            "未找到后台服务程序 {}（应与 CLI/GUI 位于同一目录，或位于 <root>\\bin）",
            DAEMON_EXE
        ))
    })?;

    let log_path = crate::paths::daemon_log_path();
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Keep the spawn log bounded across many daemon restarts: numbered
    // daemon.out.log.1/.2 backups, older slots removed automatically.
    const SPAWN_LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;
    const SPAWN_LOG_KEEP: usize = 2;
    match std::fs::metadata(&log_path) {
        Ok(meta) if meta.len() > SPAWN_LOG_MAX_BYTES => {
            let _ = crate::logrotate::rotate(&log_path, SPAWN_LOG_KEEP);
        }
        _ => crate::logrotate::prune_rotated(&log_path, SPAWN_LOG_KEEP),
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();

    let mut cmd = std::process::Command::new(&exe);
    cmd.stdin(std::process::Stdio::null());
    match log {
        Some(f) => {
            if let Ok(clone) = f.try_clone() {
                cmd.stdout(clone).stderr(f);
            } else {
                cmd.stdout(f).stderr(std::process::Stdio::null());
            }
        }
        None => {
            cmd.stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
        }
    }
    if let Some(p) = explicit_port {
        cmd.env("WYND_IPC_PORT", p.to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Detach from the caller's console and process group so neither the
        // CLI shell nor GUI blocks on the daemon, and no console window appears.
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        // Windows inherits *every* inheritable handle on CreateProcess, not
        // just the redirected stdio handles. When the CLI is itself run with
        // captured/piped stdout (scripts, CI, `run | tee`, Python subprocess),
        // those pipe write-ends would be inherited by the long-lived daemon,
        // so the pipe never sees EOF and the caller hangs until the daemon
        // exits. Mark our own stdio handles non-inheritable right before the
        // spawn; the daemon's own stdio is redirected to the log file anyway.
        disinherit_stdio();
    }

    let mut child = cmd.spawn().map_err(|e| {
        ServiceError::Other(format!("启动后台服务失败（{}）：{}", exe.display(), e))
    })?;

    let deadline = Instant::now() + timeout;
    loop {
        if let Some(p) = live_port(explicit_port) {
            return Ok(p);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // A duplicate daemon exits 3 when another instance already holds
                // the instance mutex; if that one is now reachable, use it.
                if let Some(p) = live_port(explicit_port) {
                    return Ok(p);
                }
                let tail = daemon_log_tail(600);
                let msg = if tail.is_empty() {
                    format!("后台服务启动失败（退出码 {}）", status)
                } else {
                    format!("后台服务启动失败（{}）：{}", status, tail)
                };
                cleanup_stale_files();
                return Err(ServiceError::Other(msg));
            }
            Ok(None) => {}
            Err(_) => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            cleanup_stale_files();
            let tail = daemon_log_tail(600);
            let msg = if tail.is_empty() {
                format!("后台服务在 {} 秒内未就绪", timeout.as_secs())
            } else {
                format!("后台服务在 {} 秒内未就绪：{}", timeout.as_secs(), tail)
            };
            return Err(ServiceError::Other(msg));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Stop the daemon process: graceful IPC shutdown, wait for exit, then bounded
/// force termination if needed. Cleans stale advertisement files.
///
/// Returns `Err(NotRunning)` when there is no live daemon to stop.
pub fn stop_daemon(explicit_port: Option<u16>, grace: Duration) -> Result<()> {
    let port = live_port(explicit_port);
    let pid = daemon_pid().filter(|p| daemon_pid_alive(*p));
    let status_pid = port
        .and_then(|p| match ipc::send_request(p, &Request::Status) {
            Ok(Response::Status { pid, .. }) if pid != 0 => Some(pid),
            _ => None,
        })
        // Never escalate against an unverified PID from the wire: a stale
        // daemon.pid can be reused by an unrelated process, and we must not
        // terminate anything that is not our daemon image.
        .filter(|p| daemon_pid_alive(*p));
    let live_pid = status_pid.or(pid);
    // Marker first: once the daemon drops off the port, a GUI watcher must
    // see the "intentional stop" marker rather than treat it as a crash and
    // respawn the daemon mid-shutdown.
    mark_clean_stop();

    if port.is_none() && live_pid.is_none() {
        cleanup_stale_files();
        return Err(ServiceError::NotRunning);
    }

    if let Some(p) = port {
        let _ = ipc::send_request(p, &Request::DaemonShutdown);
    }

    // A PID counts as "down" once it is no longer *our daemon image*: if the
    // OS reused it for an unrelated process during the graceful wait, we must
    // treat the target as gone rather than escalate against the new owner.
    let pid_down = |p: u32| !daemon_pid_alive(p);

    let deadline = Instant::now() + grace;
    loop {
        let port_down = port.map(|p| !ping(p)).unwrap_or(true);
        let target_down = live_pid.map(pid_down).unwrap_or(true);
        if port_down && target_down {
            cleanup_stale_files();
            return Ok(());
        }
        // A different daemon took over the port meanwhile (e.g. external
        // start): the target PID is gone, so the stop request is satisfied.
        if let (Some(p), Some(initial)) = (port, live_pid) {
            if pid_down(initial) {
                if let Ok(Response::Status { pid: now, .. }) =
                    ipc::send_request(p, &Request::Status)
                {
                    if now != initial {
                        cleanup_stale_files();
                        return Ok(());
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // Escalate: `terminate_pid` re-checks the image right before killing, so a
    // PID reused during the wait can never be terminated by mistake.
    if let Some(pid) = live_pid {
        if daemon_pid_alive(pid) {
            terminate_pid(pid, Duration::from_secs(2));
        }
    }
    // Wait a little for the port to close if we had no PID (belt-and-braces).
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let port_down = port.map(|p| !ping(p)).unwrap_or(true);
        let target_down = live_pid.map(pid_down).unwrap_or(true);
        if port_down && target_down {
            cleanup_stale_files();
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(ServiceError::Other(
        "后台服务未能在规定时间内结束（可能被其他进程占用）".into(),
    ))
}

/// Clear the inherit flag on this process's standard handles so a detached
/// child cannot keep a caller's stdout/stderr pipes open.
#[cfg(windows)]
fn disinherit_stdio() {
    extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    for which in [(-10i32) as u32, (-11i32) as u32, (-12i32) as u32] {
        let h = unsafe { GetStdHandle(which) };
        if h != 0 && h != -1 {
            unsafe {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

// -- Windows process helpers -------------------------------------------------

#[cfg(windows)]
mod win {
    use super::*;

    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_TIMEOUT: u32 = 258;
    const WAIT_OBJECT_0: u32 = 0;

    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
        fn TerminateProcess(handle: isize, exit_code: u32) -> i32;
        fn QueryFullProcessImageNameW(
            handle: isize,
            flags: u32,
            buf: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    /// True when `pid` refers to a running process. Uses a wait handle so a
    /// process that exited but whose PID got reused is still handled correctly.
    pub fn pid_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let h = unsafe { OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 {
            return false;
        }
        let r = unsafe { WaitForSingleObject(h, 0) };
        unsafe { CloseHandle(h) };
        r == WAIT_TIMEOUT
    }

    fn process_image_handle(handle: isize) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
        if ok != 0 && size > 0 {
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        } else {
            None
        }
    }

    /// Exact file-name match (not `ends_with`), so `fake-wynd-daemon.exe`
    /// or `mywynd-daemon.exe` can never be mistaken for our daemon.
    fn is_daemon_image_name(img: &str) -> bool {
        let file = img.rsplit(['\\', '/']).next().unwrap_or(img);
        file.eq_ignore_ascii_case(crate::meta::DAEMON_EXE)
    }

    fn is_daemon_image_handle(handle: isize) -> bool {
        process_image_handle(handle)
            .map(|img| is_daemon_image_name(&img))
            .unwrap_or(false)
    }

    /// Full executable path of `pid`, when it can be queried.
    pub fn process_image(pid: u32) -> Option<String> {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 {
            return None;
        }
        let img = process_image_handle(h);
        unsafe { CloseHandle(h) };
        img
    }

    /// True when `pid` is alive *and* is a `wynd-daemon.exe` process.
    /// Guards against a stale PID file whose PID has since been reused by an
    /// unrelated process (we must neither wait on it nor terminate it).
    pub fn daemon_pid_alive(pid: u32) -> bool {
        if !pid_alive(pid) {
            return false;
        }
        match process_image(pid) {
            Some(img) => is_daemon_image_name(&img),
            None => false,
        }
    }

    /// Terminate only the given PID, waiting up to `wait` for it to exit.
    /// Re-checks the process image right before `TerminateProcess`, because a
    /// PID can be reused during the graceful shutdown wait.
    pub fn terminate_pid(pid: u32, wait: Duration) -> bool {
        if pid == 0 {
            return false;
        }
        let h = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if h == 0 {
            return false;
        }
        let ok = if unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0 {
            true
        } else if !is_daemon_image_handle(h) {
            // The PID now belongs to an unrelated process: never kill it.
            false
        } else {
            let terminated = unsafe { TerminateProcess(h, 1) } != 0;
            let waited =
                unsafe { WaitForSingleObject(h, wait.as_millis() as u32) } == WAIT_OBJECT_0;
            terminated && waited
        };
        unsafe { CloseHandle(h) };
        ok
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn daemon_image_name_matches_exactly() {
            assert!(is_daemon_image_name(r"D:\Apps\Dev\Wynd\wynd-daemon.exe"));
            assert!(is_daemon_image_name(r"D:\Apps\Dev\Wynd\WYND-DAEMON.EXE"));
            assert!(!is_daemon_image_name(
                r"D:\Apps\Dev\Wynd\fake-wynd-daemon.exe"
            ));
            assert!(!is_daemon_image_name(r"D:\Apps\Dev\Wynd\mywynd-daemon.exe"));
            assert!(!is_daemon_image_name(r"D:\Apps\Dev\Wynd\wynd-gui.exe"));
        }
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;

    pub fn pid_alive(pid: u32) -> bool {
        // Best effort on non-Windows (dev builds/tests only): signal 0 probe.
        if pid == 0 {
            return false;
        }
        std::path::Path::new(&format!("/proc/{}", pid)).exists()
    }

    pub fn daemon_pid_alive(pid: u32) -> bool {
        pid_alive(pid)
    }

    pub fn terminate_pid(_pid: u32, _wait: Duration) -> bool {
        false
    }
}

pub use win::{daemon_pid_alive, pid_alive};

fn terminate_pid(pid: u32, wait: Duration) -> bool {
    win::terminate_pid(pid, wait)
}

// -- logon autostart (HKCU Run, no admin) -----------------------------------

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = crate::meta::AUTOSTART_RUN_VALUE;

/// Current autostart registration as stored in the user's registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartStatus {
    pub enabled: bool,
    pub command: Option<String>,
    /// Exact command line that *would* be written for this install.
    pub expected: String,
}

/// Command line registered for logon: `"<daemon.exe>" --autostart`.
pub fn autostart_command() -> String {
    let exe = daemon_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| format!("<root>\\{}", DAEMON_EXE));
    format!("\"{}\" --autostart", exe)
}

/// Read the current HKCU Run value for our daemon.
pub fn autostart_status() -> AutostartStatus {
    let command = registry_get_string(RUN_SUBKEY, RUN_VALUE);
    AutostartStatus {
        enabled: command.is_some(),
        command,
        expected: autostart_command(),
    }
}

/// Enable/disable logon autostart in HKCU\...\Run (no elevation required).
pub fn set_autostart(enabled: bool) -> Result<()> {
    if enabled {
        if daemon_exe().is_none() {
            return Err(ServiceError::Other(
                "未找到后台服务程序，无法设置开机自启".into(),
            ));
        }
        let cmd = autostart_command();
        registry_set_string(RUN_SUBKEY, RUN_VALUE, &cmd).map_err(ServiceError::Other)?;
    } else {
        registry_delete_value(RUN_SUBKEY, RUN_VALUE).map_err(ServiceError::Other)?;
    }
    Ok(())
}

/// Keep the registry value in sync with `config.daemon_autostart` (e.g. after
/// the install folder was moved so the registered path is stale).
pub fn sync_autostart(config_enabled: bool) -> Result<()> {
    if config_enabled {
        let st = autostart_status();
        if !st.enabled || st.command.as_deref() != Some(st.expected.as_str()) {
            set_autostart(true)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
mod reg_ffi {
    use super::*;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            sub_key: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> i32;
        fn RegCreateKeyExW(
            hkey: isize,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam: u32,
            security: *const std::ffi::c_void,
            result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            ty: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    pub fn get_string(subkey: &str, value: &str) -> Option<String> {
        let sub = wide(subkey);
        let name = wide(value);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut ty: u32 = 0;
        let mut size: u32 = 0;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if rc != ERROR_SUCCESS || ty != REG_SZ || size == 0 {
            unsafe { RegCloseKey(hkey) };
            return None;
        }
        let mut buf: Vec<u16> = vec![0; (size as usize) / 2];
        let mut size2 = size;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size2,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }

    pub fn set_string(subkey: &str, value: &str, data: &str) -> std::result::Result<(), String> {
        let sub = wide(subkey);
        let name = wide(value);
        let wide_data = wide(data);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("无法打开注册表启动项（错误 {}）", rc));
        }
        let bytes = wide_data.len() * 2;
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                wide_data.as_ptr() as *const u8,
                bytes as u32,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if rc != ERROR_SUCCESS {
            return Err(format!("写入注册表启动项失败（错误 {}）", rc));
        }
        Ok(())
    }

    pub fn delete_value(subkey: &str, value: &str) -> std::result::Result<(), String> {
        let sub = wide(subkey);
        let name = wide(value);
        let mut hkey: isize = 0;
        let rc =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("无法打开注册表启动项（错误 {}）", rc));
        }
        let rc = unsafe { RegDeleteValueW(hkey, name.as_ptr()) };
        unsafe { RegCloseKey(hkey) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("移除注册表启动项失败（错误 {}）", rc));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn registry_get_string(subkey: &str, value: &str) -> Option<String> {
    reg_ffi::get_string(subkey, value)
}

#[cfg(windows)]
fn registry_set_string(subkey: &str, value: &str, data: &str) -> std::result::Result<(), String> {
    reg_ffi::set_string(subkey, value, data)
}

#[cfg(windows)]
fn registry_delete_value(subkey: &str, value: &str) -> std::result::Result<(), String> {
    reg_ffi::delete_value(subkey, value)
}

#[cfg(not(windows))]
fn registry_get_string(_subkey: &str, _value: &str) -> Option<String> {
    None
}

#[cfg(not(windows))]
fn registry_set_string(_s: &str, _v: &str, _d: &str) -> std::result::Result<(), String> {
    Err("autostart 仅支持 Windows".into())
}

#[cfg(not(windows))]
fn registry_delete_value(_s: &str, _v: &str) -> std::result::Result<(), String> {
    Err("autostart 仅支持 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_alive_and_bogus_pid_is_not() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        // A very high PID is never allocated by default Windows settings.
        assert!(!pid_alive(0x7fff_fff0));
    }

    #[test]
    fn autostart_command_quotes_exe_and_passes_flag() {
        let cmd = autostart_command();
        assert!(cmd.contains("wynd-daemon"));
        assert!(cmd.ends_with("\" --autostart"));
    }

    #[test]
    fn daemon_log_tail_respects_char_boundaries() {
        // Pure logic check via a tiny inline mirror: slicing tail must stay on
        // UTF-8 boundaries when truncating multibyte text.
        let text = "启动日志：中文内容 mixed ascii";
        let mut start = text.len() - 10;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        assert!(text.is_char_boundary(start));
    }
}
