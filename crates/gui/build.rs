use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Third-party crates shown in the About dialog. Versions are read from
/// Cargo.lock at build time so the list never drifts from the real build.
const SHOWN_DEPS: &[&str] = &[
    "egui",
    "eframe",
    "sled",
    "serde",
    "serde_json",
    "chrono",
    "tray-icon",
];

fn main() {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root_manifest = manifest_dir
        .ancestors()
        .nth(2)
        .map(|p| p.join("Cargo.toml"))
        .expect("workspace root Cargo.toml");
    println!("cargo:rerun-if-changed={}", root_manifest.display());
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rustc-env=COMPILE_UNIX={}", unix);

    // Dependency versions for the About dialog.
    let deps = dependency_versions();
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let list = deps
        .iter()
        .map(|(n, v)| format!("(\"{n}\", \"{v}\")"))
        .collect::<Vec<_>>()
        .join(", ");
    std::fs::write(
        out.join("deps.rs"),
        format!(
            "/// Direct third-party dependencies and their resolved versions.\n\
             pub const DEPENDENCIES: &[(&str, &str)] = &[{list}];\n"
        ),
    )
    .expect("write deps.rs");

    // Embed the app icon + version info so Explorer / taskbar / Alt-Tab show
    // the new mark even before the window sets its runtime icon. Every
    // identity field comes from Cargo/workspace metadata instead of a static
    // .rc file so version bumps never leave stale strings behind.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let rc_path = out.join("app.res.rc");
        let ico = manifest_dir
            .join("assets")
            .join("app.ico")
            .display()
            .to_string()
            .replace('\\', "/");
        let project_name = workspace_project_name(&root_manifest)
            .unwrap_or_else(|| env!("CARGO_PKG_NAME").to_string());
        let bin_name =
            package_bin_name(&manifest_dir).unwrap_or_else(|| env!("CARGO_PKG_NAME").to_string());
        let version = env!("CARGO_PKG_VERSION");
        let quad = version_quad(version);
        let rc = format!(
            "1 ICON \"{ico}\"\n\
             1 VERSIONINFO\n\
             FILEVERSION {a},{b},{c},{d}\n\
             PRODUCTVERSION {a},{b},{c},{d}\n\
             FILEOS 0x40004\n\
             FILETYPE 0x1\n\
             BEGIN\n\
               BLOCK \"StringFileInfo\"\n\
               BEGIN\n\
                 BLOCK \"080404b0\"\n\
                 BEGIN\n\
                   VALUE \"CompanyName\", \"{authors}\"\n\
                   VALUE \"FileDescription\", \"{description}\"\n\
                   VALUE \"FileVersion\", \"{version}\"\n\
                   VALUE \"InternalName\", \"{bin}\"\n\
                   VALUE \"OriginalFilename\", \"{bin}.exe\"\n\
                   VALUE \"ProductName\", \"{project}\"\n\
                   VALUE \"ProductVersion\", \"{version}\"\n\
                 END\n\
               END\n\
               BLOCK \"VarFileInfo\"\n\
               BEGIN\n\
                 VALUE \"Translation\", 0x0804, 1200\n\
               END\n\
             END\n",
            a = quad[0],
            b = quad[1],
            c = quad[2],
            d = quad[3],
            authors = rc_escape(env!("CARGO_PKG_AUTHORS")),
            description = rc_escape(env!("CARGO_PKG_DESCRIPTION")),
            version = rc_escape(version),
            bin = rc_escape(&bin_name),
            project = rc_escape(&project_name),
        );
        std::fs::write(&rc_path, rc).expect("write generated app.res.rc");
        embed_resource::compile(&rc_path, embed_resource::NONE)
            .manifest_optional()
            .expect("embed app resources");
    }
}

fn version_quad(version: &str) -> [u16; 4] {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut out = [0u16; 4];
    for (i, part) in core.split('.').take(4).enumerate() {
        out[i] = part.parse().unwrap_or(0);
    }
    out
}

fn rc_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\"\"")
}

fn package_bin_name(manifest_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest_dir.join("Cargo.toml")).ok()?;
    let mut in_bin = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_bin = line == "[[bin]]";
            continue;
        }
        if !in_bin {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "name" {
                let v = v.trim().trim_matches('"');
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn workspace_project_name(root_manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root_manifest).ok()?;
    let mut in_section = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.metadata.project]";
            continue;
        }
        if !in_section {
            continue;
        }
        let (k, v) = line.split_once('=')?;
        if k.trim() == "name" {
            let v = v.trim();
            if let Some(rest) = v.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
    }
    None
}

/// Parse `Cargo.lock` for the versions of [`SHOWN_DEPS`].
///
/// A full TOML parser is overkill here: the file has a very regular shape
/// (`[[package]]` blocks with `name` / `version` keys).
fn dependency_versions() -> Vec<(String, String)> {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let lock_path = manifest
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("Cargo.lock"));
    let Some(text) = lock_path.and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut name = String::new();
    let mut version = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t == "[[package]]" {
            name.clear();
            version.clear();
        } else if let Some(v) = t.strip_prefix("name = \"") {
            name = v.trim_end_matches('"').to_string();
        } else if let Some(v) = t.strip_prefix("version = \"") {
            version = v.trim_end_matches('"').to_string();
        } else if t.is_empty() && !name.is_empty() {
            if SHOWN_DEPS.contains(&name.as_str()) {
                out.push((name.clone(), version.clone()));
            }
            name.clear();
            version.clear();
        }
    }
    out
}
