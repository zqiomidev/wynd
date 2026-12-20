//! Protocol abstraction (trait + factory) — the multi-version extensibility layer.
//!
//! Adding NFSv4 later = write a new struct implementing [`NfsProtocolBackend`]
//! and register it with [`ProtocolFactory`]. No CLI / GUI / metadata / audit code
//! needs to change, mirroring C++ base-class polymorphism via trait objects.

use crate::error::{Result, ServiceError};
use crate::types::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current wall-clock time as unix milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub type EventCallback = Arc<dyn Fn(NfsEvent) + Send + Sync>;

/// View of persisted chmod metadata, injected by the host so a real protocol
/// backend can restore client-set NFS modes after a restart and drop records
/// once the underlying Windows file is deleted or replaced.
pub trait ModeStore: Send + Sync {
    fn get_mode(&self, export_id: &str, file_index: u64) -> Option<u32>;
    fn invalidate(&self, _export_id: &str, _file_index: u64) {}
}

/// The polymorphic protocol backend. Any NFS version implements this.
pub trait NfsProtocolBackend: Send + Sync {
    fn version(&self) -> NfsVersion;
    fn start(&self, cfg: &ExportConfig) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn reload_exports(&self, exports: &[ExportItem]) -> Result<()>;
    fn subscribe_events(&self, cb: EventCallback);
    fn is_running(&self) -> bool;
    /// Optional hook for backends that expose NFS mode in GETATTR.
    fn attach_mode_store(&self, _store: Arc<dyn ModeStore>) {}
}

pub type BackendCreator = Arc<dyn Fn() -> Arc<dyn NfsProtocolBackend> + Send + Sync>;

/// Registry mapping [`NfsVersion`] -> backend constructor.
#[derive(Default)]
pub struct ProtocolFactory {
    creators: Mutex<HashMap<NfsVersion, BackendCreator>>,
}

impl ProtocolFactory {
    pub fn new() -> Self {
        let f = Self::default();
        // V3: real NFSv3 server (TCP, MOUNT v3 + PORTMAP v2 on the same port).
        f.register(
            NfsVersion::V3,
            Arc::new(|| Arc::new(crate::nfs_server::NfsV3Backend::new())),
        );
        // V4: extension point — registered placeholder, start() returns "not implemented".
        f.register(
            NfsVersion::V4,
            Arc::new(|| Arc::new(MockNfsBackend::new(NfsVersion::V4))),
        );
        f
    }

    pub fn register(&self, v: NfsVersion, c: BackendCreator) {
        self.creators.lock().unwrap().insert(v, c);
    }

    pub fn create(&self, v: NfsVersion) -> Result<Arc<dyn NfsProtocolBackend>> {
        let g = self.creators.lock().unwrap();
        g.get(&v)
            .map(|c| c())
            .ok_or_else(|| ServiceError::Other(format!("no backend registered for {}", v)))
    }

    pub fn available(&self) -> Vec<NfsVersion> {
        let mut v: Vec<NfsVersion> = self.creators.lock().unwrap().keys().copied().collect();
        // Stable display order regardless of HashMap iteration order.
        v.sort_by_key(|x| match x {
            NfsVersion::V3 => 3,
            NfsVersion::V4 => 4,
        });
        v
    }
}

// ---------------------------------------------------------------------------
// Mock backend
// ---------------------------------------------------------------------------
// 协议扩展点占位实现（当前仅 NFSv4 使用，start() 直接返回未实现）。
// 保留它只为演示“新增版本 = 新增一个 NfsProtocolBackend impl 并注册”，
// 并保留一条不依赖真实网络的合成事件调试路径（见下）。

struct MockInner {
    running: Mutex<bool>,
    exports: Mutex<Vec<ExportItem>>,
    callbacks: Mutex<Vec<EventCallback>>,
}

pub struct MockNfsBackend {
    version: NfsVersion,
    inner: Arc<MockInner>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl MockNfsBackend {
    pub fn new(version: NfsVersion) -> Self {
        Self {
            version,
            inner: Arc::new(MockInner {
                running: Mutex::new(false),
                exports: Mutex::new(vec![]),
                callbacks: Mutex::new(vec![]),
            }),
            worker: Mutex::new(None),
        }
    }
}

impl NfsProtocolBackend for MockNfsBackend {
    fn version(&self) -> NfsVersion {
        self.version
    }

    fn is_running(&self) -> bool {
        *self.inner.running.lock().unwrap()
    }

    fn start(&self, cfg: &ExportConfig) -> Result<()> {
        if self.version == NfsVersion::V4 {
            return Err(ServiceError::Other(
                "NFSv4 后端尚未实现（已预留扩展点，注册新实现即可接入）".into(),
            ));
        }
        {
            let mut r = self.inner.running.lock().unwrap();
            if *r {
                return Err(ServiceError::AlreadyRunning);
            }
            *r = true;
        }
        *self.inner.exports.lock().unwrap() = cfg.exports.clone();

        // Synthetic events are a development/test aid, never user-facing data.
        // A release build compiles this path out entirely; even a debug build
        // requires an explicit opt-in, so the access log never fabricates
        // client traffic that someone could mistake for real activity.
        let emit_test_events = cfg!(debug_assertions)
            && std::env::var("WYND_MOCK_EVENTS").ok().as_deref() == Some("1");
        if !emit_test_events {
            return Ok(());
        }

        let inner = Arc::clone(&self.inner);
        let handle = std::thread::Builder::new()
            .name("mock-nfs-events".into())
            .spawn(move || loop {
                // Sleep in short slices so stop() (and daemon shutdown) returns
                // promptly instead of waiting out a full 1.1s tick.
                for _ in 0..22 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    if !*inner.running.lock().unwrap() {
                        return;
                    }
                }
                let exports = inner.exports.lock().unwrap().clone();
                if exports.is_empty() {
                    continue;
                }
                let ex = &exports[rand_range(exports.len())];
                let ops = ["lookup", "read", "write", "chmod"];
                let op = ops[rand_range(ops.len())].to_string();
                let mut ev = NfsEvent {
                    ts: now_ms(),
                    // Clearly synthetic: never impersonate a real LAN client.
                    client_ip: format!("mock-{}", 10 + rand_range(40) as u32),
                    export_path: ex.export_path.clone(),
                    op: op.clone(),
                    result: if rand_range(10) == 0 { "denied" } else { "ok" }.into(),
                    chmod: None,
                };
                if op == "chmod" {
                    let modes = [0o644, 0o755, 0o777, 0o600];
                    ev.chmod = Some(ChmodDetail {
                        win_file_index: 1000 + rand_range(50) as u64,
                        nfs_mode: modes[rand_range(modes.len())],
                    });
                }
                for cb in inner.callbacks.lock().unwrap().iter() {
                    cb(ev.clone());
                }
            })?;
        *self.worker.lock().unwrap() = Some(handle);
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        *self.inner.running.lock().unwrap() = false;
        if let Some(h) = self.worker.lock().unwrap().take() {
            let _ = h.join();
        }
        Ok(())
    }

    fn reload_exports(&self, exports: &[ExportItem]) -> Result<()> {
        *self.inner.exports.lock().unwrap() = exports.to_vec();
        Ok(())
    }

    fn subscribe_events(&self, cb: EventCallback) {
        self.inner.callbacks.lock().unwrap().push(cb);
    }
}

impl Drop for MockNfsBackend {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

// Tiny deterministic RNG (no external crate).
fn rand_u64() -> u64 {
    use std::cell::Cell;
    thread_local! {
        static RNG: Cell<u64> = Cell::new(now_ms() as u64 ^ 0x9E37_79B9_7F4A_7C15);
    }
    RNG.with(|c| {
        let mut x = c.get();
        if x == 0 {
            x = 0xABCDEF12345678;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        c.set(x);
        x
    })
}

fn rand_range(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        (rand_u64() as usize) % n
    }
}
