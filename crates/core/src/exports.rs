//! In-memory export table authority used by the daemon.

use crate::types::ExportItem;
use std::net::Ipv4Addr;
use std::sync::Mutex;

/// Normalize user-entered strings and validate an export entry.
///
/// Shared by the daemon (authoritative check on add/update) and available to
/// shells for immediate inline feedback. Kept transport-agnostic in `core`.
pub fn validate_export(item: &ExportItem) -> Result<(), String> {
    let local = item.local_path.trim();
    if local.is_empty() {
        return Err("Windows 目录不能为空".into());
    }
    let export = item.export_path.trim();
    if export.is_empty() {
        return Err("导出节点不能为空（例如 /share）".into());
    }
    if !export.starts_with('/') {
        return Err("导出节点必须以 / 开头（例如 /share）".into());
    }
    if export.len() > 1 && export.ends_with('/') {
        return Err("导出节点结尾不能带 /".into());
    }
    if export.chars().any(char::is_whitespace) {
        return Err("导出节点不能包含空格".into());
    }
    if export.len() > 255 {
        return Err("导出节点过长".into());
    }
    // Export paths are interpolated into the client mount command
    // (`ip:export`), so keep them to a safe character set as well.
    const SAFE_EXPORT_CHARS: &str =
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/_-.";
    if !export.chars().all(|c| SAFE_EXPORT_CHARS.contains(c)) || export.contains("..") {
        return Err("导出节点包含非法字符（仅允许字母、数字与 / _ . -）".into());
    }
    for cidr in &item.allow_cidrs {
        if !valid_cidr(cidr.trim()) {
            return Err(format!(
                "白名单格式无效：{}（示例 192.168.1.0/24 或 10.0.0.5）",
                cidr.trim()
            ));
        }
    }
    Ok(())
}

/// IPv4 address or IPv4/prefix (0–32). Good enough for NFS client allowlists.
pub fn valid_cidr(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    match s.split_once('/') {
        None => s.parse::<Ipv4Addr>().is_ok(),
        Some((ip, prefix)) => {
            if prefix.is_empty() || !prefix.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            ip.parse::<Ipv4Addr>().is_ok() && prefix.parse::<u8>().map(|n| n <= 32).unwrap_or(false)
        }
    }
}

/// Trim fields and drop empty allowlist entries before persistence.
pub fn normalize_export(item: &mut ExportItem) {
    item.local_path = item.local_path.trim().to_string();
    item.export_path = item.export_path.trim().to_string();
    item.allow_cidrs = item
        .allow_cidrs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
}

#[derive(Default)]
pub struct ExportTable {
    items: Mutex<Vec<ExportItem>>,
}

impl ExportTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn replace(&self, items: Vec<ExportItem>) {
        *self.items.lock().unwrap() = items;
    }

    pub fn list(&self) -> Vec<ExportItem> {
        self.items.lock().unwrap().clone()
    }

    /// Returns false if an export with the same `export_path` already exists.
    pub fn add(&self, item: ExportItem) -> bool {
        let mut g = self.items.lock().unwrap();
        if g.iter().any(|i| i.export_path == item.export_path) {
            return false;
        }
        g.push(item);
        true
    }

    /// Replace the entry whose current `export_path` equals `old_export_path`.
    /// Fails when the old entry is missing or the new export path collides with
    /// a *different* entry. Keeps the table position stable.
    pub fn update(&self, old_export_path: &str, item: ExportItem) -> bool {
        let mut g = self.items.lock().unwrap();
        let Some(idx) = g.iter().position(|i| i.export_path == old_export_path) else {
            return false;
        };
        if g.iter()
            .enumerate()
            .any(|(i, x)| i != idx && x.export_path == item.export_path)
        {
            return false;
        }
        g[idx] = item;
        true
    }

    pub fn remove(&self, export_path: &str) -> bool {
        let mut g = self.items.lock().unwrap();
        let before = g.len();
        g.retain(|i| i.export_path != export_path);
        g.len() != before
    }

    pub fn len(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_accepts_normal_export() {
        let mut e = ExportItem::new("D:////share", "/share");
        e.allow_cidrs = vec!["192.168.1.0/24".into(), "10.0.0.5".into()];
        assert!(validate_export(&e).is_ok());
    }

    #[test]
    fn validate_rejects_bad_paths_and_cidrs() {
        assert!(validate_export(&ExportItem::new("", "/share")).is_err());
        assert!(validate_export(&ExportItem::new("D:////share", "share")).is_err());
        assert!(validate_export(&ExportItem::new("D:////share", "/share/")).is_err());
        let mut e = ExportItem::new("D:////share", "/share");
        e.allow_cidrs = vec!["999.1.1.1/24".into()];
        assert!(validate_export(&e).is_err());
        assert!(validate_export(&ExportItem::new("D:////share", "/share;id")).is_err());
        assert!(validate_export(&ExportItem::new("D:////share", "/../etc")).is_err());
    }

    #[test]
    fn cidr_parser() {
        assert!(valid_cidr("10.0.0.1"));
        assert!(valid_cidr("192.168.1.0/24"));
        assert!(valid_cidr("0.0.0.0/0"));
        assert!(!valid_cidr("192.168.1.0/33"));
        assert!(!valid_cidr("192.168.1.0/"));
        assert!(!valid_cidr("host.local"));
    }

    #[test]
    fn update_is_atomic_and_rejects_collision() {
        let t = ExportTable::new();
        assert!(t.add(ExportItem::new("D:////a", "/a")));
        assert!(t.add(ExportItem::new("D:////b", "/b")));
        // Renaming /a -> /b collides with the other row: fails, /a remains.
        assert!(!t.update("/a", ExportItem::new("D:////x", "/b")));
        assert_eq!(t.list()[0].export_path, "/a");
        // Valid rename keeps position.
        assert!(t.update("/a", ExportItem::new("D:////x", "/x")));
        let l = t.list();
        assert_eq!(l[0].export_path, "/x");
        assert_eq!(l[0].local_path, "D:////x");
        assert_eq!(l[1].export_path, "/b");
        assert!(!t.update("/missing", ExportItem::new("D:////m", "/m")));
    }
}
