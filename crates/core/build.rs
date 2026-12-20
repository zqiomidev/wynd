use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest_dir
        .ancestors()
        .nth(2)
        .map(|p| p.join("Cargo.toml"))
        .expect("workspace root Cargo.toml");
    println!("cargo:rerun-if-changed={}", root.display());

    let text = std::fs::read_to_string(&root).expect("read workspace Cargo.toml");
    let name = metadata_value(&text, "name")
        .expect("[workspace.metadata.project].name missing from root Cargo.toml");
    println!("cargo:rustc-env=WYND_PROJECT_NAME={name}");
    let license_id = metadata_value(&text, "license-id").unwrap_or_else(|| "MITNC-1.0".into());
    println!("cargo:rustc-env=WYND_LICENSE_ID={license_id}");
}

fn metadata_value(text: &str, key: &str) -> Option<String> {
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
        if k.trim() == key {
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
