//! Minimal NFSv3 server stack.
//!
//! Vendored from `nfsserve` 0.11.0 (BSD-3-Clause, see `LICENSE` in this
//! directory) and extended with:
//! * per-request client address propagation (`context::current_client_addr`)
//! * multi-export mount resolution and export listing
//! * per-file ACCESS callback
//! * READDIR cookie pagination and COMMIT support
//! * fixes for SETATTR guard handling and READDIR byte-limit underflow

pub mod context;
mod rpc;
mod rpcwire;
mod write_counter;
pub mod xdr;

mod mount;
mod mount_handlers;

mod portmap;
mod portmap_handlers;

pub mod nfs;
mod nfs_handlers;

#[cfg(not(target_os = "windows"))]
pub mod fs_util;

pub mod tcp;
mod transaction_tracker;
pub mod vfs;
