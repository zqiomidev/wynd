//! Persistent application configuration under `<root>/data/` (portable layout,
//! see [`crate::paths`]).

use crate::error::Result;
use crate::types::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum StorageStrategy {
    #[default]
    Sled,
    DebouncedJson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Audit-log rotation policy. `Never` keeps one ever-growing file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum LogRotate {
    /// Rotate when `audit.log` passes `log_max_bytes` (the GUI offers 10 MB).
    #[default]
    Size,
    /// Rotate once per calendar day.
    Daily,
    /// Keep a single file.
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub exports: Vec<ExportItem>,
    pub version: NfsVersion,
    pub listen_port: u16,
    pub default_allow_all: bool,
    pub storage_strategy: StorageStrategy,
    pub load_meta_on_start: bool,
    pub theme: Theme,
    pub daemon_autostart: bool,
    pub log_level: String,
    pub log_max_lines: usize,
    pub log_max_bytes: u64,
    /// Rotation policy for `data/logs/audit.log`.
    #[serde(default)]
    pub log_rotate: LogRotate,
    /// How many rotated audit logs (`audit.log.1` ... `.N`) to keep.
    #[serde(default = "default_log_keep_files")]
    pub log_keep_files: usize,
    /// Loopback port the daemon advertises in `data/ipc.port`.
    #[serde(default = "default_ipc_port")]
    pub ipc_port: u16,
    /// Closing the window hides the app instead of stopping the daemon.
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    /// Client-side mount point used when generating the paste-ready command.
    #[serde(default = "default_mount_point")]
    pub mount_point: String,
    /// Raw `-o` payload appended to the generated `mount` command.
    #[serde(default = "default_mount_options")]
    pub mount_options: String,
    /// Whether the generated command is prefixed with `sudo`.
    #[serde(default = "default_client_sudo")]
    pub client_sudo: bool,
}

fn default_mount_point() -> String {
    "/mnt/nfs".into()
}

fn default_mount_options() -> String {
    "vers=3,nolock,proto=tcp".into()
}

fn default_client_sudo() -> bool {
    true
}

fn default_ipc_port() -> u16 {
    crate::ipc::IPC_PORT
}

/// Default number of numbered audit-log backups kept after rotation.
pub fn default_log_keep_files() -> usize {
    7
}

fn default_close_to_tray() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            // The bundled share/ dir is the out-of-the-box export, so a freshly
            // unzipped install is immediately usable without picking a folder.
            exports: vec![ExportItem::new(
                crate::paths::share_dir().display().to_string(),
                "/share",
            )],
            version: NfsVersion::V3,
            listen_port: 2049,
            default_allow_all: true,
            storage_strategy: StorageStrategy::Sled,
            load_meta_on_start: true,
            theme: Theme::System,
            daemon_autostart: false,
            log_level: "info".into(),
            log_max_lines: 10_000,
            log_max_bytes: 10 * 1024 * 1024,
            log_rotate: LogRotate::Size,
            log_keep_files: default_log_keep_files(),
            ipc_port: default_ipc_port(),
            close_to_tray: default_close_to_tray(),
            mount_point: default_mount_point(),
            mount_options: default_mount_options(),
            client_sudo: default_client_sudo(),
        }
    }
}

/// Root data dir: `<root>/data` of the portable install (see [`crate::paths`]).
pub fn data_dir() -> PathBuf {
    let dir = crate::paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    crate::paths::config_path()
}

/// Directory used by the sled metadata backend.
pub fn meta_sled_dir() -> PathBuf {
    crate::paths::meta_sled_dir()
}

/// File used by the debounced-json metadata backend.
pub fn meta_json_path() -> PathBuf {
    crate::paths::meta_json_path()
}

pub fn logs_dir() -> PathBuf {
    crate::paths::logs_dir()
}

impl AppConfig {
    pub fn load_or_default() -> Self {
        Self::load().unwrap_or_default()
    }

    pub fn load() -> Result<Self> {
        let p = config_path();
        let bytes = std::fs::read(&p)?;
        let cfg: Self = serde_json::from_slice(&bytes)?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let p = config_path();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = p.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_serializes_and_back() {
        let c = AppConfig::default();
        let s = serde_json::to_string(&c).unwrap();
        let c2: AppConfig = serde_json::from_str(&s).unwrap();
        assert_eq!(c2.exports.len(), 1);
        assert_eq!(c2.version, NfsVersion::V3);
    }

    #[test]
    fn legacy_config_defaults_log_keep_files() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value.as_object_mut().unwrap().remove("log_keep_files");
        let parsed: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.log_keep_files, default_log_keep_files());
    }

    #[test]
    fn save_and_reload_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        let mut c = AppConfig::default();
        c.exports.push(ExportItem::new("D:/x", "/x"));
        c.theme = Theme::Dark;
        c.save_to(&p).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        let c2: AppConfig = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(c2.exports.len(), 2);
        assert_eq!(c2.theme, Theme::Dark);
    }
}
