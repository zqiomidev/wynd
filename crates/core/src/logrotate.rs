//! Numbered log rotation (`name.log` -> `name.log.1` -> `name.log.2` ...)
//! with bounded retention, shared by the audit log and the daemon spawn log.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Path of rotated slot `index` (1-based): `foo.log` -> `foo.log.1`.
pub fn rotated_path(path: &Path, index: usize) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{index}"));
    path.with_file_name(name)
}

/// Remove rotated slots outside `1..=keep` and any malformed `.0` slot.
pub fn prune_rotated(path: &Path, keep: usize) {
    let keep = keep.max(1);
    let Some(dir) = path.parent() else {
        return;
    };
    let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let prefix = format!("{base}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(tail) = name.strip_prefix(&prefix) else {
            continue;
        };
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(index) = tail.parse::<usize>() else {
            continue;
        };
        if index == 0 || index > keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Rotate `path` one slot down and keep at most `keep` rotated copies.
///
/// On Windows `rename` fails when the destination exists, so every slot is
/// removed before being replaced.
pub fn rotate(path: &Path, keep: usize) -> io::Result<()> {
    let keep = keep.max(1);
    if !path.exists() {
        prune_rotated(path, keep);
        return Ok(());
    }
    let _ = fs::remove_file(rotated_path(path, keep));
    for i in (1..keep).rev() {
        let from = rotated_path(path, i);
        if !from.exists() {
            continue;
        }
        let to = rotated_path(path, i + 1);
        let _ = fs::remove_file(&to);
        let _ = fs::rename(&from, &to);
    }
    let first = rotated_path(path, 1);
    let _ = fs::remove_file(&first);
    fs::rename(path, &first)?;
    prune_rotated(path, keep);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_into_numbered_slots_and_prunes_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.log");
        for i in 1..=5 {
            fs::write(&path, format!("run {i}")).unwrap();
            rotate(&path, 3).unwrap();
        }
        for i in 1..=3 {
            let p = rotated_path(&path, i);
            assert!(p.exists(), "missing {}", p.display());
        }
        assert!(!rotated_path(&path, 4).exists());
        assert_eq!(fs::read_to_string(rotated_path(&path, 1)).unwrap(), "run 5");
        assert_eq!(fs::read_to_string(rotated_path(&path, 3)).unwrap(), "run 3");
    }

    #[test]
    fn prune_drops_extra_slots_and_keeps_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.log");
        for i in 1..=6 {
            fs::write(rotated_path(&path, i), "x").unwrap();
        }
        fs::write(dir.path().join("audit-export-1.log"), "keep").unwrap();
        fs::write(dir.path().join("audit.log.abc"), "keep").unwrap();
        prune_rotated(&path, 2);
        assert!(rotated_path(&path, 1).exists());
        assert!(rotated_path(&path, 2).exists());
        assert!(!rotated_path(&path, 3).exists());
        assert!(!rotated_path(&path, 6).exists());
        assert!(dir.path().join("audit-export-1.log").exists());
        assert!(dir.path().join("audit.log.abc").exists());
    }
}
