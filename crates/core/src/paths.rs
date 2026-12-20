//! Portable ("unzip and run") directory layout.
//!
//! ```text
//! <root>\
//!   bin\          wynd.exe  (CLI — the bare `wynd` command on PATH)
//!   wynd-gui.exe  GUI launcher
//!   wynd-daemon.exe  background service
//!   data\         config.json, logs\, meta.sled\, ipc.port, daemon.out.log
//!   share\        default export root (exported as /share)
//! ```
//!
//! The root is derived from the **executable location**, never from the process
//! CWD. That matters because `wynd daemon start` spawns the daemon, and a
//! child inherits the *caller's* working directory: a CWD-based data dir would
//! silently give the same install several different configs depending on where
//! it was launched from.
//!
//! Resolution order:
//!   1. `WYND_HOME` environment variable (lets you keep data elsewhere)
//!   2. exe dir named `bin` -> its parent (packaged layout)
//!   3. the exe dir itself (flat layout, e.g. `target\debug` during development)

use std::path::{Path, PathBuf};

/// Root of the portable install.
pub fn root() -> PathBuf {
    if let Some(v) = std::env::var_os("WYND_HOME") {
        let p = PathBuf::from(v);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    match exe_dir() {
        Some(dir) => root_from_exe_dir(&dir),
        // No executable path (rare): fall back to CWD rather than failing.
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Pure helper so the rule is testable without touching `current_exe()`.
fn root_from_exe_dir(dir: &Path) -> PathBuf {
    let is_bin = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("bin"))
        .unwrap_or(false);
    if is_bin {
        if let Some(parent) = dir.parent() {
            return parent.to_path_buf();
        }
    }
    dir.to_path_buf()
}

/// Writable state root: `<root>\data`.
pub fn data_dir() -> PathBuf {
    root().join("data")
}

/// Where the executables live — literally this exe's own directory. In the
/// packaged layout that is `<root>\bin`; during development it is
/// `target\debug`. Using the exe dir directly avoids advertising a `bin\`
/// folder that does not exist in a flat layout.
pub fn bin_dir() -> PathBuf {
    exe_dir().unwrap_or_else(|| root().join("bin"))
}

/// Default export root: `<root>\share`.
pub fn share_dir() -> PathBuf {
    root().join("share")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// Directory used by the sled metadata backend (chmod state).
pub fn meta_sled_dir() -> PathBuf {
    data_dir().join("meta.sled")
}

/// File used by the debounced-json metadata backend.
pub fn meta_json_path() -> PathBuf {
    data_dir().join("meta.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Port advertised by a running daemon (removed on graceful shutdown).
pub fn ipc_port_path() -> PathBuf {
    data_dir().join("ipc.port")
}

/// stdout/stderr sink for a daemon spawned by the CLI.
pub fn daemon_log_path() -> PathBuf {
    data_dir().join("daemon.out.log")
}

/// Snapshot of the user PATH taken before the first `env install`.
pub fn env_backup_path() -> PathBuf {
    data_dir().join("env-backup.json")
}

/// Create `data\`, `data\logs\` and `share\` if they do not exist yet.
pub fn ensure_layout() -> std::io::Result<()> {
    std::fs::create_dir_all(logs_dir())?;
    std::fs::create_dir_all(share_dir())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_layout_uses_parent_of_bin() {
        let d = Path::new("D:\\apps\\Wynd\\bin");
        assert_eq!(root_from_exe_dir(d), PathBuf::from("D:\\apps\\Wynd"));
    }

    #[test]
    fn bin_match_is_case_insensitive() {
        let d = Path::new("D:\\apps\\Wynd\\BIN");
        assert_eq!(root_from_exe_dir(d), PathBuf::from("D:\\apps\\Wynd"));
    }

    #[test]
    fn flat_layout_uses_exe_dir() {
        let d = Path::new("D:\\Workplace\\Codes\\wynd\\target\\debug");
        assert_eq!(root_from_exe_dir(d), d);
    }

    #[test]
    fn paths_are_nested_under_root() {
        let root = root();
        assert_eq!(data_dir(), root.join("data"));
        assert_eq!(share_dir(), root.join("share"));
        assert!(config_path().starts_with(data_dir()));
        assert!(ipc_port_path().starts_with(data_dir()));
    }

    #[test]
    fn bin_dir_is_the_exe_dir() {
        let exe_dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        assert_eq!(bin_dir(), exe_dir);
    }
}
