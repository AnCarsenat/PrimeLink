use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("no HP Prime found (is it plugged in and switched on?)")]
    NotFound,
    #[error("cannot open the calculator: {0}{hint}", hint = permission_hint())]
    Open(String),
    #[error("another PrimeLink window or command is already using this calculator; close it first")]
    InUse,
    #[error("USB error: {0}")]
    Usb(String),
    #[error("timed out waiting for the calculator")]
    Timeout,
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("checksum mismatch (expected {expected:04X}, got {got:04X})")]
    Crc { expected: u16, got: u16 },
    #[error("file error: {0}")]
    File(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl From<hidapi::HidError> for Error {
    fn from(e: hidapi::HidError) -> Self {
        Error::Usb(e.to_string())
    }
}

fn permission_hint() -> &'static str {
    if cfg!(target_os = "linux") {
        "\nhint: install packaging/70-hp-prime.rules into /etc/udev/rules.d/ and replug"
    } else {
        ""
    }
}

pub type Result<T> = std::result::Result<T, Error>;
