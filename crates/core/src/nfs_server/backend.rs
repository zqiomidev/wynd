//! NFSv3 backend lifecycle: owns the Tokio runtime, the TCP listener and the
//! best-effort PORTMAP v2 responder.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use wynd_nfs::tcp::{NFSTcp, NFSTcpListener};

use super::portmap;
use super::vfs::{VfsHandle, VfsInner};
use crate::error::{Result, ServiceError};
use crate::protocol::{EventCallback, ModeStore, NfsProtocolBackend};
use crate::types::{ExportConfig, ExportItem, NfsVersion};

struct Running {
    runtime: tokio::runtime::Runtime,
}

pub struct NfsV3Backend {
    inner: Arc<VfsInner>,
    running: Mutex<Option<Running>>,
}

impl NfsV3Backend {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(VfsInner::new()),
            running: Mutex::new(None),
        }
    }
}

impl Default for NfsV3Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl NfsProtocolBackend for NfsV3Backend {
    fn version(&self) -> NfsVersion {
        NfsVersion::V3
    }

    fn is_running(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    fn start(&self, cfg: &ExportConfig) -> Result<()> {
        let mut guard = self.running.lock().unwrap();
        if guard.is_some() {
            return Err(ServiceError::AlreadyRunning);
        }
        let port = cfg.listen_port;
        if port == 0 {
            return Err(ServiceError::Other("NFS 监听端口不能为 0".into()));
        }
        self.inner.set_exports(&cfg.exports);
        self.inner.set_default_allow_all(cfg.default_allow_all);

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("wynd-nfs")
            .build()
            .map_err(|e| ServiceError::Other(format!("无法创建 NFS 运行时：{}", e)))?;

        let vfs = VfsHandle(Arc::clone(&self.inner));
        let listener = runtime
            .block_on(NFSTcpListener::bind(&format!("0.0.0.0:{}", port), vfs))
            .map_err(|e| ServiceError::Other(format!("无法监听 NFS 端口 {}：{}", port, e)))?;
        runtime.spawn(async move {
            if let Err(e) = listener.handle_forever().await {
                eprintln!("[wynd-nfs] NFS listener stopped: {}", e);
            }
        });
        // rpcbind on 111 is only a convenience for clients that omit
        // port=/mountport=; binding failure is non-fatal.
        portmap::spawn(&runtime, port);

        *guard = Some(Running { runtime });
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        if let Some(running) = self.running.lock().unwrap().take() {
            running.runtime.shutdown_timeout(Duration::from_secs(2));
        }
        Ok(())
    }

    fn reload_exports(&self, exports: &[ExportItem]) -> Result<()> {
        self.inner.set_exports(exports);
        Ok(())
    }

    fn subscribe_events(&self, cb: EventCallback) {
        self.inner.subscribe_events(cb);
    }

    fn attach_mode_store(&self, store: Arc<dyn ModeStore>) {
        self.inner.set_mode_store(store);
    }
}

impl Drop for NfsV3Backend {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn rpc_call(xid: u32, prog: u32, vers: u32, proc_id: u32, args: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        for v in [xid, 0, 2, prog, vers, proc_id] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        for v in [0u32, 0, 0, 0] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        body.extend_from_slice(args);
        let mut framed = (0x8000_0000u32 | body.len() as u32).to_be_bytes().to_vec();
        framed.extend_from_slice(&body);
        framed
    }

    fn exchange(stream: &mut TcpStream, msg: &[u8]) -> Vec<u8> {
        stream.write_all(msg).unwrap();
        let mut hdr = [0u8; 4];
        stream.read_exact(&mut hdr).unwrap();
        let len = (u32::from_be_bytes(hdr) & 0x7fff_ffff) as usize;
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).unwrap();
        buf
    }

    fn free_port() -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }

    #[test]
    fn tcp_listener_serves_mount_and_nfs_getattr() {
        let dir = tempfile::tempdir().unwrap();
        let mut item = ExportItem::new(dir.path().to_string_lossy().to_string(), "/share");
        item.version = NfsVersion::V3;
        let cfg = ExportConfig {
            listen_port: free_port(),
            default_allow_all: true,
            exports: vec![item],
        };
        let backend = NfsV3Backend::new();
        backend.start(&cfg).unwrap();
        assert!(backend.is_running());

        let mut stream = TcpStream::connect(("127.0.0.1", cfg.listen_port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        // NFS NULL
        let reply = exchange(&mut stream, &rpc_call(1, 100003, 3, 0, &[]));
        assert_eq!(&reply[4..8], &1u32.to_be_bytes()); // REPLY
        assert_eq!(&reply[8..12], &0u32.to_be_bytes()); // MSG_ACCEPTED

        // MOUNT EXPORT lists /share
        let reply = exchange(&mut stream, &rpc_call(2, 100005, 3, 5, &[]));
        assert!(reply.windows(6).any(|w| w == b"/share"));

        // MOUNT MNT returns an opaque file handle.
        let mut args = Vec::new();
        args.extend_from_slice(&6u32.to_be_bytes());
        args.extend_from_slice(b"/share");
        args.extend_from_slice(&[0, 0]);
        let reply = exchange(&mut stream, &rpc_call(3, 100005, 3, 1, &args));
        assert_eq!(&reply[24..28], &0u32.to_be_bytes()); // MNT3_OK
        let fh_len = u32::from_be_bytes(reply[28..32].try_into().unwrap()) as usize;
        let fh = &reply[32..32 + fh_len];

        // NFS GETATTR on the returned handle reports a directory (ftype=2).
        let mut gargs = Vec::new();
        gargs.extend_from_slice(&(fh_len as u32).to_be_bytes());
        gargs.extend_from_slice(fh);
        let reply = exchange(&mut stream, &rpc_call(4, 100003, 3, 1, &gargs));
        assert_eq!(&reply[24..28], &0u32.to_be_bytes()); // NFS3_OK
        assert_eq!(&reply[28..32], &2u32.to_be_bytes()); // NF3DIR

        backend.stop().unwrap();
        assert!(!backend.is_running());
    }
}
