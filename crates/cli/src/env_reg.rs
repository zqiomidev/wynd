//! User environment-variable management for the portable install.
//!
//! `env install` appends `<root>\bin` to the **user** `Path` so the CLIs are
//! callable from any terminal without an installer or elevation (HKCU only).
//!
//! Why not `setx`: it truncates values over 1024 characters and rewrites
//! `REG_EXPAND_SZ` as `REG_SZ`, which silently breaks other tools that store
//! `%VAR%` references in their PATH entries. We read/modify/write the raw
//! registry value and preserve its type, then broadcast `WM_SETTINGCHANGE` so
//! newly opened terminals pick it up.

use std::path::Path;

use serde_json::{json, Value};

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;

const ERROR_SUCCESS: i32 = 0;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_FILE_NOT_FOUND: i32 = 2;

/// HKEY_CURRENT_USER, sign-extended into a handle.
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;

const HWND_BROADCAST: isize = 0xFFFF;
const WM_SETTINGCHANGE: u32 = 0x001A;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

extern "system" {
    fn RegOpenKeyExW(
        key: isize,
        sub_key: *const u16,
        reserved: u32,
        access: u32,
        out: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        key: isize,
        value_name: *const u16,
        reserved: *const u32,
        ty: *mut u32,
        data: *mut u8,
        cb: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        key: isize,
        value_name: *const u16,
        reserved: u32,
        ty: u32,
        data: *const u8,
        cb: u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;

    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

/// Rendered result of an `env` subcommand: machine JSON plus human text.
pub struct EnvReport {
    pub json: Value,
    pub human: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn type_name(ty: u32) -> &'static str {
    match ty {
        REG_SZ => "REG_SZ",
        REG_EXPAND_SZ => "REG_EXPAND_SZ",
        _ => "OTHER",
    }
}

fn open_env_key() -> Result<isize, String> {
    let sub = wide("Environment");
    let mut key: isize = 0;
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(format!(
            "cannot open HKCU\\Environment (code {}); not permitted or registry unavailable",
            rc
        ));
    }
    Ok(key)
}

/// Read the user `Path` value and its registry type.
fn read_user_path() -> Result<(String, u32), String> {
    let key = open_env_key()?;
    let name = wide("Path");
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut ty,
            std::ptr::null_mut(),
            &mut cb,
        )
    };
    if rc == ERROR_FILE_NOT_FOUND {
        unsafe { RegCloseKey(key) };
        // No user Path yet: create one that expands %VARS% like the OS default.
        return Ok((String::new(), REG_EXPAND_SZ));
    }
    if rc != ERROR_SUCCESS && rc != ERROR_MORE_DATA {
        unsafe { RegCloseKey(key) };
        return Err(format!("cannot read user Path (code {})", rc));
    }
    let mut buf = vec![0u8; cb as usize + 2];
    let mut cb2 = buf.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut cb2,
        )
    };
    unsafe { RegCloseKey(key) };
    if rc != ERROR_SUCCESS {
        return Err(format!("cannot read user Path (code {})", rc));
    }
    let units: Vec<u16> = buf[..cb2 as usize]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let value = String::from_utf16_lossy(&units);
    Ok((value.trim_end_matches('\0').to_string(), ty))
}

fn write_user_path(value: &str, ty: u32) -> Result<(), String> {
    let key = open_env_key()?;
    let name = wide("Path");
    let mut data = wide(value);
    let bytes = (data.len() * 2) as u32;
    let rc = unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            ty,
            data.as_mut_ptr() as *const u8,
            bytes,
        )
    };
    unsafe { RegCloseKey(key) };
    if rc != ERROR_SUCCESS {
        return Err(format!("cannot write user Path (code {})", rc));
    }
    Ok(())
}

/// Tell the shell that the environment changed so new terminals inherit it.
fn broadcast_env_change() -> bool {
    let s = wide("Environment");
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            s.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            3000,
            &mut result,
        )
    };
    ok != 0
}

/// Compare PATH entries regardless of case, separators or a trailing slash.
fn normalize(entry: &str) -> String {
    entry
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

fn contains_bin(path_value: &str, bin: &Path) -> bool {
    let want = normalize(&bin.display().to_string());
    path_value.split(';').any(|e| normalize(e) == want)
}

fn bin_exists() -> bool {
    wynd_core::paths::bin_dir().is_dir()
}

fn base_json(action: &str) -> serde_json::Map<String, Value> {
    let root = wynd_core::paths::root();
    let mut m = serde_json::Map::new();
    m.insert("action".into(), json!(action));
    m.insert("root".into(), json!(root.display().to_string()));
    m.insert(
        "bin".into(),
        json!(wynd_core::paths::bin_dir().display().to_string()),
    );
    m
}

pub fn show() -> Result<EnvReport, String> {
    let (path_value, ty) = read_user_path()?;
    let bin = wynd_core::paths::bin_dir();
    let contains = contains_bin(&path_value, &bin);

    let mut json = base_json("show");
    json.insert(
        "data".into(),
        json!(wynd_core::paths::data_dir().display().to_string()),
    );
    json.insert(
        "share".into(),
        json!(wynd_core::paths::share_dir().display().to_string()),
    );
    json.insert(
        "share_exists".into(),
        json!(wynd_core::paths::share_dir().is_dir()),
    );
    json.insert("bin_contains_self".into(), json!(contains));
    json.insert("path_value_type".into(), json!(type_name(ty)));
    json.insert("user_path".into(), json!(path_value));

    let human = format!(
        "root:        {}\nbin:         {}\ndata:        {}\nshare:       {} ({})\nuser PATH:   {} entries, contains bin: {}\nvalue type:  {}",
        wynd_core::paths::root().display(),
        bin.display(),
        wynd_core::paths::data_dir().display(),
        wynd_core::paths::share_dir().display(),
        if wynd_core::paths::share_dir().is_dir() {
            "exists"
        } else {
            "missing"
        },
        path_value.split(';').filter(|s| !s.trim().is_empty()).count(),
        if contains { "yes" } else { "no" },
        type_name(ty),
    );
    Ok(EnvReport {
        json: Value::Object(json),
        human,
    })
}

pub fn install() -> Result<EnvReport, String> {
    let (path_value, ty) = read_user_path()?;
    let bin = wynd_core::paths::bin_dir();
    let already = contains_bin(&path_value, &bin);

    let mut changed = false;
    let mut backup_path = None;
    if !already {
        // Snapshot the untouched PATH once, so uninstall can be audited.
        let backup = wynd_core::paths::env_backup_path();
        if !backup.exists() {
            if let Some(parent) = backup.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let snap = json!({
                "taken_at_ms": wynd_core::protocol::now_ms(),
                "path_value": path_value,
                "value_type": type_name(ty),
            });
            if let Ok(bytes) = serde_json::to_vec_pretty(&snap) {
                let _ = std::fs::write(&backup, bytes);
                backup_path = Some(backup.display().to_string());
            }
        }
        let trimmed = path_value.trim_end_matches(';');
        let new_value = if trimmed.is_empty() {
            bin.display().to_string()
        } else {
            format!("{};{}", trimmed, bin.display())
        };
        // Preserve REG_EXPAND_SZ when present; never downgrade to REG_SZ.
        write_user_path(&new_value, ty)?;
        changed = true;
    }
    let broadcast = if changed {
        broadcast_env_change()
    } else {
        false
    };

    let mut json = base_json("install");
    json.insert("changed".into(), json!(changed));
    json.insert("already_present".into(), json!(already));
    json.insert("broadcast".into(), json!(broadcast));
    json.insert("path_value_type".into(), json!(type_name(ty)));
    if let Some(b) = &backup_path {
        json.insert("backup".into(), json!(b));
    }

    let human = if changed {
        format!(
            "added  {}  to user PATH{}\nnote:   open a new terminal for the change to take effect{}",
            bin.display(),
            if bin_exists() { "" } else { " (warning: bin\\ not found)" },
            backup_path
                .map(|b| format!("\nbackup: {}", b))
                .unwrap_or_default()
        )
    } else {
        format!(
            "{} is already in the user PATH (nothing to do)",
            bin.display()
        )
    };
    Ok(EnvReport {
        json: Value::Object(json),
        human,
    })
}

pub fn uninstall() -> Result<EnvReport, String> {
    let (path_value, ty) = read_user_path()?;
    let bin = wynd_core::paths::bin_dir();
    let want = normalize(&bin.display().to_string());

    let mut removed = 0;
    let kept: Vec<&str> = path_value
        .split(';')
        .filter(|e| {
            if normalize(e) == want {
                removed += 1;
                false
            } else {
                !e.is_empty()
            }
        })
        .collect();

    let mut changed = false;
    let mut new_value = path_value.clone();
    if removed > 0 {
        new_value = kept.join(";");
        write_user_path(&new_value, ty)?;
        changed = true;
    }
    let broadcast = if changed {
        broadcast_env_change()
    } else {
        false
    };

    let mut json = base_json("uninstall");
    json.insert("changed".into(), json!(changed));
    json.insert("removed".into(), json!(removed));
    json.insert("broadcast".into(), json!(broadcast));
    json.insert("user_path".into(), json!(new_value));

    let human = if changed {
        format!("removed  {}  from user PATH", bin.display())
    } else {
        format!("{} was not in the user PATH (nothing to do)", bin.display())
    };
    Ok(EnvReport {
        json: Value::Object(json),
        human,
    })
}
