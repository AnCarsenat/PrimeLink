//! PrimeLink core: USB HID transport, packet framing and command layer for the HP Prime.
//!
//! Protocol knowledge comes from libhpcalcs (Lionel Debroux, 2013-2014) and is marked in
//! `docs/PROTOCOL.md` as verified / unverified. Nothing here sends a command ID that the
//! official Connectivity Kit was not observed sending.

pub mod crc;
pub mod device;
pub mod error;
pub mod fake;
pub mod files;
pub mod naming;
pub mod packet;
pub mod protocol;
pub mod transport;

pub use device::{Calculator, CalcInfo, DeviceInfo};
pub use error::{Error, Result};
pub use files::{FileType, PrimeFile};
pub use protocol::ScreenshotFormat;
