//! Wynd — core library.
//!
//! Pure business logic, no UI / no CLI / no process management entrypoint.
//! The `cli`, `gui` and `daemon` crates are thin shells built on top of this.

pub mod audit;
pub mod bus;
pub mod config;
pub mod error;
pub mod exports;
pub mod ipc;
pub mod logrotate;
pub mod meta;
pub mod metadata;
pub mod mount;
pub mod net;
pub mod nfs_server;
pub mod paths;
pub mod protocol;
pub mod service;
pub mod types;

pub use error::{Result, ServiceError};
