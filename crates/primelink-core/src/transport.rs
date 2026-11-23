//! Raw 64-byte HID report transport.

use crate::error::{Error, Result};
use std::collections::VecDeque;
use std::time::Duration;

pub const VID_HP: u16 = 0x03F0;
/// Product IDs seen in normal (HID) mode. The firmware changed PID at some point.
pub const PIDS_PRIME: [u16; 2] = [0x0441, 0x1541];
/// Size of one HID report, without the report-ID byte.
pub const REPORT_SIZE: usize = 64;

pub trait Transport: Send {
    /// Write one report (`data.len() <= REPORT_SIZE`). Padding to 64 bytes is done here.
    fn write_report(&mut self, data: &[u8]) -> Result<()>;
    /// Read one report. Returns `Ok(None)` on timeout.
    fn read_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
}

pub struct HidTransport {
    dev: hidapi::HidDevice,
}

impl HidTransport {
    pub fn new(dev: hidapi::HidDevice) -> Self {
        Self { dev }
    }
}

impl Transport for HidTransport {
    fn write_report(&mut self, data: &[u8]) -> Result<()> {
        assert!(data.len() <= REPORT_SIZE);
        // Unnumbered reports: hidapi wants a leading 0x00 report ID.
        let mut buf = [0u8; REPORT_SIZE + 1];
        buf[1..1 + data.len()].copy_from_slice(data);
        log::trace!("-> {}", hex(data));
        self.dev.write(&buf)?;
        Ok(())
    }

    fn read_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let mut buf = [0u8; REPORT_SIZE];
        let n = self.dev.read_timeout(&mut buf, timeout.as_millis().min(i32::MAX as u128) as i32)?;
        if n == 0 {
            return Ok(None);
        }
        log::trace!("<- {}", hex(&buf[..n]));
        Ok(Some(buf[..n].to_vec()))
    }
}

/// Test transport: records writes, replays canned reads.
#[derive(Default)]
pub struct MockTransport {
    pub written: Vec<Vec<u8>>,
    pub to_read: VecDeque<Vec<u8>>,
}

impl Transport for MockTransport {
    fn write_report(&mut self, data: &[u8]) -> Result<()> {
        self.written.push(data.to_vec());
        Ok(())
    }
    fn read_report(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>> {
        Ok(self.to_read.pop_front())
    }
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

pub(crate) fn timeout_err<T>(v: Option<T>) -> Result<T> {
    v.ok_or(Error::Timeout)
}
