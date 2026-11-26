//! Error type shared by the library and the server.
//!
//! Python raises `ValueError` / `FileNotFoundError` / runtime errors; the Rust
//! port keeps their message text and distinguishes the kinds the CLI maps to
//! usage errors.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Value,
    NotFound,
    Io,
    Runtime,
}

#[derive(Debug, Clone)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl Error {
    pub fn value(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Value,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::NotFound,
            message: message.into(),
        }
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Io,
            message: message.into(),
        }
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Runtime,
            message: message.into(),
        }
    }

    pub fn is_value(&self) -> bool {
        self.kind == ErrorKind::Value
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Error::io(value.to_string())
    }
}

impl From<String> for Error {
    fn from(value: String) -> Self {
        Error::runtime(value)
    }
}

impl From<&str> for Error {
    fn from(value: &str) -> Self {
        Error::runtime(value)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
