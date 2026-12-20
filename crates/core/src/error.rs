use std::io;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("service not running")]
    NotRunning,
    #[error("service already running")]
    AlreadyRunning,
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Other(String),
}

#[cfg(feature = "sled")]
impl From<sled::Error> for ServiceError {
    fn from(e: sled::Error) -> Self {
        ServiceError::Storage(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ServiceError>;
