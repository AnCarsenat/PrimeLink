//! Raw HID report transport. Report size depends on the model: 64 bytes on the original Prime
//! (full-speed USB), 1024 bytes on the G2 (high-speed USB), read from the report descriptor.

use crate::error::{Error, Result};
use std::collections::VecDeque;
use std::time::Duration;

pub const VID_HP: u16 = 0x03F0;
/// Product IDs seen in normal (HID) mode: `0441` and `1541` on the original Prime (the
/// firmware changed it at some point), `2441` on the G2.
pub const PIDS_PRIME: [u16; 3] = [0x0441, 0x1541, 0x2441];
/// Report size of the original Prime, without the report-ID byte.
pub const REPORT_SIZE: usize = 64;
/// Report size of the G2.
pub const REPORT_SIZE_G2: usize = 1024;

pub trait Transport: Send {
    /// Size of one report in bytes (without report ID). Messages are split to this size.
    fn report_size(&self) -> usize {
        REPORT_SIZE
    }
    /// Write one report (`data.len() <= report_size()`). Padding is done here.
    fn write_report(&mut self, data: &[u8]) -> Result<()>;
    /// Read one report. Returns `Ok(None)` on timeout.
    fn read_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
}

pub struct HidTransport {
    dev: hidapi::HidDevice,
    report_size: usize,
}

impl HidTransport {
    /// `pid` is the fallback when the report descriptor can't be read.
    pub fn new(dev: hidapi::HidDevice, pid: u16) -> Self {
        let mut desc = [0u8; 4096];
        let from_desc = dev.get_report_descriptor(&mut desc).ok().and_then(|n| input_report_size(&desc[..n]));
        let report_size = from_desc.unwrap_or(if pid == 0x2441 { REPORT_SIZE_G2 } else { REPORT_SIZE });
        log::debug!("report size {report_size} (from descriptor: {from_desc:?})");
        Self { dev, report_size }
    }
}

/// Size in bytes of the first input report in a HID report descriptor (unnumbered reports).
/// Prime G2: `75 08 96 00 04 81 02` = 8 bits x 1024 = 1024 bytes.
pub fn input_report_size(desc: &[u8]) -> Option<usize> {
    let (mut size_bits, mut count) = (0u32, 0u32);
    let mut i = 0;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // Long item: skip.
            i += 3 + *desc.get(i + 1)? as usize;
            continue;
        }
        let len = match prefix & 0x03 {
            3 => 4,
            n => n as usize,
        };
        let data = desc.get(i + 1..i + 1 + len)?;
        let value = data.iter().rev().fold(0u32, |v, &b| (v << 8) | b as u32);
        match prefix & 0xFC {
            0x74 => size_bits = value, // Report Size
            0x94 => count = value,     // Report Count
            0x80 => {
                // Input
                let bytes = (size_bits * count / 8) as usize;
                return (bytes > 0).then_some(bytes);
            }
            _ => {}
        }
        i += 1 + len;
    }
    None
}

impl Transport for HidTransport {
    fn report_size(&self) -> usize {
        self.report_size
    }

    fn write_report(&mut self, data: &[u8]) -> Result<()> {
        assert!(data.len() <= self.report_size);
        // Unnumbered reports: hidapi wants a leading 0x00 report ID.
        let mut buf = vec![0u8; self.report_size + 1];
        buf[1..1 + data.len()].copy_from_slice(data);
        log::trace!("-> {}", hex(data));
        self.dev.write(&buf)?;
        Ok(())
    }

    fn read_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let mut buf = vec![0u8; self.report_size];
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
    /// 0 means the default (64).
    pub report_size: usize,
}

impl Transport for MockTransport {
    fn report_size(&self) -> usize {
        if self.report_size == 0 { REPORT_SIZE } else { self.report_size }
    }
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

#[cfg(test)]
mod tests {
    use super::input_report_size;

    #[test]
    fn report_size_from_descriptors() {
        // Prime G2 (03f0:2441), read from a real device.
        let g2 = [
            0x05, 0x81, 0x09, 0x82, 0xa1, 0x01, 0x09, 0x83, 0x09, 0x84, 0x15, 0x80, 0x25, 0x7f, 0x75, 0x08, 0x96,
            0x00, 0x04, 0x81, 0x02, 0x09, 0x84, 0x15, 0x80, 0x25, 0x7f, 0x75, 0x08, 0x96, 0x00, 0x04, 0x91, 0x02,
            0xc0,
        ];
        assert_eq!(input_report_size(&g2), Some(1024));
        // Typical 64-byte vendor HID descriptor (one-byte Report Count).
        let small = [0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x75, 0x08, 0x95, 0x40, 0x81, 0x02, 0xc0];
        assert_eq!(input_report_size(&small), Some(64));
        assert_eq!(input_report_size(&[]), None);
        assert_eq!(input_report_size(&[0x75]), None); // truncated
    }
}
