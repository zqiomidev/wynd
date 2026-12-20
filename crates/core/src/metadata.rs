//! chmod metadata persistence.
//!
//! Two backends behind one uniform API:
//! * `sled` — embedded KV (default, recommended): WAL + batched writes, no per-chmod fsync storm.
//! * `DebouncedJson` — in-memory map flushed atomically every 1.5s (the v0.1 fast path).
//!
//! Both dedupe: setting the same mode on the same file twice is a no-op write.

use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaRecord {
    pub export_id: String,
    pub file_index: u64,
    pub nfs_mode: u32,
    pub last_modify_ts: i64,
    pub client_ip: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetaStats {
    pub count: usize,
    pub db_size_bytes: u64,
}

/// Uniform backend contract.
pub trait MetaBackend: Send + Sync {
    /// Returns true if a write actually happened (false when deduped).
    fn put(&self, rec: MetaRecord) -> Result<bool>;
    fn get(&self, export_id: &str, file_index: u64) -> Result<Option<MetaRecord>>;
    fn list(&self) -> Result<Vec<MetaRecord>>;
    fn clear(&self) -> Result<()>;
    fn invalidate(&self, export_id: &str, file_index: u64) -> Result<()>;
    fn stats(&self) -> Result<MetaStats>;
    fn flush(&self) -> Result<()>;
}

/// Public handle: hides which backend is in use.
pub struct MetaStore {
    inner: Box<dyn MetaBackend>,
}

impl MetaStore {
    pub fn open_sled(path: &Path) -> Result<Self> {
        #[cfg(feature = "sled")]
        {
            Ok(Self {
                inner: Box::new(SledStore::open(path)?),
            })
        }
        #[cfg(not(feature = "sled"))]
        {
            let _ = path;
            Err(crate::error::ServiceError::Other(
                "sled backend disabled at compile time; use MetaStore::open_json".into(),
            ))
        }
    }

    pub fn open_json(path: &Path) -> Result<Self> {
        Ok(Self {
            inner: Box::new(JsonStore::open(path)?),
        })
    }

    pub fn put(&self, rec: MetaRecord) -> Result<bool> {
        self.inner.put(rec)
    }
    pub fn get(&self, export_id: &str, file_index: u64) -> Result<Option<MetaRecord>> {
        self.inner.get(export_id, file_index)
    }
    pub fn list(&self) -> Result<Vec<MetaRecord>> {
        self.inner.list()
    }
    pub fn clear(&self) -> Result<()> {
        self.inner.clear()
    }
    pub fn invalidate(&self, export_id: &str, file_index: u64) -> Result<()> {
        self.inner.invalidate(export_id, file_index)
    }
    pub fn stats(&self) -> Result<MetaStats> {
        self.inner.stats()
    }
    pub fn flush(&self) -> Result<()> {
        self.inner.flush()
    }
}

// ---------------------------------------------------------------------------
// sled backend
// ---------------------------------------------------------------------------
#[cfg(feature = "sled")]
pub struct SledStore {
    db: sled::Db,
}

#[cfg(feature = "sled")]
impl SledStore {
    pub fn open(path: &Path) -> Result<Self> {
        std::fs::create_dir_all(path)?;
        let db = sled::open(path)?;
        Ok(Self { db })
    }

    fn key(export_id: &str, file_index: u64) -> Vec<u8> {
        format!("{}:{}", export_id, file_index).into_bytes()
    }
}

#[cfg(feature = "sled")]
impl MetaBackend for SledStore {
    fn put(&self, rec: MetaRecord) -> Result<bool> {
        let k = Self::key(&rec.export_id, rec.file_index);
        if let Some(old) = self.db.get(&k)? {
            let old_rec: MetaRecord = serde_json::from_slice(&old)?;
            if old_rec.nfs_mode == rec.nfs_mode {
                return Ok(false); // 相同 mode 跳过，减少无效 IO
            }
        }
        let v = serde_json::to_vec(&rec)?;
        self.db.insert(k, v)?;
        self.db.flush()?;
        Ok(true)
    }

    fn get(&self, export_id: &str, file_index: u64) -> Result<Option<MetaRecord>> {
        Ok(match self.db.get(Self::key(export_id, file_index))? {
            Some(v) => Some(serde_json::from_slice(&v)?),
            None => None,
        })
    }

    fn list(&self) -> Result<Vec<MetaRecord>> {
        let mut out = Vec::new();
        for item in self.db.iter() {
            let (_, v) = item?;
            out.push(serde_json::from_slice(&v)?);
        }
        Ok(out)
    }

    fn clear(&self) -> Result<()> {
        self.db.clear()?;
        self.db.flush()?;
        Ok(())
    }

    fn invalidate(&self, export_id: &str, file_index: u64) -> Result<()> {
        self.db.remove(Self::key(export_id, file_index))?;
        // Flush so a crash right after invalidation cannot resurrect the
        // stale chmod record from the WAL.
        self.db.flush()?;
        Ok(())
    }

    fn stats(&self) -> Result<MetaStats> {
        Ok(MetaStats {
            count: self.db.len(),
            db_size_bytes: self.db.size_on_disk().unwrap_or(0),
        })
    }

    fn flush(&self) -> Result<()> {
        self.db.flush()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// debounced JSON backend (v0.1 path) — atomic temp-file + rename
// ---------------------------------------------------------------------------
struct JsonInner {
    map: HashMap<(String, u64), MetaRecord>,
    dirty: bool,
}

pub struct JsonStore {
    inner: Arc<Mutex<JsonInner>>,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl JsonStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let map = Self::load_map(path)?;
        let inner = Arc::new(Mutex::new(JsonInner { map, dirty: false }));
        let stop = Arc::new(AtomicBool::new(false));
        let inner_c = Arc::clone(&inner);
        let stop_c = Arc::clone(&stop);
        let path_c = path.to_path_buf();
        let worker = std::thread::Builder::new()
            .name("meta-json-flush".into())
            .spawn(move || {
                while !stop_c.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let _ = Self::flush_locked(&inner_c, &path_c);
                }
                let _ = Self::flush_locked(&inner_c, &path_c);
            })?;
        Ok(Self {
            inner,
            path: path.to_path_buf(),
            stop,
            worker: Some(worker),
        })
    }

    fn load_map(path: &Path) -> Result<HashMap<(String, u64), MetaRecord>> {
        let mut m = HashMap::new();
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() {
                let recs: Vec<MetaRecord> = serde_json::from_slice(&bytes).unwrap_or_default();
                for r in recs {
                    m.insert((r.export_id.clone(), r.file_index), r);
                }
            }
        }
        Ok(m)
    }

    fn flush_locked(inner: &Arc<Mutex<JsonInner>>, path: &Path) -> Result<()> {
        let recs: Vec<MetaRecord> = {
            let mut g = inner.lock().unwrap();
            if !g.dirty {
                return Ok(());
            }
            g.dirty = false;
            g.map.values().cloned().collect()
        };
        let tmp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec(&recs)?;
        let res = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
        if let Err(e) = res {
            // Clearing `dirty` before the write avoids holding the mutex
            // across I/O, so restore it on failure: otherwise a transient
            // write error (disk full, file lock) silently drops these records
            // and no later flush would ever retry them.
            inner.lock().unwrap().dirty = true;
            return Err(e.into());
        }
        Ok(())
    }
}

impl Drop for JsonStore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        let _ = Self::flush_locked(&self.inner, &self.path);
    }
}

impl MetaBackend for JsonStore {
    fn put(&self, rec: MetaRecord) -> Result<bool> {
        let mut g = self.inner.lock().unwrap();
        if let Some(old) = g.map.get(&(rec.export_id.clone(), rec.file_index)) {
            if old.nfs_mode == rec.nfs_mode {
                return Ok(false);
            }
        }
        g.map.insert((rec.export_id.clone(), rec.file_index), rec);
        g.dirty = true;
        Ok(true)
    }

    fn get(&self, export_id: &str, file_index: u64) -> Result<Option<MetaRecord>> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .map
            .get(&(export_id.to_string(), file_index))
            .cloned())
    }

    fn list(&self) -> Result<Vec<MetaRecord>> {
        Ok(self.inner.lock().unwrap().map.values().cloned().collect())
    }

    fn clear(&self) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        g.map.clear();
        g.dirty = true;
        Ok(())
    }

    fn invalidate(&self, export_id: &str, file_index: u64) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        g.map.remove(&(export_id.to_string(), file_index));
        g.dirty = true;
        Ok(())
    }

    fn stats(&self) -> Result<MetaStats> {
        let count = self.inner.lock().unwrap().map.len();
        let size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        Ok(MetaStats {
            count,
            db_size_bytes: size,
        })
    }

    fn flush(&self) -> Result<()> {
        Self::flush_locked(&self.inner, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str, idx: u64, mode: u32) -> MetaRecord {
        MetaRecord {
            export_id: id.into(),
            file_index: idx,
            nfs_mode: mode,
            last_modify_ts: 1,
            client_ip: "127.0.0.1".into(),
        }
    }

    #[test]
    fn json_dedup_same_mode() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("meta.json");
        let s = MetaStore::open_json(&p).unwrap();
        assert!(s.put(rec("a", 1, 0o644)).unwrap());
        assert!(!s.put(rec("a", 1, 0o644)).unwrap()); // deduped
        assert!(s.put(rec("a", 1, 0o755)).unwrap()); // changed
        assert_eq!(s.list().unwrap().len(), 1);
        assert_eq!(s.get("a", 1).unwrap().unwrap().nfs_mode, 0o755);
        s.flush().unwrap();
    }

    #[test]
    fn json_reload_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("meta.json");
        {
            let s = MetaStore::open_json(&p).unwrap();
            s.put(rec("a", 1, 0o755)).unwrap();
            s.flush().unwrap();
        }
        let s2 = MetaStore::open_json(&p).unwrap();
        assert_eq!(s2.list().unwrap().len(), 1);
    }

    #[test]
    fn sled_roundtrip_and_invalidate() {
        let dir = tempfile::tempdir().unwrap();
        let s = MetaStore::open_sled(dir.path()).unwrap();
        assert!(s.put(rec("a", 1, 0o644)).unwrap());
        assert!(!s.put(rec("a", 1, 0o644)).unwrap());
        s.invalidate("a", 1).unwrap();
        assert!(s.get("a", 1).unwrap().is_none());
        let st = s.stats().unwrap();
        assert_eq!(st.count, 0);
    }
}
