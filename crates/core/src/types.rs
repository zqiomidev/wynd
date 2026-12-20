//! Shared domain types used across protocol, exports, metadata and IPC.

use serde::{Deserialize, Serialize};

/// Supported (and planned) NFS protocol versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NfsVersion {
    V3,
    V4,
}

impl NfsVersion {
    pub fn as_str(&self) -> &'static str {
        match self {
            NfsVersion::V3 => "v3",
            NfsVersion::V4 => "v4",
        }
    }

    /// All versions known to the factory (including not-yet-implemented placeholders).
    pub fn all() -> &'static [NfsVersion] {
        &[NfsVersion::V3, NfsVersion::V4]
    }
}

impl std::fmt::Display for NfsVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Extra detail carried by a `chmod` event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChmodDetail {
    pub win_file_index: u64,
    pub nfs_mode: u32,
}

/// A protocol-level event emitted by a backend (real or mock).
///
/// `core` subscribes to these and fans them out to: audit log, metadata store,
/// and live IPC subscribers (GUI / CLI `logs stream`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NfsEvent {
    pub ts: i64,
    pub client_ip: String,
    pub export_path: String,
    pub op: String,     // lookup / read / write / chmod
    pub result: String, // ok / denied
    pub chmod: Option<ChmodDetail>,
}

/// One NFS export entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportItem {
    pub id: String,
    pub local_path: String,
    pub export_path: String,
    pub read_write: bool,
    pub allow_cidrs: Vec<String>,
    pub version: NfsVersion,
}

impl ExportItem {
    pub fn new(local_path: impl Into<String>, export_path: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            local_path: local_path.into(),
            export_path: export_path.into(),
            read_write: true,
            allow_cidrs: vec![],
            version: NfsVersion::V3,
        }
    }
}

/// Bundle passed to a backend when it starts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportConfig {
    pub listen_port: u16,
    pub default_allow_all: bool,
    pub exports: Vec<ExportItem>,
}
