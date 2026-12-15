use std::io;

/// Errors returned by the engine.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("adb command failed: {0}")]
    Adb(String),

    #[error("i/o error: {0}")]
    Io(#[from] io::Error),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("no adb device found")]
    NoDevice,

    #[error("timed out waiting for {0}")]
    Timeout(&'static str),

    #[error("scrcpy server failed: {0}")]
    Server(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),
}

pub type Result<T> = std::result::Result<T, Error>;
