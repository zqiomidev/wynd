//! Real NFSv3 server backend.
//!
//! [`NfsV3Backend`] speaks NFSv3 (RFC 1813), MOUNT v3 and a best-effort
//! PORTMAP v2 on TCP 111, exporting configured Windows directories through
//! [`vfs::VfsHandle`]. The wire protocol implementation lives in the vendored
//! `wynd_nfs` crate; this module owns the Windows filesystem mapping, per-export
//! access checks and audit/chmod event emission.

mod backend;
mod portmap;
mod vfs;

pub use backend::NfsV3Backend;
pub use vfs::VfsInner;
