//! IPC message types + a tiny newline-delimited JSON transport over TCP loopback.
//!
//! Transport note: the spec names Windows named pipes as the production default.
//! For localhost testing (no UAC, no pipe-ACL surprises) we use a 127.0.0.1 TCP
//! socket. The message contract is transport-agnostic, so swapping in a named
//! pipe later only touches this module.

use crate::config::AppConfig;
use crate::error::{Result, ServiceError};
use crate::metadata::{MetaRecord, MetaStats};
use crate::types::*;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

/// Preferred IPC port. Chosen below the Windows dynamic range (49152-65535) so
/// it is not usually inside a Hyper-V / WSL / Docker reserved port range. This
/// is still only a hint: if it cannot be bound (fail with `WSAEACCES` / os
/// error 10013), the daemon falls back to an ephemeral port and records it in
/// `ipc.port` — see `bind_listener`.
pub const IPC_PORT: u16 = 19421;

/// File where the daemon advertises the port it actually bound, so clients can
/// discover it without a fixed port or elevation. Lives in `<root>/data/` so it
/// always travels with the portable install.
pub fn ipc_port_file() -> PathBuf {
    crate::paths::ipc_port_path()
}

/// Port the daemon should *try* to bind: explicit `WYND_IPC_PORT` else the
/// compiled default. The actual bound port may differ (see `bind_listener`).
pub fn daemon_preferred_port() -> u16 {
    std::env::var("WYND_IPC_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .or_else(|| {
            // Config wins over the compiled default so the port can be changed
            // from the settings page without rebuilding.
            crate::config::AppConfig::load()
                .ok()
                .map(|c| c.ipc_port)
                .filter(|p| *p != 0)
        })
        .unwrap_or(IPC_PORT)
}

/// The port a running daemon has advertised: `WYND_IPC_PORT` env, or its
/// `ipc.port` file. Returns `None` if nothing has advertised one. Because every
/// daemon writes `ipc.port` on bind, `None` reliably means "no daemon running"
/// — clients use this to fail fast instead of timing out on a blind default
/// port that may sit inside a Windows reserved range (silent SYN drop).
pub fn advertised_port() -> Option<u16> {
    if let Some(p) = std::env::var("WYND_IPC_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
    {
        return Some(p);
    }
    std::fs::read_to_string(ipc_port_file())
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
}

/// Port a client should connect to: advertised port else the compiled default.
pub fn client_port() -> u16 {
    advertised_port().unwrap_or(IPC_PORT)
}

fn write_port_file(port: u16) -> Result<()> {
    let path = ipc_port_file();
    let parent = path
        .parent()
        .ok_or_else(|| ServiceError::Other("ipc.port has no parent dir".into()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| ServiceError::Other(format!("create data dir: {}", e)))?;
    std::fs::write(&path, port.to_string())
        .map_err(|e| ServiceError::Other(format!("write ipc.port: {}", e)))?;
    Ok(())
}

/// Remove the advertised port on graceful shutdown so clients fail fast instead
/// of connecting to a port that is no longer served. Best-effort: a locked or
/// missing file is not an error.
pub fn clear_port_file() {
    let _ = std::fs::remove_file(ipc_port_file());
}

/// Publish the port the daemon actually bound in `data/ipc.port`.
///
/// Deliberately separate from [`bind_listener`]: the file is the readiness
/// signal, so it must only be written once the daemon has finished
/// initialising and is about to enter its accept loop. Writing it at bind time
/// would advertise a half-initialised daemon (and leave a stale file behind
/// when state initialisation fails).
pub fn advertise_port(port: u16) -> Result<()> {
    write_port_file(port)
}

/// Bind the IPC listener on `preferred`; if that fails (e.g. inside a Windows
/// reserved port range), fall back to an OS-assigned ephemeral port and record
/// it in `ipc.port` so clients can find it. Returns `(listener, actual_port)`.
pub fn bind_listener(preferred: u16) -> Result<(TcpListener, u16)> {
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", preferred)
        .parse()
        .map_err(|_| ServiceError::Other("bad ipc addr".into()))?;
    match TcpListener::bind(addr) {
        Ok(listener) => Ok((listener, preferred)),
        Err(e) => {
            eprintln!(
                "[{}] bind 127.0.0.1:{} failed ({}); \
                 falling back to an ephemeral port",
                crate::meta::BIN_DAEMON,
                preferred,
                e
            );
            let listener = TcpListener::bind("127.0.0.1:0")
                .map_err(|e2| ServiceError::Other(format!("bind ipc ephemeral: {}", e2)))?;
            let actual = listener
                .local_addr()
                .map_err(|e| ServiceError::Other(format!("local_addr: {}", e)))?
                .port();
            Ok((listener, actual))
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Request {
    Status,
    DaemonStart,
    DaemonStop,
    /// Ask the daemon process itself to exit (graceful flush + cleanup).
    DaemonShutdown,
    ExportList,
    ExportAdd {
        item: ExportItem,
    },
    ExportRemove {
        export_path: String,
    },
    /// Atomic in-place edit of an existing export (identified by its old
    /// export path). Unlike remove+add this cannot lose the old entry when the
    /// new item is rejected, and it keeps the row's position in the table.
    ExportUpdate {
        old_export_path: String,
        item: ExportItem,
    },
    /// Re-read `data/config.json` from disk and reload the backend exports.
    ReloadExports,
    ConfigGet,
    ConfigSet {
        config: AppConfig,
    },
    LogsSubscribe,
    MetaList,
    MetaClear,
    MetaStats,
    LogsClear,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Response {
    Status {
        running: bool,
        version: String,
        exports: usize,
        /// How long the *service* has been running (0 when stopped).
        uptime_ms: u64,
        /// How long the daemon process itself has been running.
        #[serde(default)]
        daemon_uptime_ms: u64,
        #[serde(default)]
        pid: u32,
        #[serde(default)]
        listen_port: u16,
        server_ips: Vec<String>,
        error: Option<String>,
    },
    ExportList {
        exports: Vec<ExportItem>,
    },
    Config {
        config: AppConfig,
    },
    MetaList {
        records: Vec<MetaRecord>,
    },
    MetaStatsResponse {
        stats: MetaStats,
    },
    LogEvent {
        event: NfsEvent,
    },
    Ok,
    Error {
        message: String,
        code: i32,
    },
    End,
}

pub fn write_msg<W: Write>(w: &mut W, msg: &impl Serialize) -> Result<()> {
    let line = serde_json::to_string(msg)?;
    w.write_all(line.as_bytes())?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}

/// Upper bound on one IPC JSON line (64 KiB). A single config/exports
/// message is a few KB; a bound prevents a local peer from growing the
/// daemon's memory without limit by sending an unterminated line.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// Read one newline-terminated message line. Returns Ok(None) on EOF, or an
/// error if the line exceeds [`MAX_LINE_BYTES`].
pub fn read_line<R: BufRead>(r: &mut R) -> Result<Option<String>> {
    let mut line = String::new();
    // UFCS on `r` (a `&mut R`) avoids auto-deref trying to move `*r`.
    let mut limited = std::io::Read::take(r, (MAX_LINE_BYTES + 1) as u64);
    let n = limited.read_line(&mut line)?;
    if n == 0 {
        Ok(None)
    } else if line.len() > MAX_LINE_BYTES {
        Err(ServiceError::Other("ipc line too long".into()))
    } else if !line.ends_with('\n') {
        Err(ServiceError::Other("ipc line missing newline".into()))
    } else {
        Ok(Some(line.trim_end().to_string()))
    }
}

pub fn write_request(stream: &mut TcpStream, req: &Request) -> Result<()> {
    write_msg(stream, req)
}

pub fn read_response(stream: &mut TcpStream) -> Result<Response> {
    let mut br = BufReader::new(stream.try_clone()?);
    match read_line(&mut br)? {
        Some(line) => Ok(serde_json::from_str(&line)?),
        None => Err(ServiceError::Other("daemon closed connection".into())),
    }
}

/// One-shot request -> single response.
pub fn send_request(port: u16, req: &Request) -> Result<Response> {
    let mut stream = connect(port)?;
    write_request(&mut stream, req)?;
    read_response(&mut stream)
}

pub fn connect(port: u16) -> Result<TcpStream> {
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", port)
        .parse()
        .map_err(|_| ServiceError::Other("bad ipc addr".into()))?;
    // Loopback connects succeed in <5ms; a refused port can otherwise stall
    // for ~2s on Windows, so keep the timeout short. This matters because
    // clients probe the advertised port with real Status requests.
    let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(150))
        .map_err(|_| ServiceError::NotRunning)?;
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(stream)
}

/// Bind the IPC listener. Shared by the daemon.
pub fn bind(port: u16) -> Result<TcpListener> {
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", port)
        .parse()
        .map_err(|_| ServiceError::Other("bad ipc addr".into()))?;
    TcpListener::bind(addr).map_err(|e| ServiceError::Other(format!("bind ipc: {}", e)))
}

/// Convenience: stream raw response lines from a `LogsSubscribe` connection.
pub struct LogStream {
    reader: BufReader<TcpStream>,
}

impl LogStream {
    pub fn connect(port: u16) -> Result<Self> {
        let mut stream = connect(port)?;
        // The subscription is long-lived and may idle for minutes between
        // events: blocking reads avoid a spurious timeout-driven disconnect
        // (the one-shot 8s read timeout in `connect` is for request/response).
        stream.set_read_timeout(None)?;
        write_request(&mut stream, &Request::LogsSubscribe)?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }

    /// Block until the next event. Returns Ok(None) when the stream ends.
    pub fn next_event(&mut self) -> Result<Option<NfsEvent>> {
        loop {
            match read_line(&mut self.reader)? {
                None => return Ok(None),
                Some(line) => {
                    let resp: Response = serde_json::from_str(&line)?;
                    match resp {
                        Response::LogEvent { event } => return Ok(Some(event)),
                        Response::End => return Ok(None),
                        _ => continue,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip() {
        let req = Request::ExportList;
        let s = serde_json::to_string(&req).unwrap();
        assert!(s.contains("export_list"));
        let back: Request = serde_json::from_str(&s).unwrap();
        matches!(back, Request::ExportList);
    }

    #[test]
    fn read_line_rejects_oversized_lines() {
        let mut ok = std::io::Cursor::new(b"hello\n".to_vec());
        assert_eq!(read_line(&mut ok).unwrap().as_deref(), Some("hello"));
        let mut huge = std::io::Cursor::new(vec![b'a'; MAX_LINE_BYTES + 2]);
        assert!(read_line(&mut huge).is_err());
    }
}
