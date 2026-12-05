use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("not a .tlr file (bad magic)")]
    BadMagic,
    #[error("unsupported .tlr format version {0}")]
    UnsupportedVersion(u16),
    #[error("corrupt recording: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn corrupt(msg: impl Into<String>) -> Error {
    Error::Corrupt(msg.into())
}

/// The caller passed data the format cannot store (too long, too many).
pub(crate) fn invalid_input(msg: impl Into<String>) -> Error {
    Error::Io(io::Error::new(io::ErrorKind::InvalidInput, msg.into()))
}
