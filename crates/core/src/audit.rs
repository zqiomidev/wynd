//! Audit log: bounded in-memory ring buffer + best-effort rotated file output.

use crate::error::Result;
use crate::types::NfsEvent;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub struct AuditLog {
    buf: Mutex<VecDeque<NfsEvent>>,
    cap: AtomicUsize,
    file: Mutex<Option<File>>,
    path: Option<PathBuf>,
    max_bytes: AtomicU64,
    /// Rotate once per calendar day (in addition to the size limit).
    daily: AtomicBool,
    /// Number of rotated files (`audit.log.1` ... `.N`) to keep.
    keep: AtomicUsize,
}

impl AuditLog {
    /// In-memory only (useful for tests).
    pub fn new(cap: usize) -> Self {
        Self {
            buf: Mutex::new(VecDeque::with_capacity(cap.min(4096))),
            cap: AtomicUsize::new(cap),
            file: Mutex::new(None),
            path: None,
            max_bytes: AtomicU64::new(0),
            daily: AtomicBool::new(false),
            keep: AtomicUsize::new(1),
        }
    }

    /// With rotated file persistence at `path/audit.log`.
    ///
    /// `max_bytes == 0` disables size rotation; `daily` additionally rotates
    /// when the file was last written on an earlier calendar day. Rotated files
    /// are numbered `audit.log.1` ... `audit.log.<keep>`; older slots are
    /// removed automatically.
    pub fn with_file(
        cap: usize,
        dir: &Path,
        max_bytes: u64,
        daily: bool,
        keep: usize,
    ) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("audit.log");
        let keep = keep.max(1);
        crate::logrotate::prune_rotated(&path, keep);
        let f = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            buf: Mutex::new(VecDeque::with_capacity(cap.min(4096))),
            cap: AtomicUsize::new(cap),
            file: Mutex::new(Some(f)),
            path: Some(path),
            max_bytes: AtomicU64::new(max_bytes),
            daily: AtomicBool::new(daily),
            keep: AtomicUsize::new(keep),
        })
    }

    /// Update retention/rotation policy at runtime (settings are applied
    /// immediately, without restarting the daemon).
    pub fn reconfigure(&self, cap: usize, max_bytes: u64, daily: bool, keep: usize) {
        self.cap.store(cap.max(1), Ordering::Relaxed);
        self.max_bytes.store(max_bytes, Ordering::Relaxed);
        self.daily.store(daily, Ordering::Relaxed);
        let keep = keep.max(1);
        self.keep.store(keep, Ordering::Relaxed);
        {
            let cap = self.cap.load(Ordering::Relaxed);
            let mut g = self.buf.lock().unwrap();
            while g.len() > cap {
                g.pop_front();
            }
        }
        if let Some(path) = &self.path {
            let _g = self.file.lock().unwrap();
            crate::logrotate::prune_rotated(path, keep);
        }
    }

    /// True when `audit.log` should be rolled over to `audit.log.1` first.
    fn should_rotate(&self, path: &Path) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        let max_bytes = self.max_bytes.load(Ordering::Relaxed);
        if max_bytes > 0 && meta.len() > max_bytes {
            return true;
        }
        if self.daily.load(Ordering::Relaxed) {
            if let Ok(modified) = meta.modified() {
                let stamp: chrono::DateTime<chrono::Local> = modified.into();
                return stamp.date_naive() != chrono::Local::now().date_naive();
            }
        }
        false
    }

    pub fn append(&self, ev: NfsEvent) {
        {
            let cap = self.cap.load(Ordering::Relaxed).max(1);
            let mut g = self.buf.lock().unwrap();
            g.push_back(ev.clone());
            while g.len() > cap {
                g.pop_front();
            }
        }
        if let Some(path) = &self.path {
            // Hold the file lock across rotation *and* the write: checking
            // `should_rotate` outside the lock lets two concurrent appenders
            // both rotate, clobbering each other's freshly opened handle.
            let mut g = self.file.lock().unwrap();
            if self.should_rotate(path) {
                let keep = self.keep.load(Ordering::Relaxed);
                let _ = crate::logrotate::rotate(path, keep);
                if let Ok(f) = OpenOptions::new().create(true).append(true).open(path) {
                    *g = Some(f);
                }
            }
            if let Some(f) = g.as_mut() {
                if let Ok(line) = serde_json::to_string(&ev) {
                    let _ = writeln!(f, "{}", line);
                    let _ = f.flush();
                }
            }
        }
    }

    /// Return up to `limit` most-recent events (newest last).
    pub fn list(&self, limit: usize) -> Vec<NfsEvent> {
        let g = self.buf.lock().unwrap();
        let n = g.len().min(limit);
        g.iter().rev().take(n).rev().cloned().collect()
    }

    pub fn clear(&self) {
        self.buf.lock().unwrap().clear();
    }

    pub fn len(&self) -> usize {
        self.buf.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev() -> NfsEvent {
        NfsEvent {
            ts: 0,
            client_ip: "10.0.0.2".into(),
            export_path: "/share".into(),
            op: "read".into(),
            result: "ok".into(),
            chmod: None,
        }
    }

    #[test]
    fn size_rotation_rolls_over_once_over_limit() {
        let dir = tempfile::tempdir().unwrap();
        let log = AuditLog::with_file(10, dir.path(), 120, false, 2).unwrap();
        for _ in 0..40 {
            log.append(ev());
        }
        assert!(dir.path().join("audit.log").exists());
        assert!(dir.path().join("audit.log.1").exists());
    }

    #[test]
    fn never_rotation_keeps_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let log = AuditLog::with_file(10, dir.path(), 0, false, 2).unwrap();
        for _ in 0..40 {
            log.append(ev());
        }
        assert!(dir.path().join("audit.log").exists());
        assert!(!dir.path().join("audit.log.1").exists());
    }

    #[test]
    fn rotation_keeps_configured_slots_and_cleans_extra_on_reconfigure() {
        let dir = tempfile::tempdir().unwrap();
        // Tiny max_bytes forces a rotation on almost every append.
        let log = AuditLog::with_file(10, dir.path(), 30, false, 4).unwrap();
        for _ in 0..80 {
            log.append(ev());
        }
        for i in 1..=4 {
            assert!(
                dir.path().join(format!("audit.log.{i}")).exists(),
                "missing slot {i}"
            );
        }
        assert!(!dir.path().join("audit.log.5").exists());

        log.reconfigure(10, 30, false, 1);
        assert!(dir.path().join("audit.log.1").exists());
        assert!(!dir.path().join("audit.log.2").exists());
        assert!(!dir.path().join("audit.log.4").exists());
    }
}
