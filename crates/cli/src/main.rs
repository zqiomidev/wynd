//! Wynd CLI — machine-friendly thin shell.
//!
//! Every command supports `--json` and returns conventional exit codes:
//!   0 success · 1 argument/general error · 2 daemon not running · 3+ backend error

use std::io::{Read, Write};
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use wynd_core::config::AppConfig;
use wynd_core::error::ServiceError;
use wynd_core::ipc::{self, Request, Response};
use wynd_core::meta;
use wynd_core::service;
use wynd_core::types::{ExportItem, NfsVersion};

#[cfg(windows)]
mod env_reg;

const EXIT_OK: i32 = 0;
const EXIT_ARG: i32 = 1;
const EXIT_NO_DAEMON: i32 = 2;

#[derive(Parser)]
#[command(name = meta::BIN_CLI, version, about = meta::DESCRIPTION)]
struct Cli {
    /// Output machine-readable JSON on stdout.
    #[arg(long, global = true)]
    json: bool,
    /// IPC port of the daemon. Defaults to env WYND_IPC_PORT, then the port
    /// advertised by a running daemon (`ipc.port`), then the compiled default.
    #[arg(long, global = true)]
    port: Option<u16>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show daemon / service status (alias: `status`).
    Status,
    /// Control the daemon / NFS service.
    Daemon {
        #[command(subcommand)]
        action: DaemonCmd,
    },
    /// Manage NFS exports.
    Export {
        #[command(subcommand)]
        action: ExportCmd,
    },
    /// Read / write configuration.
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// Audit log streaming.
    Logs {
        #[command(subcommand)]
        action: LogsCmd,
    },
    /// chmod metadata store.
    Meta {
        #[command(subcommand)]
        action: MetaCmd,
    },
    /// Manage user environment variables (adds <root>\bin to PATH).
    Env {
        #[command(subcommand)]
        action: EnvCmd,
    },
}

#[derive(Subcommand)]
enum EnvCmd {
    /// Append <root>\bin to the user PATH.
    Install,
    /// Remove <root>\bin from the user PATH.
    Uninstall,
    /// Show install root, data/share dirs and current PATH state.
    Show,
}

#[derive(Subcommand)]
enum DaemonCmd {
    Start,
    Stop,
    /// Terminate the daemon process itself (graceful flush).
    Kill,
    Status,
    /// Manage per-user logon autostart (HKCU Run entry).
    Autostart {
        #[arg(value_enum)]
        action: Toggle,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Toggle {
    On,
    Off,
    Status,
}

#[derive(Subcommand)]
enum ExportCmd {
    List,
    Add {
        path: String,
        export_point: String,
        /// Read-write (default); use --ro for read-only.
        #[arg(long)]
        rw: bool,
        #[arg(long)]
        ro: bool,
        /// Allowed client CIDR, repeatable.
        #[arg(long = "allow")]
        allow: Vec<String>,
        /// Protocol version: v3 (default) or v4.
        #[arg(long, default_value = "v3")]
        version: String,
    },
    Remove {
        export_point: String,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Get,
    Set {
        /// Path to a JSON config file (reads stdin if omitted / "-").
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum LogsCmd {
    /// Stream audit events as they arrive.
    Stream,
}

#[derive(Subcommand)]
enum MetaCmd {
    List,
    Clear,
    Stats,
}

fn main() {
    let cli = Cli::parse();
    let code = run(cli);
    std::process::exit(code);
}

fn run(cli: Cli) -> i32 {
    let json = cli.json;
    let explicit_port = cli.port;
    // Resolve the live daemon port lazily. Unlike a bare `ipc.port` read, this
    // verifies the port actually answers a Status request, so a stale file left
    // by a crashed daemon fails fast with exit code 2 instead of timing out.
    let port = || match explicit_port {
        Some(p) => service::live_port(Some(p)),
        None => service::live_port(None),
    };
    match cli.cmd {
        Cmd::Status
        | Cmd::Daemon {
            action: DaemonCmd::Status,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::Status)),
        Cmd::Daemon {
            action: DaemonCmd::Start,
        } => {
            if service::live_port(explicit_port).is_none() {
                if json {
                    eprintln!("{}", json!({ "info": "spawning daemon" }));
                } else {
                    eprintln!("[cli] starting background daemon...");
                }
            }
            let p = match service::ensure_running(explicit_port, service::START_TIMEOUT) {
                Ok(p) => p,
                Err(e) => {
                    emit_err(json, &e.to_string(), EXIT_ARG);
                    return EXIT_ARG;
                }
            };
            with_daemon_running(json, Some(p), |p| {
                ipc::send_request(p, &Request::DaemonStart)
            })
        }
        Cmd::Daemon {
            action: DaemonCmd::Stop,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::DaemonStop)),
        Cmd::Daemon {
            action: DaemonCmd::Kill,
        } => {
            let live = service::live_port(explicit_port);
            let pid_alive = service::daemon_pid()
                .map(service::daemon_pid_alive)
                .unwrap_or(false);
            if live.is_none() && !pid_alive {
                service::cleanup_stale_files();
                emit_err(
                    json,
                    "daemon is not running; start it with `wynd daemon start`",
                    EXIT_NO_DAEMON,
                );
                return EXIT_NO_DAEMON;
            }
            match service::stop_daemon(explicit_port, service::STOP_GRACE) {
                Ok(()) => {
                    if json {
                        println!("{}", json!({ "ok": true, "daemon": "stopped" }));
                    } else {
                        println!("daemon stopped");
                    }
                    EXIT_OK
                }
                Err(ServiceError::NotRunning) => {
                    emit_err(json, "daemon is not running", EXIT_NO_DAEMON);
                    EXIT_NO_DAEMON
                }
                Err(e) => {
                    emit_err(json, &e.to_string(), EXIT_ARG);
                    EXIT_ARG
                }
            }
        }
        Cmd::Daemon {
            action: DaemonCmd::Autostart { action },
        } => run_autostart(json, explicit_port, action),
        Cmd::Env { action } => run_env(json, action),
        Cmd::Export {
            action: ExportCmd::List,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::ExportList)),
        Cmd::Export {
            action:
                ExportCmd::Add {
                    path,
                    export_point,
                    rw,
                    ro,
                    allow,
                    version,
                },
        } => {
            let ver = match version.as_str() {
                "v3" => NfsVersion::V3,
                "v4" => NfsVersion::V4,
                other => {
                    emit_err(json, &format!("unknown version: {}", other), EXIT_ARG);
                    return EXIT_ARG;
                }
            };
            let mut item = ExportItem::new(path, export_point);
            item.read_write = !(ro && !rw);
            item.allow_cidrs = allow;
            item.version = ver;
            with_daemon_running(json, port(), |p| {
                ipc::send_request(p, &Request::ExportAdd { item })
            })
        }
        Cmd::Export {
            action: ExportCmd::Remove { export_point },
        } => with_daemon_running(json, port(), |p| {
            ipc::send_request(
                p,
                &Request::ExportRemove {
                    export_path: export_point,
                },
            )
        }),
        Cmd::Config {
            action: ConfigCmd::Get,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::ConfigGet)),
        Cmd::Config {
            action: ConfigCmd::Set { file },
        } => {
            let cfg = match load_config_input(file) {
                Ok(c) => c,
                Err(e) => {
                    emit_err(json, &e, EXIT_ARG);
                    return EXIT_ARG;
                }
            };
            with_daemon_running(json, port(), |p| {
                ipc::send_request(p, &Request::ConfigSet { config: cfg })
            })
        }
        Cmd::Logs {
            action: LogsCmd::Stream,
        } => stream_logs(json, port()),
        Cmd::Meta {
            action: MetaCmd::List,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::MetaList)),
        Cmd::Meta {
            action: MetaCmd::Clear,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::MetaClear)),
        Cmd::Meta {
            action: MetaCmd::Stats,
        } => with_daemon_running(json, port(), |p| ipc::send_request(p, &Request::MetaStats)),
    }
}

/// `daemon autostart on|off|status`: toggles the HKCU Run entry *and* keeps
/// `config.json` in sync (through the daemon when it is running), so the GUI
/// switch and the CLI always show the same answer.
fn run_autostart(json: bool, explicit_port: Option<u16>, action: Toggle) -> i32 {
    let want = match action {
        Toggle::Status => None,
        Toggle::On => Some(true),
        Toggle::Off => Some(false),
    };
    if let Some(enabled) = want {
        if let Err(e) = service::set_autostart(enabled) {
            emit_err(json, &e.to_string(), EXIT_ARG);
            return EXIT_ARG;
        }
        // Mirror into config: via the daemon if reachable (it owns config),
        // otherwise directly on disk for the next daemon start.
        let live = match explicit_port {
            Some(p) => service::live_port(Some(p)),
            None => service::live_port(None),
        };
        if let Some(p) = live {
            if let Ok(Response::Config { mut config }) = ipc::send_request(p, &Request::ConfigGet) {
                if config.daemon_autostart != enabled {
                    config.daemon_autostart = enabled;
                    match ipc::send_request(p, &Request::ConfigSet { config }) {
                        Ok(Response::Ok) => {}
                        Ok(Response::Error { message, code }) => {
                            emit_err(json, &message, code);
                            return code;
                        }
                        Ok(_) => {}
                        Err(e) => {
                            emit_err(json, &e.to_string(), EXIT_ARG);
                            return EXIT_ARG;
                        }
                    }
                }
            }
        } else {
            let mut config = AppConfig::load_or_default();
            config.daemon_autostart = enabled;
            let _ = config.save();
        }
    }
    let st = service::autostart_status();
    if json {
        println!(
            "{}",
            json!({
                "enabled": st.enabled,
                "command": st.command,
                "expected": st.expected,
            })
        );
    } else if st.enabled {
        println!(
            "autostart: enabled\n  command: {}",
            st.command.as_deref().unwrap_or("")
        );
        if st.command.as_deref() != Some(st.expected.as_str()) {
            println!("  note: registered path differs from this install; run `daemon autostart on` to refresh");
        }
    } else {
        println!("autostart: disabled");
    }
    EXIT_OK
}

/// If a daemon port is known and reachable, execute `f` with it. Otherwise
/// report not-running (fail-fast: `None` means nothing advertised a port).
fn with_daemon_running<F>(json: bool, port: Option<u16>, f: F) -> i32
where
    F: FnOnce(u16) -> wynd_core::Result<Response>,
{
    let Some(p) = port else {
        emit_err(
            json,
            "daemon is not running; start it with `wynd daemon start`",
            EXIT_NO_DAEMON,
        );
        return EXIT_NO_DAEMON;
    };
    match f(p) {
        Ok(resp) => emit_resp(json, &resp),
        Err(ServiceError::NotRunning) => {
            emit_err(
                json,
                "daemon is not running; start it with `wynd daemon start`",
                EXIT_NO_DAEMON,
            );
            EXIT_NO_DAEMON
        }
        Err(e) => {
            emit_err(json, &e.to_string(), EXIT_ARG);
            EXIT_ARG
        }
    }
}

fn emit_resp(json: bool, resp: &Response) -> i32 {
    match resp {
        Response::Error { message, code } => {
            emit_err(json, message, *code);
            *code
        }
        Response::Ok => {
            if json {
                println!("{}", json!({ "ok": true }));
            } else {
                println!("ok");
            }
            EXIT_OK
        }
        other => {
            let v = response_to_value(other);
            if json {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                print_human(other);
            }
            EXIT_OK
        }
    }
}

fn emit_err(json: bool, msg: &str, code: i32) {
    if json {
        let _ = writeln!(
            std::io::stderr(),
            "{}",
            json!({ "error": msg, "code": code })
        );
    } else {
        eprintln!("error: {}", msg);
    }
}

fn response_to_value(resp: &Response) -> Value {
    match resp {
        Response::Status {
            running,
            version,
            exports,
            uptime_ms,
            daemon_uptime_ms,
            pid,
            listen_port,
            server_ips,
            error,
        } => json!({
            "daemon_running": true, "running": running, "version": version,
            "exports": exports, "uptime_ms": uptime_ms,
            "daemon_uptime_ms": daemon_uptime_ms, "pid": pid,
            "listen_port": listen_port, "server_ips": server_ips, "error": error
        }),
        Response::ExportList { exports } => json!({ "exports": exports }),
        Response::Config { config } => json!({ "config": config }),
        Response::MetaList { records } => json!({ "records": records }),
        Response::MetaStatsResponse { stats } => json!({ "stats": stats }),
        Response::LogEvent { event } => json!({ "event": event }),
        Response::Ok => json!({ "ok": true }),
        Response::Error { message, code } => json!({ "error": message, "code": code }),
        Response::End => json!({ "end": true }),
    }
}

fn print_human(resp: &Response) {
    match resp {
        Response::Status {
            running,
            version,
            exports,
            uptime_ms,
            daemon_uptime_ms,
            pid,
            listen_port,
            server_ips,
            error,
        } => {
            let state = if *running { "running" } else { "stopped" };
            println!(
                "daemon:   running (pid {}, up {}s)",
                pid,
                daemon_uptime_ms / 1000
            );
            println!("status:   {}", state);
            println!("version:  {}", version);
            println!("exports:  {}", exports);
            println!("listen:   0.0.0.0:{}", listen_port);
            println!("uptime:   {}ms", uptime_ms);
            println!("server ips: {}", server_ips.join(", "));
            if let Some(e) = error {
                println!("error:    {}", e);
            }
        }
        Response::ExportList { exports } => {
            if exports.is_empty() {
                println!("(no exports)");
            } else {
                println!(
                    "{:<24} {:<14} {:<6} LOCAL_PATH",
                    "EXPORT_PATH", "VERSION", "MODE"
                );
                for e in exports {
                    println!(
                        "{:<24} {:<14} {:<6} {}",
                        e.export_path,
                        e.version,
                        if e.read_write { "rw" } else { "ro" },
                        e.local_path
                    );
                }
            }
        }
        Response::Config { config } => {
            println!(
                "{}",
                serde_json::to_string_pretty(config).unwrap_or_default()
            );
        }
        Response::MetaList { records } => {
            if records.is_empty() {
                println!("(no metadata)");
            } else {
                for r in records {
                    println!(
                        "export={} file_index={} mode=0o{:o} client={} ts={}",
                        r.export_id, r.file_index, r.nfs_mode, r.client_ip, r.last_modify_ts
                    );
                }
            }
        }
        Response::MetaStatsResponse { stats } => {
            println!("records: {}", stats.count);
            println!("db_size: {} bytes", stats.db_size_bytes);
        }
        _ => {}
    }
}

/// Env management is Windows-only; other targets get a clear error.
#[cfg(not(windows))]
mod env_reg {
    use serde_json::Value;

    pub struct EnvReport {
        pub json: Value,
        pub human: String,
    }

    fn unsupported() -> Result<EnvReport, String> {
        Err("env management is only supported on Windows".into())
    }

    pub fn show() -> Result<EnvReport, String> {
        unsupported()
    }

    pub fn install() -> Result<EnvReport, String> {
        unsupported()
    }

    pub fn uninstall() -> Result<EnvReport, String> {
        unsupported()
    }
}

fn run_env(json: bool, action: EnvCmd) -> i32 {
    let outcome = match action {
        EnvCmd::Show => env_reg::show(),
        EnvCmd::Install => env_reg::install(),
        EnvCmd::Uninstall => env_reg::uninstall(),
    };
    match outcome {
        Ok(report) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report.json).unwrap_or_default()
                );
            } else {
                println!("{}", report.human);
            }
            EXIT_OK
        }
        Err(e) => {
            emit_err(json, &e, EXIT_ARG);
            EXIT_ARG
        }
    }
}

fn load_config_input(file: Option<PathBuf>) -> std::result::Result<AppConfig, String> {
    let mut buf = String::new();
    match file {
        Some(p) if p.to_str() != Some("-") => {
            buf = std::fs::read_to_string(&p).map_err(|e| format!("read config file: {}", e))?;
        }
        _ => {
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("read stdin: {}", e))?;
        }
    }
    parse_config_input(&buf)
}

/// Accept both a bare `AppConfig` and the `{"config": ...}` envelope emitted
/// by `wynd config get --json`, so `config get | config set` round-trips.
fn parse_config_input(text: &str) -> std::result::Result<AppConfig, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("parse config json: {}", e))?;
    let cfg = value.get("config").unwrap_or(&value);
    serde_json::from_value(cfg.clone()).map_err(|e| format!("parse config json: {}", e))
}

fn stream_logs(json: bool, port: Option<u16>) -> i32 {
    let Some(p) = port else {
        emit_err(json, "daemon is not running", EXIT_NO_DAEMON);
        return EXIT_NO_DAEMON;
    };
    let mut stream = match ipc::LogStream::connect(p) {
        Ok(s) => s,
        Err(ServiceError::NotRunning) => {
            emit_err(json, "daemon is not running", EXIT_NO_DAEMON);
            return EXIT_NO_DAEMON;
        }
        Err(e) => {
            emit_err(json, &e.to_string(), EXIT_ARG);
            return EXIT_ARG;
        }
    };
    loop {
        match stream.next_event() {
            Ok(Some(ev)) => {
                if json {
                    println!("{}", serde_json::to_string(&ev).unwrap_or_default());
                } else {
                    let dt = chrono::DateTime::from_timestamp_millis(ev.ts)
                        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
                        .unwrap_or_else(|| ev.ts.to_string());
                    let extra = ev
                        .chmod
                        .as_ref()
                        .map(|c| {
                            format!(
                                " chmod(file_index={}, mode=0o{:o})",
                                c.win_file_index, c.nfs_mode
                            )
                        })
                        .unwrap_or_default();
                    println!(
                        "{} {:<16} {:<12} {:<8} {}{}",
                        dt, ev.client_ip, ev.export_path, ev.op, ev.result, extra
                    );
                }
                let _ = std::io::stdout().flush();
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
    EXIT_OK
}

#[allow(dead_code)]
fn _ensure_version() -> NfsVersion {
    NfsVersion::V3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_set_accepts_bare_and_get_json_envelope() {
        let cfg = AppConfig::default();
        let bare = serde_json::to_string(&cfg).unwrap();
        let envelope = format!("{{\"config\": {}}}", bare);
        assert_eq!(parse_config_input(&bare).unwrap(), cfg);
        assert_eq!(parse_config_input(&envelope).unwrap(), cfg);
        assert!(parse_config_input("{\"config\": {}}").is_err());
    }
}
