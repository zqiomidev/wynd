//! Background IPC workers for the GUI: a status/config poller with auto-start
//! and a self-healing audit log tail.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wynd_core::config::AppConfig;
use wynd_core::ipc::{self, Request, Response as IpcResponse};
use wynd_core::service;
use wynd_core::types::{ExportItem, NfsEvent};

/// Shared state between the poller/log threads and the UI.
pub struct PollState {
    pub status: Mutex<Option<StatusSnap>>,
    pub exports: Mutex<Vec<ExportItem>>,
    pub config: Mutex<Option<AppConfig>>,
    pub connected: Mutex<bool>,
    /// A daemon start/ensure is in flight in the background.
    pub starting: AtomicBool,
    /// Whether the user wants the daemon to exist. Cleared by "结束后台服务"
    /// so the self-healing poller does not immediately respawn what the user
    /// explicitly killed; set again by the start button.
    pub want_daemon: AtomicBool,
    /// Set by the start button while disconnected: once the daemon is up,
    /// send `DaemonStart` automatically.
    pub pending_start: AtomicBool,
    /// A background `stop_daemon` call is in flight.
    pub killing: AtomicBool,
    pub last_error: Mutex<Option<String>>,
    /// Completed kill result consumed by the UI for a toast/InfoBar.
    pub stop_done: Mutex<Option<Result<(), String>>>,
}

impl Default for PollState {
    fn default() -> Self {
        Self {
            status: Mutex::new(None),
            exports: Mutex::new(Vec::new()),
            config: Mutex::new(None),
            connected: Mutex::new(false),
            starting: AtomicBool::new(false),
            // The GUI owns the "ensure daemon" behavior: opening the window
            // brings the background daemon up if it is not already running.
            want_daemon: AtomicBool::new(true),
            pending_start: AtomicBool::new(false),
            killing: AtomicBool::new(false),
            last_error: Mutex::new(None),
            stop_done: Mutex::new(None),
        }
    }
}

#[derive(Clone)]
pub struct StatusSnap {
    pub running: bool,
    pub version: String,
    pub exports: usize,
    pub uptime_ms: u64,
    pub daemon_uptime_ms: u64,
    pub pid: u32,
    pub listen_port: u16,
    pub server_ips: Vec<String>,
    pub error: Option<String>,
}

/// One status/exports/config poll plus the auto-start state machine.
///
/// Loop cadence is ~350ms (fast enough to feel live); starting the daemon is
/// retried at most every 1.5s and blocks only this worker thread.
pub fn spawn_poller(poll: Arc<PollState>, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("gui-poller".into())
        .spawn(move || {
            let mut last_ensure = Instant::now() - Duration::from_secs(5);
            let mut tick: u32 = 0;
            // Remember whether the NFS service was running so an *unexpected*
            // daemon crash can be recovered without leaving the service down.
            let mut was_running = false;
            while !stop.load(Ordering::Relaxed) {
                let connected = poll_once(&poll, tick);
                *poll.connected.lock().unwrap() = connected;

                if connected {
                    *poll.last_error.lock().unwrap() = None;
                    // User pressed play while the daemon was still starting:
                    // start the NFS service as soon as IPC is reachable.
                    if poll.pending_start.swap(false, Ordering::SeqCst)
                        && !poll.killing.load(Ordering::SeqCst)
                    {
                        let running = poll
                            .status
                            .lock()
                            .unwrap()
                            .as_ref()
                            .map(|s| s.running)
                            .unwrap_or(false);
                        if !running {
                            let port = ipc::client_port();
                            let _ = ipc::send_request(port, &Request::DaemonStart);
                        }
                        // Refresh the snapshot promptly so the UI does not
                        // show a stale "stopped" state after clicking play.
                        std::thread::sleep(Duration::from_millis(100));
                        let _ = poll_once(&poll, tick);
                    }
                    was_running = poll
                        .status
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|s| s.running)
                        .unwrap_or(false);
                } else {
                    *poll.status.lock().unwrap() = None;
                    let want = poll.want_daemon.load(Ordering::SeqCst);
                    let killing = poll.killing.load(Ordering::SeqCst);
                    let clean_stop = service::last_stop_clean();
                    if clean_stop || !want || killing {
                        was_running = false;
                    }
                    let starting = poll.starting.load(Ordering::SeqCst);
                    if want
                        && !killing
                        && !starting
                        && !clean_stop
                        && last_ensure.elapsed() >= Duration::from_millis(1500)
                    {
                        poll.starting.store(true, Ordering::SeqCst);
                        let res = service::ensure_running(None, Duration::from_millis(6000));
                        poll.starting.store(false, Ordering::SeqCst);
                        last_ensure = Instant::now();
                        match res {
                            Ok(_) => {
                                *poll.last_error.lock().unwrap() = None;
                                // Crash recovery: if the service was running
                                // before the unexpected disconnect, bring it
                                // back up on the fresh daemon.
                                if was_running {
                                    poll.pending_start.store(true, Ordering::SeqCst);
                                }
                                // Immediately reflect the newly spawned daemon.
                                let c = poll_once(&poll, tick);
                                *poll.connected.lock().unwrap() = c;
                            }
                            Err(e) => {
                                *poll.last_error.lock().unwrap() = Some(e.to_string());
                            }
                        }
                    }
                }
                tick = tick.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(350));
            }
        })
        .ok();
}

#[allow(clippy::manual_is_multiple_of)] // MSRV 1.75: is_multiple_of() is newer
fn poll_once(poll: &Arc<PollState>, tick: u32) -> bool {
    // Only trust the advertised port; see `ipc::advertised_port` / `service`.
    let Some(port) = ipc::advertised_port() else {
        return false;
    };
    match ipc::send_request(port, &Request::Status) {
        Ok(IpcResponse::Status {
            running,
            version,
            exports,
            uptime_ms,
            daemon_uptime_ms,
            pid,
            listen_port,
            server_ips,
            error,
        }) => {
            *poll.status.lock().unwrap() = Some(StatusSnap {
                running,
                version,
                exports,
                uptime_ms,
                daemon_uptime_ms,
                pid,
                listen_port,
                server_ips,
                error,
            });
        }
        _ => return false,
    }
    if let Ok(IpcResponse::ExportList { exports }) = ipc::send_request(port, &Request::ExportList) {
        *poll.exports.lock().unwrap() = exports;
    }
    // Config is a few hundred bytes; refresh every third tick (~1s) so CLI
    // edits show up in the GUI without hammering the daemon.
    if tick % 3 == 0 {
        if let Ok(IpcResponse::Config { config }) = ipc::send_request(port, &Request::ConfigGet) {
            *poll.config.lock().unwrap() = Some(config);
        }
    }
    true
}

/// Ask the poller to start the NFS service once the daemon is reachable.
pub fn request_service_start(poll: &PollState) {
    service::clear_clean_stop();
    poll.want_daemon.store(true, Ordering::SeqCst);
    poll.pending_start.store(true, Ordering::SeqCst);
}

/// Stop the daemon in the background with graceful-then-kill escalation.
pub fn request_daemon_shutdown(poll: &Arc<PollState>) {
    poll.want_daemon.store(false, Ordering::SeqCst);
    poll.pending_start.store(false, Ordering::SeqCst);
    poll.killing.store(true, Ordering::SeqCst);
    *poll.stop_done.lock().unwrap() = None;
    let poll = Arc::clone(poll);
    std::thread::Builder::new()
        .name("gui-daemon-stop".into())
        .spawn(move || {
            let res = match service::stop_daemon(None, service::STOP_GRACE) {
                Ok(()) => Ok(()),
                Err(wynd_core::ServiceError::NotRunning) => Ok(()),
                Err(e) => Err(e.to_string()),
            };
            *poll.stop_done.lock().unwrap() = Some(res);
            poll.killing.store(false, Ordering::SeqCst);
        })
        .ok();
}

/// Shared bounded log buffer between the log-tail thread and the UI. Keeping
/// the cap in the producer means a hidden-to-tray window (whose egui loop is
/// suspended) still cannot accumulate unbounded events in memory.
pub const LOG_BUFFER_CAP: usize = 2000;

pub type LogBuffer = Arc<Mutex<VecDeque<NfsEvent>>>;

fn push_log(buf: &LogBuffer, ev: NfsEvent) {
    let mut g = buf.lock().unwrap();
    g.push_back(ev);
    while g.len() > LOG_BUFFER_CAP {
        g.pop_front();
    }
}

/// Long-lived log tail. Reconnects after daemon restarts and de-duplicates
/// the daemon's recent-history replay (each subscription starts with up to
/// 500 buffered events) so the GUI log does not show repeated blocks.
pub fn spawn_logs_thread(stop: Arc<AtomicBool>, buf: LogBuffer) {
    std::thread::Builder::new()
        .name("gui-log-stream".into())
        .spawn(move || {
            let mut seen: VecDeque<String> = VecDeque::new();
            let mut seen_set: HashSet<String> = HashSet::new();
            while !stop.load(Ordering::Relaxed) {
                let Some(port) = ipc::advertised_port() else {
                    std::thread::sleep(Duration::from_millis(350));
                    continue;
                };
                let Ok(mut stream) = ipc::LogStream::connect(port) else {
                    std::thread::sleep(Duration::from_millis(350));
                    continue;
                };
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    match stream.next_event() {
                        Ok(Some(ev)) => {
                            let key = serde_json::to_string(&ev).unwrap_or_default();
                            if !seen_set.insert(key.clone()) {
                                continue; // replayed history after reconnect
                            }
                            seen.push_back(key);
                            while seen.len() > 1024 {
                                if let Some(old) = seen.pop_front() {
                                    seen_set.remove(&old);
                                }
                            }
                            push_log(&buf, ev);
                        }
                        Ok(None) => break,
                        Err(_) => break,
                    }
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        })
        .ok();
}
