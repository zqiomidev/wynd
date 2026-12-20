//! Windows filesystem adapter implementing the vendored NFS VFS trait.
//!
//! File handles are synthetic ids mapped to `(export_path, relative path)`, so
//! they survive export reloads as long as the export itself still exists and
//! never expose local Windows paths to clients. All blocking filesystem work
//! runs on `spawn_blocking`; the async trait methods only shuttle arguments.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use wynd_nfs::context::current_client_addr;
use wynd_nfs::nfs::*;
use wynd_nfs::vfs::{DirEntry, NFSFileSystem, ReadDirResult, VFSCapabilities};

use crate::protocol::{now_ms, EventCallback, ModeStore};
use crate::types::{ChmodDetail, ExportItem, NfsEvent, NfsVersion};

const ROOT_ID: fileid3 = 1;

#[derive(Clone)]
struct HandleEntry {
    export_path: String,
    rel: PathBuf,
}

struct HandleTable {
    entries: HashMap<fileid3, HandleEntry>,
    by_key: HashMap<String, fileid3>,
    next_id: fileid3,
}

impl HandleTable {
    fn new() -> Self {
        let mut entries = HashMap::new();
        entries.insert(
            ROOT_ID,
            HandleEntry {
                export_path: String::new(),
                rel: PathBuf::new(),
            },
        );
        Self {
            entries,
            by_key: HashMap::new(),
            next_id: ROOT_ID + 1,
        }
    }

    fn intern(&mut self, export_path: &str, rel: &Path) -> fileid3 {
        let key = handle_key(export_path, rel);
        if let Some(id) = self.by_key.get(&key) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(
            id,
            HandleEntry {
                export_path: export_path.to_string(),
                rel: rel.to_path_buf(),
            },
        );
        self.by_key.insert(key, id);
        id
    }

    fn rekey(&mut self, export_path: &str, old_rel: &Path, new_rel: &Path) {
        for e in self.entries.values_mut() {
            if e.export_path != export_path {
                continue;
            }
            if let Ok(suffix) = e.rel.strip_prefix(old_rel) {
                e.rel = if suffix.as_os_str().is_empty() {
                    new_rel.to_path_buf()
                } else {
                    new_rel.join(suffix)
                };
            }
        }
        self.rebuild_keys();
    }

    fn retain_exports(&mut self, export_paths: &HashSet<String>) {
        self.entries
            .retain(|_, e| e.export_path.is_empty() || export_paths.contains(&e.export_path));
        self.rebuild_keys();
    }

    fn rebuild_keys(&mut self) {
        self.by_key.clear();
        for (id, e) in &self.entries {
            if e.export_path.is_empty() {
                continue;
            }
            self.by_key.insert(handle_key(&e.export_path, &e.rel), *id);
        }
    }
}

fn handle_key(export_path: &str, rel: &Path) -> String {
    format!(
        "{}\u{1f}{}",
        export_path.to_lowercase(),
        rel.to_string_lossy().to_lowercase()
    )
}

/// Shared state between the running NFS listener and the backend handle.
pub struct VfsInner {
    exports: RwLock<Vec<ExportItem>>,
    default_allow_all: AtomicBool,
    callbacks: Mutex<Vec<EventCallback>>,
    mode_store: RwLock<Option<Arc<dyn ModeStore>>>,
    mode_cache: Mutex<HashMap<(String, u64), u32>>,
    handles: Mutex<HandleTable>,
}

struct Resolved {
    export: ExportItem,
    rel: PathBuf,
    local: PathBuf,
}

impl VfsInner {
    pub(crate) fn new() -> Self {
        Self {
            exports: RwLock::new(Vec::new()),
            default_allow_all: AtomicBool::new(true),
            callbacks: Mutex::new(Vec::new()),
            mode_store: RwLock::new(None),
            mode_cache: Mutex::new(HashMap::new()),
            handles: Mutex::new(HandleTable::new()),
        }
    }

    pub(crate) fn set_exports(&self, exports: &[ExportItem]) {
        let v3: Vec<ExportItem> = exports
            .iter()
            .filter(|e| e.version == NfsVersion::V3)
            .cloned()
            .collect();
        let paths: HashSet<String> = v3.iter().map(|e| e.export_path.clone()).collect();
        *self.exports.write().unwrap() = v3;
        self.handles.lock().unwrap().retain_exports(&paths);
        self.mode_cache
            .lock()
            .unwrap()
            .retain(|(p, _), _| paths.contains(p));
    }

    pub(crate) fn set_default_allow_all(&self, v: bool) {
        self.default_allow_all.store(v, Ordering::Relaxed);
    }

    pub(crate) fn subscribe_events(&self, cb: EventCallback) {
        self.callbacks.lock().unwrap().push(cb);
    }

    pub(crate) fn set_mode_store(&self, store: Arc<dyn ModeStore>) {
        *self.mode_store.write().unwrap() = Some(store);
    }

    fn find_export(&self, export_path: &str) -> Option<ExportItem> {
        self.exports
            .read()
            .unwrap()
            .iter()
            .find(|e| e.export_path == export_path)
            .cloned()
    }

    fn intern(&self, export_path: &str, rel: &Path) -> fileid3 {
        self.handles.lock().unwrap().intern(export_path, rel)
    }

    fn resolve(&self, id: fileid3, client: &str, op: &str) -> Result<Resolved, nfsstat3> {
        if id == ROOT_ID {
            return Err(nfsstat3::NFS3ERR_STALE);
        }
        let entry = {
            let h = self.handles.lock().unwrap();
            h.entries
                .get(&id)
                .map(|e| (e.export_path.clone(), e.rel.clone()))
        };
        let Some((export_path, rel)) = entry else {
            return Err(nfsstat3::NFS3ERR_STALE);
        };
        let Some(export) = self.find_export(&export_path) else {
            return Err(nfsstat3::NFS3ERR_STALE);
        };
        if !self.client_allowed(&export, client) {
            self.emit_event(client, &export.export_path, op, "denied", None);
            return Err(nfsstat3::NFS3ERR_ACCES);
        }
        let local = PathBuf::from(&export.local_path).join(&rel);
        Ok(Resolved { export, rel, local })
    }

    fn client_allowed(&self, export: &ExportItem, client: &str) -> bool {
        if export.allow_cidrs.is_empty() {
            return self.default_allow_all.load(Ordering::Relaxed);
        }
        let Some(ip) = parse_client_ipv4(client) else {
            return false;
        };
        export
            .allow_cidrs
            .iter()
            .any(|c| cidr_matches(c.trim(), ip))
    }

    fn cache_mode(&self, export_path: &str, file_index: u64, mode: u32) {
        self.mode_cache
            .lock()
            .unwrap()
            .insert((export_path.to_string(), file_index), mode & 0o7777);
    }

    fn evict_mode(&self, export_path: &str, file_index: u64) {
        self.mode_cache
            .lock()
            .unwrap()
            .remove(&(export_path.to_string(), file_index));
        let store = self.mode_store.read().unwrap().clone();
        if let Some(store) = store {
            store.invalidate(export_path, file_index);
        }
    }

    fn cached_mode(&self, export_path: &str, file_index: u64) -> Option<u32> {
        let key = (export_path.to_string(), file_index);
        if let Some(m) = self.mode_cache.lock().unwrap().get(&key) {
            return Some(*m);
        }
        let store = self.mode_store.read().unwrap().clone()?;
        let m = store.get_mode(export_path, file_index)?;
        self.mode_cache.lock().unwrap().insert(key, m & 0o7777);
        Some(m & 0o7777)
    }

    fn emit_event(
        &self,
        client: &str,
        export_path: &str,
        op: &str,
        result: &str,
        chmod: Option<ChmodDetail>,
    ) {
        let cbs = match self.callbacks.lock() {
            Ok(g) => g.clone(),
            Err(_) => return,
        };
        if cbs.is_empty() {
            return;
        }
        let ev = NfsEvent {
            ts: now_ms(),
            client_ip: client_ip_text(client),
            export_path: export_path.to_string(),
            op: op.to_string(),
            result: result.to_string(),
            chmod,
        };
        for cb in cbs {
            cb(ev.clone());
        }
    }

    fn attr_for(
        &self,
        export: &ExportItem,
        fileid: fileid3,
        local: &Path,
        meta: &fs::Metadata,
    ) -> fattr3 {
        let (ftype, base_mode, nlink) = if meta.is_dir() {
            (ftype3::NF3DIR, 0o755u32, 2)
        } else if meta.file_type().is_symlink() {
            (ftype3::NF3LNK, 0o777u32, 1)
        } else {
            (ftype3::NF3REG, 0o644u32, 1)
        };
        let mode = self
            .cached_mode(&export.export_path, win_file_index(local))
            .unwrap_or(base_mode);
        let size = meta.len();
        fattr3 {
            ftype,
            mode: mode & 0o7777,
            nlink,
            uid: 0,
            gid: 0,
            size,
            used: size,
            rdev: specdata3::default(),
            fsid: fnv1a(export.export_path.as_bytes()),
            fileid,
            atime: nfstime_system(meta.accessed().unwrap_or(UNIX_EPOCH)),
            mtime: nfstime_system(meta.modified().unwrap_or(UNIX_EPOCH)),
            ctime: nfstime_system(meta.created().unwrap_or(UNIX_EPOCH)),
        }
    }

    fn parent_id(&self, r: &Resolved) -> fileid3 {
        match r.rel.parent() {
            Some(p) if !p.as_os_str().is_empty() => self.intern(&r.export.export_path, p),
            _ => self.intern(&r.export.export_path, Path::new("")),
        }
    }

    fn ensure_parent_dir(&self, local: &Path) -> Result<(), nfsstat3> {
        let meta = fs::metadata(local).map_err(io_err)?;
        if !meta.is_dir() {
            return Err(nfsstat3::NFS3ERR_NOTDIR);
        }
        Ok(())
    }

    fn apply_new_attr(
        &self,
        attr: &sattr3,
        export_path: &str,
        local: &Path,
        client: &str,
        allow_size: bool,
    ) -> Result<(), nfsstat3> {
        if allow_size {
            if let set_size3::size(sz) = attr.size {
                let f = OpenOptions::new().write(true).open(local).map_err(io_err)?;
                f.set_len(sz).map_err(io_err)?;
            }
        }
        if let set_mode3::mode(m) = attr.mode {
            let nfs_mode = m & 0o7777;
            let file_index = win_file_index(local);
            self.cache_mode(export_path, file_index, nfs_mode);
            self.emit_event(
                client,
                export_path,
                "chmod",
                "ok",
                Some(ChmodDetail {
                    win_file_index: file_index,
                    nfs_mode,
                }),
            );
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Synchronous operations (always invoked inside spawn_blocking)
    // -----------------------------------------------------------------------

    fn mount_export_sync(&self, path: &str, client: &str) -> Result<fileid3, nfsstat3> {
        let mut norm = path.trim().trim_end_matches('/').to_string();
        if !norm.starts_with('/') {
            norm.insert(0, '/');
        }
        if norm == "/" {
            return Ok(ROOT_ID);
        }
        let Some(export) = self.find_export(&norm) else {
            return Err(nfsstat3::NFS3ERR_NOENT);
        };
        if !self.client_allowed(&export, client) {
            self.emit_event(client, &export.export_path, "lookup", "denied", None);
            return Err(nfsstat3::NFS3ERR_ACCES);
        }
        match fs::metadata(&export.local_path) {
            Ok(m) if m.is_dir() => {}
            _ => return Err(nfsstat3::NFS3ERR_NOENT),
        }
        let id = self.intern(&export.export_path, Path::new(""));
        self.emit_event(client, &export.export_path, "lookup", "ok", None);
        Ok(id)
    }

    fn access_sync(&self, id: fileid3, access: u32, client: &str) -> Result<u32, nfsstat3> {
        if id == ROOT_ID {
            return Ok(access);
        }
        let r = self.resolve(id, client, "lookup")?;
        if !r.export.read_write {
            const WRITE_BITS: u32 = 0x04 | 0x08 | 0x10; // MODIFY | EXTEND | DELETE
            return Ok(access & !WRITE_BITS);
        }
        Ok(access)
    }

    fn lookup_sync(
        &self,
        dirid: fileid3,
        filename: &filename3,
        client: &str,
    ) -> Result<fileid3, nfsstat3> {
        let name = std::str::from_utf8(&filename.0).map_err(|_| nfsstat3::NFS3ERR_INVAL)?;
        if name == "." {
            return Ok(dirid);
        }
        if dirid == ROOT_ID {
            if name == ".." {
                return Ok(ROOT_ID);
            }
            check_name(name)?;
            let path = format!("/{}", name);
            let Some(export) = self.find_export(&path) else {
                return Err(nfsstat3::NFS3ERR_NOENT);
            };
            if !self.client_allowed(&export, client) {
                self.emit_event(client, &export.export_path, "lookup", "denied", None);
                return Err(nfsstat3::NFS3ERR_ACCES);
            }
            let id = self.intern(&export.export_path, Path::new(""));
            self.emit_event(client, &export.export_path, "lookup", "ok", None);
            return Ok(id);
        }
        let r = self.resolve(dirid, client, "lookup")?;
        if name == ".." {
            return Ok(self.parent_id(&r));
        }
        check_name(name)?;
        self.ensure_parent_dir(&r.local)?;
        let child_local = r.local.join(name);
        fs::symlink_metadata(&child_local).map_err(io_err)?;
        let id = self.intern(&r.export.export_path, &r.rel.join(name));
        self.emit_event(client, &r.export.export_path, "lookup", "ok", None);
        Ok(id)
    }

    fn getattr_sync(&self, id: fileid3, client: &str) -> Result<fattr3, nfsstat3> {
        if id == ROOT_ID {
            return Ok(root_attr());
        }
        let r = self.resolve(id, client, "lookup")?;
        let meta = fs::symlink_metadata(&r.local).map_err(io_err)?;
        Ok(self.attr_for(&r.export, id, &r.local, &meta))
    }

    fn setattr_sync(&self, id: fileid3, setattr: sattr3, client: &str) -> Result<fattr3, nfsstat3> {
        if id == ROOT_ID {
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        let mode_change = match setattr.mode {
            set_mode3::mode(m) => Some(m & 0o7777),
            _ => None,
        };
        let op = if mode_change.is_some() {
            "chmod"
        } else {
            "write"
        };
        let r = self.resolve(id, client, op)?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, op, "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        let meta = fs::symlink_metadata(&r.local).map_err(io_err)?;
        if let set_size3::size(sz) = setattr.size {
            if meta.is_dir() {
                return Err(nfsstat3::NFS3ERR_ISDIR);
            }
            let f = OpenOptions::new()
                .write(true)
                .open(&r.local)
                .map_err(io_err)?;
            f.set_len(sz).map_err(io_err)?;
        }
        if !matches!(setattr.atime, set_atime::DONT_CHANGE)
            || !matches!(setattr.mtime, set_mtime::DONT_CHANGE)
        {
            let atime = match setattr.atime {
                set_atime::SET_TO_SERVER_TIME => SystemTime::now(),
                set_atime::SET_TO_CLIENT_TIME(t) => nfstime_to_system(t),
                set_atime::DONT_CHANGE => meta.accessed().unwrap_or(UNIX_EPOCH),
            };
            let mtime = match setattr.mtime {
                set_mtime::SET_TO_SERVER_TIME => SystemTime::now(),
                set_mtime::SET_TO_CLIENT_TIME(t) => nfstime_to_system(t),
                set_mtime::DONT_CHANGE => meta.modified().unwrap_or(UNIX_EPOCH),
            };
            let times = fs::FileTimes::new().set_accessed(atime).set_modified(mtime);
            let file = open_for_times(&r.local).map_err(io_err)?;
            file.set_times(times).map_err(io_err)?;
        }
        if let Some(nfs_mode) = mode_change {
            let file_index = win_file_index(&r.local);
            self.cache_mode(&r.export.export_path, file_index, nfs_mode);
            self.emit_event(
                client,
                &r.export.export_path,
                "chmod",
                "ok",
                Some(ChmodDetail {
                    win_file_index: file_index,
                    nfs_mode,
                }),
            );
        } else {
            self.emit_event(client, &r.export.export_path, "write", "ok", None);
        }
        let fresh = fs::symlink_metadata(&r.local).map_err(io_err)?;
        Ok(self.attr_for(&r.export, id, &r.local, &fresh))
    }

    fn read_sync(
        &self,
        id: fileid3,
        offset: u64,
        count: u32,
        client: &str,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        let r = self.resolve(id, client, "read")?;
        let meta = fs::metadata(&r.local).map_err(io_err)?;
        if meta.is_dir() {
            return Err(nfsstat3::NFS3ERR_ISDIR);
        }
        let len = meta.len();
        let (buf, eof) = if offset >= len {
            (Vec::new(), true)
        } else {
            let mut f = File::open(&r.local).map_err(io_err)?;
            f.seek(SeekFrom::Start(offset)).map_err(io_err)?;
            let want = (count as u64).min(len - offset).min(16 * 1024 * 1024) as usize;
            let mut buf = vec![0u8; want];
            let mut filled = 0;
            while filled < want {
                match f.read(&mut buf[filled..]) {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(io_err(e)),
                }
            }
            buf.truncate(filled);
            let eof = offset + filled as u64 >= len;
            (buf, eof)
        };
        self.emit_event(client, &r.export.export_path, "read", "ok", None);
        Ok((buf, eof))
    }

    fn write_sync(
        &self,
        id: fileid3,
        offset: u64,
        data: &[u8],
        client: &str,
    ) -> Result<fattr3, nfsstat3> {
        let r = self.resolve(id, client, "write")?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        let meta = fs::metadata(&r.local).map_err(io_err)?;
        if meta.is_dir() {
            return Err(nfsstat3::NFS3ERR_ISDIR);
        }
        let mut f = OpenOptions::new()
            .write(true)
            .open(&r.local)
            .map_err(io_err)?;
        f.seek(SeekFrom::Start(offset)).map_err(io_err)?;
        f.write_all(data).map_err(io_err)?;
        let fresh = fs::symlink_metadata(&r.local).map_err(io_err)?;
        let attr = self.attr_for(&r.export, id, &r.local, &fresh);
        self.emit_event(client, &r.export.export_path, "write", "ok", None);
        Ok(attr)
    }

    fn create_sync(
        &self,
        dirid: fileid3,
        filename: &filename3,
        attr: Option<&sattr3>,
        exclusive: bool,
        client: &str,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = name_str(filename)?;
        let r = self.resolve(dirid, client, "write")?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        check_name(name)?;
        self.ensure_parent_dir(&r.local)?;
        let child_local = r.local.join(name);
        let mut opts = OpenOptions::new();
        opts.write(true).create(true);
        if exclusive {
            opts.create_new(true);
        }
        drop(opts.open(&child_local).map_err(io_err)?);
        let id = self.intern(&r.export.export_path, &r.rel.join(name));
        if let Some(a) = attr {
            self.apply_new_attr(a, &r.export.export_path, &child_local, client, true)?;
        }
        let meta = fs::symlink_metadata(&child_local).map_err(io_err)?;
        let out_attr = self.attr_for(&r.export, id, &child_local, &meta);
        self.emit_event(client, &r.export.export_path, "write", "ok", None);
        Ok((id, out_attr))
    }

    fn create_exclusive_sync(
        &self,
        dirid: fileid3,
        filename: &filename3,
        client: &str,
    ) -> Result<fileid3, nfsstat3> {
        Ok(self.create_sync(dirid, filename, None, true, client)?.0)
    }

    fn mkdir_sync(
        &self,
        dirid: fileid3,
        dirname: &filename3,
        client: &str,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = name_str(dirname)?;
        let r = self.resolve(dirid, client, "write")?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        check_name(name)?;
        self.ensure_parent_dir(&r.local)?;
        let child_local = r.local.join(name);
        fs::create_dir(&child_local).map_err(io_err)?;
        let id = self.intern(&r.export.export_path, &r.rel.join(name));
        let meta = fs::symlink_metadata(&child_local).map_err(io_err)?;
        let attr = self.attr_for(&r.export, id, &child_local, &meta);
        self.emit_event(client, &r.export.export_path, "write", "ok", None);
        Ok((id, attr))
    }

    fn remove_sync(
        &self,
        dirid: fileid3,
        filename: &filename3,
        client: &str,
    ) -> Result<(), nfsstat3> {
        let name = name_str(filename)?;
        let r = self.resolve(dirid, client, "write")?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        check_name(name)?;
        self.ensure_parent_dir(&r.local)?;
        let child_local = r.local.join(name);
        let meta = fs::symlink_metadata(&child_local).map_err(io_err)?;
        let file_index = win_file_index(&child_local);
        if meta.is_dir() {
            fs::remove_dir(&child_local).map_err(io_err)?;
        } else {
            fs::remove_file(&child_local).map_err(io_err)?;
        }
        self.evict_mode(&r.export.export_path, file_index);
        self.emit_event(client, &r.export.export_path, "write", "ok", None);
        Ok(())
    }

    fn rename_sync(
        &self,
        from_dirid: fileid3,
        from_filename: &filename3,
        to_dirid: fileid3,
        to_filename: &filename3,
        client: &str,
    ) -> Result<(), nfsstat3> {
        let from_name = name_str(from_filename)?;
        let to_name = name_str(to_filename)?;
        let from = self.resolve(from_dirid, client, "write")?;
        let to = self.resolve(to_dirid, client, "write")?;
        if from.export.export_path != to.export.export_path {
            return Err(nfsstat3::NFS3ERR_XDEV);
        }
        if !from.export.read_write {
            self.emit_event(client, &from.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        check_name(from_name)?;
        check_name(to_name)?;
        self.ensure_parent_dir(&from.local)?;
        self.ensure_parent_dir(&to.local)?;
        let src = from.local.join(from_name);
        let dst = to.local.join(to_name);
        let src_meta = fs::symlink_metadata(&src).map_err(io_err)?;
        if let Ok(dst_meta) = fs::symlink_metadata(&dst) {
            if dst_meta.is_dir() && !src_meta.is_dir() {
                return Err(nfsstat3::NFS3ERR_ISDIR);
            }
            if !dst_meta.is_dir() && src_meta.is_dir() {
                return Err(nfsstat3::NFS3ERR_NOTDIR);
            }
            let dst_index = win_file_index(&dst);
            if dst_meta.is_dir() {
                fs::remove_dir(&dst).map_err(io_err)?;
            } else {
                fs::remove_file(&dst).map_err(io_err)?;
            }
            self.evict_mode(&from.export.export_path, dst_index);
        }
        fs::rename(&src, &dst).map_err(io_err)?;
        let old_rel = from.rel.join(from_name);
        let new_rel = to.rel.join(to_name);
        self.handles
            .lock()
            .unwrap()
            .rekey(&from.export.export_path, &old_rel, &new_rel);
        self.emit_event(client, &from.export.export_path, "write", "ok", None);
        Ok(())
    }

    fn readdir_sync(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
        client: &str,
    ) -> Result<ReadDirResult, nfsstat3> {
        if dirid == ROOT_ID {
            let mut entries = Vec::new();
            for ex in self
                .exports
                .read()
                .unwrap()
                .iter()
                .cloned()
                .collect::<Vec<_>>()
            {
                if !self.client_allowed(&ex, client) {
                    continue;
                }
                let trimmed = ex.export_path.trim_start_matches('/');
                if trimmed.is_empty() || trimmed.contains('/') {
                    continue;
                }
                let Ok(meta) = fs::metadata(&ex.local_path) else {
                    continue;
                };
                let id = self.intern(&ex.export_path, Path::new(""));
                entries.push(DirEntry {
                    fileid: id,
                    name: filename3::from(trimmed.as_bytes().to_vec()),
                    attr: self.attr_for(&ex, id, Path::new(&ex.local_path), &meta),
                });
            }
            entries.sort_by_key(|e| e.fileid);
            return Ok(page_entries(entries, start_after, max_entries));
        }
        let r = self.resolve(dirid, client, "lookup")?;
        let dir_meta = fs::symlink_metadata(&r.local).map_err(io_err)?;
        if !dir_meta.is_dir() {
            // A symlink to a directory is valid; only reject plain non-dirs.
            if !fs::metadata(&r.local).map(|m| m.is_dir()).unwrap_or(false) {
                return Err(nfsstat3::NFS3ERR_NOTDIR);
            }
        }
        let dir_attr = self.attr_for(&r.export, dirid, &r.local, &dir_meta);
        let mut entries = Vec::new();
        entries.push(DirEntry {
            fileid: dirid,
            name: filename3::from(b".".to_vec()),
            attr: dir_attr,
        });
        let root_local = PathBuf::from(&r.export.local_path);
        let (parent_rel, parent_id) = match r.rel.parent() {
            Some(p) if !p.as_os_str().is_empty() => {
                (p.to_path_buf(), self.intern(&r.export.export_path, p))
            }
            _ => (
                PathBuf::new(),
                self.intern(&r.export.export_path, Path::new("")),
            ),
        };
        let parent_local = if parent_rel.as_os_str().is_empty() {
            root_local
        } else {
            r.local
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(root_local)
        };
        let parent_attr = fs::symlink_metadata(&parent_local)
            .map(|m| self.attr_for(&r.export, parent_id, &parent_local, &m))
            .unwrap_or(dir_attr);
        entries.push(DirEntry {
            fileid: parent_id,
            name: filename3::from(b"..".to_vec()),
            attr: parent_attr,
        });
        let rd = fs::read_dir(&r.local).map_err(io_err)?;
        for ent in rd.flatten() {
            let file_name = ent.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            let child_local = r.local.join(name);
            let Ok(meta) = fs::symlink_metadata(&child_local) else {
                continue;
            };
            let id = self.intern(&r.export.export_path, &r.rel.join(name));
            entries.push(DirEntry {
                fileid: id,
                name: filename3::from(name.as_bytes().to_vec()),
                attr: self.attr_for(&r.export, id, &child_local, &meta),
            });
        }
        entries.sort_by_key(|e| e.fileid);
        Ok(page_entries(entries, start_after, max_entries))
    }

    fn symlink_sync(
        &self,
        dirid: fileid3,
        linkname: &filename3,
        target: &nfspath3,
        attr: &sattr3,
        client: &str,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let name = name_str(linkname)?;
        let r = self.resolve(dirid, client, "write")?;
        if !r.export.read_write {
            self.emit_event(client, &r.export.export_path, "write", "denied", None);
            return Err(nfsstat3::NFS3ERR_ROFS);
        }
        check_name(name)?;
        self.ensure_parent_dir(&r.local)?;
        let target = String::from_utf8_lossy(&target.0).to_string();
        if target.is_empty() {
            return Err(nfsstat3::NFS3ERR_INVAL);
        }
        let child_local = r.local.join(name);
        make_symlink(Path::new(&target), &child_local).map_err(io_err)?;
        let id = self.intern(&r.export.export_path, &r.rel.join(name));
        self.apply_new_attr(attr, &r.export.export_path, &child_local, client, false)?;
        let meta = fs::symlink_metadata(&child_local).map_err(io_err)?;
        let out_attr = self.attr_for(&r.export, id, &child_local, &meta);
        self.emit_event(client, &r.export.export_path, "write", "ok", None);
        Ok((id, out_attr))
    }

    fn readlink_sync(&self, id: fileid3, client: &str) -> Result<nfspath3, nfsstat3> {
        let r = self.resolve(id, client, "lookup")?;
        let link = fs::read_link(&r.local).map_err(io_err)?;
        Ok(nfspath3::from(path_bytes(&link)))
    }
}

fn page_entries(entries: Vec<DirEntry>, start_after: fileid3, max_entries: usize) -> ReadDirResult {
    let max_entries = max_entries.max(1);
    let mut out = Vec::new();
    let mut end = true;
    for e in entries.into_iter().filter(|e| e.fileid > start_after) {
        if out.len() >= max_entries {
            end = false;
            break;
        }
        out.push(e);
    }
    ReadDirResult { entries: out, end }
}

fn root_attr() -> fattr3 {
    let now = nfstime_system(SystemTime::now());
    fattr3 {
        ftype: ftype3::NF3DIR,
        mode: 0o755,
        nlink: 2,
        uid: 0,
        gid: 0,
        size: 0,
        used: 0,
        rdev: specdata3::default(),
        fsid: 0,
        fileid: ROOT_ID,
        atime: now,
        mtime: now,
        ctime: now,
    }
}

fn name_str(filename: &filename3) -> Result<&str, nfsstat3> {
    std::str::from_utf8(&filename.0).map_err(|_| nfsstat3::NFS3ERR_INVAL)
}

fn check_name(name: &str) -> Result<(), nfsstat3> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(nfsstat3::NFS3ERR_INVAL);
    }
    if name.len() > 255 {
        return Err(nfsstat3::NFS3ERR_NAMETOOLONG);
    }
    if name.contains(['/', '\\', '\0', ':']) {
        return Err(nfsstat3::NFS3ERR_INVAL);
    }
    if name.chars().any(|c| (c as u32) < 0x20) {
        return Err(nfsstat3::NFS3ERR_INVAL);
    }
    // Windows silently strips trailing dots/spaces; reject them up front.
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(nfsstat3::NFS3ERR_INVAL);
    }
    Ok(())
}

fn io_err(e: std::io::Error) -> nfsstat3 {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => return nfsstat3::NFS3ERR_NOENT,
        PermissionDenied => return nfsstat3::NFS3ERR_ACCES,
        AlreadyExists => return nfsstat3::NFS3ERR_EXIST,
        InvalidInput => return nfsstat3::NFS3ERR_INVAL,
        _ => {}
    }
    // Windows-specific codes that std maps to Uncategorized/Other.
    match e.raw_os_error() {
        Some(2) | Some(3) => nfsstat3::NFS3ERR_NOENT,
        Some(5) | Some(32) | Some(33) => nfsstat3::NFS3ERR_ACCES,
        Some(145) => nfsstat3::NFS3ERR_NOTEMPTY,
        Some(183) => nfsstat3::NFS3ERR_EXIST,
        Some(267) => nfsstat3::NFS3ERR_NOTDIR,
        _ => nfsstat3::NFS3ERR_IO,
    }
}

fn nfstime_system(t: SystemTime) -> nfstime3 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => nfstime3 {
            seconds: d.as_secs() as u32,
            nseconds: d.subsec_nanos(),
        },
        Err(_) => nfstime3::default(),
    }
}

/// Open a file or directory for timestamp updates. Windows needs
/// `FILE_FLAG_BACKUP_SEMANTICS` to open directories.
fn open_for_times(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0200_0000);
    }
    opts.open(path)
}

fn nfstime_to_system(t: nfstime3) -> SystemTime {
    UNIX_EPOCH + std::time::Duration::new(t.seconds as u64, t.nseconds)
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn parse_ip_addr(client: &str) -> Option<IpAddr> {
    if let Ok(sa) = client.parse::<SocketAddr>() {
        return Some(sa.ip());
    }
    client.parse::<IpAddr>().ok()
}

fn parse_client_ipv4(client: &str) -> Option<Ipv4Addr> {
    match parse_ip_addr(client)? {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
    }
}

fn client_ip_text(client: &str) -> String {
    match parse_ip_addr(client) {
        Some(IpAddr::V4(v4)) => v4.to_string(),
        Some(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => v6.to_string(),
        },
        None => client.to_string(),
    }
}

fn cidr_matches(cidr: &str, ip: Ipv4Addr) -> bool {
    let (base, prefix) = match cidr.split_once('/') {
        Some((b, p)) => match p.parse::<u8>() {
            Ok(n) if n <= 32 => (b, n),
            _ => return false,
        },
        None => (cidr, 32),
    };
    let Ok(base_ip) = base.parse::<Ipv4Addr>() else {
        return false;
    };
    if prefix == 0 {
        return true;
    }
    let mask = u32::MAX << (32 - prefix);
    (u32::from(base_ip) & mask) == (u32::from(ip) & mask)
}

// Windows: `std::os::windows::fs::MetadataExt::file_index` is still unstable,
// so query BY_HANDLE_FILE_INFORMATION directly. FILE_FLAG_BACKUP_SEMANTICS is
// required to open directories. Falls back to a path hash if the query fails.
#[cfg(windows)]
mod win_file {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn GetFileInformationByHandle(
            handle: *mut c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
        // Matches the isize signature declared in crate::service (same symbol).
        fn CloseHandle(handle: isize) -> i32;
    }

    pub fn file_index(path: &Path) -> Option<u64> {
        const FILE_SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
        const OPEN_EXISTING: u32 = 3;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_ALL,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle as isize == -1 {
            return None;
        }
        let mut info: ByHandleFileInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
        unsafe {
            CloseHandle(handle as isize);
        }
        if ok == 0 {
            return None;
        }
        Some(((info.file_index_high as u64) << 32) | info.file_index_low as u64)
    }
}

#[cfg(windows)]
fn win_file_index(path: &Path) -> u64 {
    win_file::file_index(path)
        .unwrap_or_else(|| fnv1a(path.to_string_lossy().to_lowercase().as_bytes()))
}

#[cfg(not(windows))]
fn win_file_index(_path: &Path) -> u64 {
    0
}

#[cfg(windows)]
fn make_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    // Windows needs to know the target kind up front; try file then dir.
    match symlink_file(target, link) {
        Ok(()) => Ok(()),
        Err(file_err) => symlink_dir(target, link).map_err(|_| file_err),
    }
}

#[cfg(not(windows))]
fn make_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        path.to_string_lossy().into_owned().into_bytes()
    }
}

async fn blocking<T, F>(inner: &Arc<VfsInner>, f: F) -> Result<T, nfsstat3>
where
    T: Send + 'static,
    F: FnOnce(Arc<VfsInner>, String) -> Result<T, nfsstat3> + Send + 'static,
{
    let inner = Arc::clone(inner);
    let client = current_client_addr();
    tokio::task::spawn_blocking(move || f(inner, client))
        .await
        .map_err(|_| nfsstat3::NFS3ERR_IO)?
}

/// `NFSFileSystem` adapter handed to the TCP listener.
#[derive(Clone)]
pub struct VfsHandle(pub(crate) Arc<VfsInner>);

#[async_trait]
impl NFSFileSystem for VfsHandle {
    fn capabilities(&self) -> VFSCapabilities {
        VFSCapabilities::ReadWrite
    }

    fn root_dir(&self) -> fileid3 {
        ROOT_ID
    }

    fn list_exports(&self) -> Vec<String> {
        let client = current_client_addr();
        self.0
            .exports
            .read()
            .unwrap()
            .iter()
            .filter(|e| self.0.client_allowed(e, &client))
            .map(|e| e.export_path.clone())
            .collect()
    }

    async fn mount_export(&self, path: &str) -> Result<fileid3, nfsstat3> {
        let path = path.to_string();
        blocking(&self.0, move |inner, client| {
            inner.mount_export_sync(&path, &client)
        })
        .await
    }

    async fn access(&self, id: fileid3, access: u32) -> Result<u32, nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.access_sync(id, access, &client)
        })
        .await
    }

    async fn lookup(&self, dirid: fileid3, filename: &filename3) -> Result<fileid3, nfsstat3> {
        let filename = filename.clone();
        blocking(&self.0, move |inner, client| {
            inner.lookup_sync(dirid, &filename, &client)
        })
        .await
    }

    async fn getattr(&self, id: fileid3) -> Result<fattr3, nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.getattr_sync(id, &client)
        })
        .await
    }

    async fn setattr(&self, id: fileid3, setattr: sattr3) -> Result<fattr3, nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.setattr_sync(id, setattr, &client)
        })
        .await
    }

    async fn read(
        &self,
        id: fileid3,
        offset: u64,
        count: u32,
    ) -> Result<(Vec<u8>, bool), nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.read_sync(id, offset, count, &client)
        })
        .await
    }

    async fn write(&self, id: fileid3, offset: u64, data: &[u8]) -> Result<fattr3, nfsstat3> {
        let data = data.to_vec();
        blocking(&self.0, move |inner, client| {
            inner.write_sync(id, offset, &data, &client)
        })
        .await
    }

    async fn create(
        &self,
        dirid: fileid3,
        filename: &filename3,
        attr: sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let filename = filename.clone();
        blocking(&self.0, move |inner, client| {
            inner.create_sync(dirid, &filename, Some(&attr), false, &client)
        })
        .await
    }

    async fn create_exclusive(
        &self,
        dirid: fileid3,
        filename: &filename3,
    ) -> Result<fileid3, nfsstat3> {
        let filename = filename.clone();
        blocking(&self.0, move |inner, client| {
            inner.create_exclusive_sync(dirid, &filename, &client)
        })
        .await
    }

    async fn mkdir(
        &self,
        dirid: fileid3,
        dirname: &filename3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let dirname = dirname.clone();
        blocking(&self.0, move |inner, client| {
            inner.mkdir_sync(dirid, &dirname, &client)
        })
        .await
    }

    async fn remove(&self, dirid: fileid3, filename: &filename3) -> Result<(), nfsstat3> {
        let filename = filename.clone();
        blocking(&self.0, move |inner, client| {
            inner.remove_sync(dirid, &filename, &client)
        })
        .await
    }

    async fn rename(
        &self,
        from_dirid: fileid3,
        from_filename: &filename3,
        to_dirid: fileid3,
        to_filename: &filename3,
    ) -> Result<(), nfsstat3> {
        let from_filename = from_filename.clone();
        let to_filename = to_filename.clone();
        blocking(&self.0, move |inner, client| {
            inner.rename_sync(from_dirid, &from_filename, to_dirid, &to_filename, &client)
        })
        .await
    }

    async fn readdir(
        &self,
        dirid: fileid3,
        start_after: fileid3,
        max_entries: usize,
    ) -> Result<ReadDirResult, nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.readdir_sync(dirid, start_after, max_entries, &client)
        })
        .await
    }

    async fn symlink(
        &self,
        dirid: fileid3,
        linkname: &filename3,
        symlink: &nfspath3,
        attr: &sattr3,
    ) -> Result<(fileid3, fattr3), nfsstat3> {
        let linkname = linkname.clone();
        let symlink = symlink.clone();
        let attr = *attr;
        blocking(&self.0, move |inner, client| {
            inner.symlink_sync(dirid, &linkname, &symlink, &attr, &client)
        })
        .await
    }

    async fn readlink(&self, id: fileid3) -> Result<nfspath3, nfsstat3> {
        blocking(&self.0, move |inner, client| {
            inner.readlink_sync(id, &client)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::NfsVersion;
    use std::sync::Mutex as StdMutex;

    fn named(s: &str) -> filename3 {
        filename3::from(s.as_bytes().to_vec())
    }

    fn setup() -> (
        tempfile::TempDir,
        VfsInner,
        String,
        Arc<StdMutex<Vec<NfsEvent>>>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut item = ExportItem::new(dir.path().to_string_lossy().to_string(), "/share");
        item.version = NfsVersion::V3;
        let inner = VfsInner::new();
        inner.set_exports(&[item]);
        inner.set_default_allow_all(true);
        let events = Arc::new(StdMutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        inner.subscribe_events(Arc::new(move |ev| sink.lock().unwrap().push(ev)));
        (dir, inner, "127.0.0.1:40000".to_string(), events)
    }

    #[test]
    fn file_roundtrip_and_chmod_event() {
        let (_dir, inner, client, events) = setup();
        let root = inner.mount_export_sync("/share", &client).unwrap();
        assert!(matches!(
            inner.lookup_sync(root, &named("hello.txt"), &client),
            Err(nfsstat3::NFS3ERR_NOENT)
        ));

        let (fid, attr) = inner
            .create_sync(root, &named("hello.txt"), None, false, &client)
            .unwrap();
        assert_eq!(attr.ftype as u32, ftype3::NF3REG as u32);

        let attr = inner.write_sync(fid, 0, b"hello world", &client).unwrap();
        assert_eq!(attr.size, 11);
        let (head, eof) = inner.read_sync(fid, 0, 5, &client).unwrap();
        assert_eq!(head, b"hello");
        assert!(!eof);
        let (tail, eof) = inner.read_sync(fid, 6, 100, &client).unwrap();
        assert_eq!(tail, b"world");
        assert!(eof);

        let s = sattr3 {
            mode: set_mode3::mode(0o600),
            ..sattr3::default()
        };
        let attr = inner.setattr_sync(fid, s, &client).unwrap();
        assert_eq!(attr.mode & 0o777, 0o600);
        assert_eq!(
            inner.getattr_sync(fid, &client).unwrap().mode & 0o777,
            0o600
        );

        let chmod = events
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.op == "chmod" && e.result == "ok")
            .cloned()
            .expect("chmod event emitted");
        assert_eq!(chmod.export_path, "/share");
        assert_eq!(chmod.client_ip, "127.0.0.1");
        let detail = chmod.chmod.expect("chmod detail present");
        assert_eq!(detail.nfs_mode, 0o600);
        assert_ne!(detail.win_file_index, 0);
    }

    #[test]
    fn directory_listing_rename_and_remove() {
        let (_dir, inner, client, _events) = setup();
        let root = inner.mount_export_sync("/share", &client).unwrap();
        inner
            .create_sync(root, &named("a.txt"), None, false, &client)
            .unwrap();
        let (sub, _) = inner.mkdir_sync(root, &named("sub"), &client).unwrap();

        // Paginate the root listing two entries at a time.
        let mut names = Vec::new();
        let mut start = 0u64;
        loop {
            let page = inner.readdir_sync(root, start, 2, &client).unwrap();
            for e in &page.entries {
                names.push(String::from_utf8_lossy(&e.name.0).to_string());
            }
            if page.end {
                break;
            }
            start = page.entries.last().unwrap().fileid;
        }
        names.sort();
        assert_eq!(names, vec![".", "..", "a.txt", "sub"]);

        let file_id = inner.lookup_sync(root, &named("a.txt"), &client).unwrap();
        inner
            .rename_sync(root, &named("a.txt"), sub, &named("b.txt"), &client)
            .unwrap();
        assert!(matches!(
            inner.lookup_sync(root, &named("a.txt"), &client),
            Err(nfsstat3::NFS3ERR_NOENT)
        ));
        // Renamed handle remains valid and resolves to the new location.
        assert_eq!(
            inner.lookup_sync(sub, &named("b.txt"), &client).unwrap(),
            file_id
        );
        assert_eq!(
            inner.getattr_sync(file_id, &client).unwrap().fileid,
            file_id
        );

        inner.remove_sync(sub, &named("b.txt"), &client).unwrap();
        assert!(matches!(
            inner.lookup_sync(sub, &named("b.txt"), &client),
            Err(nfsstat3::NFS3ERR_NOENT)
        ));
    }

    #[test]
    fn read_only_export_refuses_writes_with_denied_event() {
        let dir = tempfile::tempdir().unwrap();
        let mut item = ExportItem::new(dir.path().to_string_lossy().to_string(), "/ro");
        item.read_write = false;
        let inner = VfsInner::new();
        inner.set_exports(&[item]);
        let events = Arc::new(StdMutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        inner.subscribe_events(Arc::new(move |ev| sink.lock().unwrap().push(ev)));
        let client = "127.0.0.1:40001";
        let root = inner.mount_export_sync("/ro", client).unwrap();
        assert!(matches!(
            inner.create_sync(root, &named("x"), None, false, client),
            Err(nfsstat3::NFS3ERR_ROFS)
        ));
        assert_eq!(inner.access_sync(root, 0x3f, client).unwrap() & 0x04, 0);
        let last = events.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last.result, "denied");
        assert!(last.chmod.is_none());
    }

    #[test]
    fn cidr_allowlist_blocks_unlisted_clients() {
        let dir = tempfile::tempdir().unwrap();
        let mut item = ExportItem::new(dir.path().to_string_lossy().to_string(), "/lan");
        item.allow_cidrs = vec!["10.0.0.0/24".into()];
        let inner = VfsInner::new();
        inner.set_exports(&[item]);
        inner.set_default_allow_all(false);
        assert!(matches!(
            inner.mount_export_sync("/lan", "192.168.1.9:1000"),
            Err(nfsstat3::NFS3ERR_ACCES)
        ));
        assert!(inner.mount_export_sync("/lan", "10.0.0.7:1000").is_ok());
        assert!(cidr_matches("10.0.0.0/24", "10.0.0.255".parse().unwrap()));
        assert!(!cidr_matches("10.0.0.0/24", "10.0.1.1".parse().unwrap()));
        assert!(cidr_matches("10.0.0.5", "10.0.0.5".parse().unwrap()));
    }

    #[test]
    fn setattr_sets_client_mtime() {
        let (_dir, inner, client, _events) = setup();
        let root = inner.mount_export_sync("/share", &client).unwrap();
        let (fid, _) = inner
            .create_sync(root, &named("times.txt"), None, false, &client)
            .unwrap();
        let target = nfstime3 {
            seconds: 1_577_934_245,
            nseconds: 0,
        };
        let s = sattr3 {
            mtime: set_mtime::SET_TO_CLIENT_TIME(target),
            ..sattr3::default()
        };
        let attr = inner.setattr_sync(fid, s, &client).unwrap();
        assert_eq!(attr.mtime.seconds, target.seconds);
        assert_eq!(
            inner.getattr_sync(fid, &client).unwrap().mtime.seconds,
            target.seconds
        );
    }
}
