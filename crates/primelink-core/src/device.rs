//! High-level API used by the CLI and GUI.

use crate::error::{Error, Result};
use crate::files::{FileType, PrimeFile};
use crate::packet::{recv_message, send_message, Expect};
use crate::protocol::{self as p, DateTime, ScreenshotFormat};
use crate::transport::{HidTransport, Transport, PIDS_PRIME, VID_HP};
use std::time::Duration;

/// A calculator found on USB (not opened yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    pub product: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CalcInfo {
    /// Raw reply, kept because the layout is not fully decoded yet.
    pub raw: Vec<u8>,
    /// Readable strings found in the reply (name, firmware version, serial...).
    pub strings: Vec<String>,
}

pub struct Calculator {
    t: Box<dyn Transport>,
    /// Screenshots and backups can take several seconds before the first report.
    pub timeout: Duration,
    /// A previous exchange ended early (error, timeout), so reports from its reply may still
    /// arrive. They are drained before the next command, otherwise they would be read as the
    /// next reply (wrong data or "out of sequence" errors).
    stale: bool,
}

impl Calculator {
    pub fn find() -> Result<Vec<DeviceInfo>> {
        let api = hidapi::HidApi::new()?;
        let mut out: Vec<DeviceInfo> = api
            .device_list()
            .filter(|d| d.vendor_id() == VID_HP && PIDS_PRIME.contains(&d.product_id()))
            .map(|d| DeviceInfo {
                path: d.path().to_string_lossy().into_owned(),
                vid: d.vendor_id(),
                pid: d.product_id(),
                serial: d.serial_number().map(str::to_owned),
                product: d.product_string().map(str::to_owned),
            })
            .collect();
        out.dedup_by(|a, b| a.path == b.path);
        Ok(out)
    }

    pub fn open(info: &DeviceInfo) -> Result<Self> {
        let api = hidapi::HidApi::new()?;
        let path = std::ffi::CString::new(info.path.clone()).map_err(|e| Error::Open(e.to_string()))?;
        let dev = api.open_path(&path).map_err(|e| Error::Open(e.to_string()))?;
        Ok(Self::with_transport(Box::new(HidTransport::new(dev))))
    }

    /// Open the first calculator found.
    pub fn open_first() -> Result<Self> {
        let devs = Self::find()?;
        let first = devs.first().ok_or(Error::NotFound)?;
        Self::open(first)
    }

    pub fn with_transport(t: Box<dyn Transport>) -> Self {
        Self { t, timeout: Duration::from_secs(8), stale: false }
    }

    fn send(&mut self, msg: &[u8]) -> Result<()> {
        if self.stale {
            self.drain()?;
        }
        send_message(self.t.as_mut(), msg)
    }

    fn recv(&mut self, expect: Expect) -> Result<Vec<u8>> {
        let r = recv_message(self.t.as_mut(), expect, self.timeout);
        if r.is_err() {
            self.stale = true;
        }
        r
    }

    /// Discard reports left over from an interrupted reply.
    fn drain(&mut self) -> Result<()> {
        let mut n = 0;
        while n < 100_000 && self.t.read_report(Duration::from_millis(50))?.is_some() {
            n += 1;
        }
        if n > 0 {
            log::debug!("drained {n} stale reports");
        }
        self.stale = false;
        Ok(())
    }

    pub fn check_ready(&mut self) -> Result<Vec<u8>> {
        self.send(&p::encode_simple(p::CMD_CHECK_READY))?;
        self.recv(Expect::Fixed(1))
    }

    pub fn info(&mut self) -> Result<CalcInfo> {
        self.send(&p::encode_simple(p::CMD_GET_INFO))?;
        let raw = self.recv(Expect::Header)?;
        Ok(CalcInfo { strings: p::info_strings(&raw), raw })
    }

    /// Returns PNG bytes.
    pub fn screenshot(&mut self, fmt: ScreenshotFormat) -> Result<Vec<u8>> {
        self.send(&p::encode_screenshot(fmt))?;
        let msg = self.recv(Expect::Header)?;
        p::decode_screenshot(msg, fmt)
    }

    pub fn push(&mut self, f: &PrimeFile) -> Result<()> {
        let msg = p::encode_send_file(f)?;
        self.send(&msg)?;
        // The calc answers with a short status; libhpcalcs only drains it.
        match self.recv(Expect::Fixed(1)) {
            Ok(r) => log::debug!("push status: {r:02x?}"),
            Err(Error::Timeout) => log::warn!("no status after push (may still have succeeded)"), // marked stale
            Err(e) => return Err(e),
        }
        Ok(())
    }

    pub fn pull(&mut self, kind: FileType, name: &str) -> Result<PrimeFile> {
        self.send(&p::encode_request_file(kind, name)?)?;
        let msg = self.recv(Expect::Header)?;
        p::decode_file(msg)?.ok_or_else(|| Error::Protocol(format!("calculator sent no file for '{name}'")))
    }

    /// Receive every object on the calculator. Also used to list contents, since no
    /// dedicated directory command has been decoded yet.
    pub fn backup(&mut self, mut progress: impl FnMut(&PrimeFile)) -> Result<Vec<PrimeFile>> {
        self.send(&p::encode_simple(p::CMD_BACKUP))?;
        let mut files = Vec::new();
        loop {
            let msg = match self.recv(Expect::Header) {
                Ok(m) => m,
                // No explicit end marker seen on some firmware: a quiet line after at least
                // one file means the transfer is over.
                Err(Error::Timeout) if !files.is_empty() => break, // `recv` marked the line stale
                Err(e) => return Err(e),
            };
            match p::decode_file(msg)? {
                Some(f) => {
                    progress(&f);
                    files.push(f);
                }
                None => break,
            }
        }
        Ok(files)
    }

    pub fn set_time(&mut self, t: DateTime) -> Result<()> {
        self.send(&p::encode_set_time(t))
    }

    pub fn send_key(&mut self, code: u8) -> Result<()> {
        self.send(&p::encode_key(code))
    }

    pub fn send_chat(&mut self, text: &str) -> Result<()> {
        self.send(&p::encode_chat(text))
    }

    /// Debug: send raw bytes as a message and return the reassembled reply.
    pub fn raw(&mut self, msg: &[u8], expect: Expect) -> Result<Vec<u8>> {
        self.send(msg)?;
        self.recv(expect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockTransport;
    use std::sync::{Arc, Mutex};

    /// Mock that loops sent file messages back as replies (fake calculator storage).
    struct Shared(Arc<Mutex<MockTransport>>);
    impl Transport for Shared {
        fn write_report(&mut self, d: &[u8]) -> Result<()> {
            self.0.lock().unwrap().write_report(d)
        }
        fn read_report(&mut self, t: Duration) -> Result<Option<Vec<u8>>> {
            self.0.lock().unwrap().read_report(t)
        }
    }

    fn reports(msg: &[u8]) -> Vec<Vec<u8>> {
        msg.chunks(63)
            .enumerate()
            .map(|(i, c)| {
                let mut r = vec![i as u8];
                r.extend_from_slice(c);
                r
            })
            .collect()
    }

    #[test]
    fn stale_reports_are_drained_after_error() {
        let mock = Arc::new(Mutex::new(MockTransport::default()));
        // A reply that breaks off (out of sequence), followed by leftovers of the same reply.
        mock.lock().unwrap().to_read.extend([vec![0x05, 0xAA], vec![0x06, 0xBB], vec![0x07, 0xCC]]);
        let mut calc = Calculator::with_transport(Box::new(Shared(mock.clone())));
        assert!(calc.check_ready().is_err());
        // Next command must not read the leftovers: they are drained first.
        calc.send_key(1).unwrap();
        assert!(mock.lock().unwrap().to_read.is_empty());
    }

    #[test]
    fn backup_lists_files() {
        let mock = Arc::new(Mutex::new(MockTransport::default()));
        let files = vec![
            PrimeFile::from_text("PROG1", FileType::Program, &"x".repeat(300)),
            PrimeFile::from_text("Note", FileType::Note, "hi"),
        ];
        {
            let mut m = mock.lock().unwrap();
            for f in &files {
                m.to_read.extend(reports(&p::encode_send_file(f).unwrap()));
            }
            m.to_read.extend(reports(&[0xF9, 0x01, 0, 0, 0, 0]));
        }
        let mut calc = Calculator::with_transport(Box::new(Shared(mock.clone())));
        let got = calc.backup(|_| {}).unwrap();
        assert_eq!(got, files);
        assert_eq!(mock.lock().unwrap().written, vec![vec![0u8, 0xF9]]);
    }
}
