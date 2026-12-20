//! Project identity and release metadata.
//!
//! Values are derived once from the workspace `Cargo.toml` so runtime shell
//! text, Windows resources, packaging scripts and CI all stay in sync.

/// Display name of the product (`[workspace.metadata.project].name`).
pub const NAME: &str = env!("WYND_PROJECT_NAME");
/// Crate/workspace version (`[workspace.package].version`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Short product description (`[workspace.package].description`).
pub const DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");
/// Authors string (`[workspace.package].authors`).
pub const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");
/// License identifier (`[workspace.metadata.project].license-id`); the full
/// terms live in the repository root `LICENSE` (`license-file` in Cargo.toml).
pub const LICENSE: &str = env!("WYND_LICENSE_ID");
/// Repository URL (`[workspace.package].repository`).
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Issue tracker URL derived from [`REPOSITORY`].
pub const ISSUES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");
/// Releases page URL derived from [`REPOSITORY`].
pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

/// CLI binary name (matches `crates/cli/Cargo.toml`).
pub const BIN_CLI: &str = "wynd";
/// Daemon binary name (matches `crates/daemon/Cargo.toml`).
pub const BIN_DAEMON: &str = "wynd-daemon";
/// GUI binary name (matches `crates/gui/Cargo.toml`).
pub const BIN_GUI: &str = "wynd-gui";
/// Daemon executable file name on the current platform.
#[cfg(windows)]
pub const DAEMON_EXE: &str = "wynd-daemon.exe";
/// Daemon executable file name on the current platform.
#[cfg(not(windows))]
pub const DAEMON_EXE: &str = "wynd-daemon";
/// HKCU Run value name used for logon autostart.
pub const AUTOSTART_RUN_VALUE: &str = "WyndDaemon";
/// Tray icon id passed to `tray-icon`.
pub const TRAY_ID: &str = "wynd-tray";
