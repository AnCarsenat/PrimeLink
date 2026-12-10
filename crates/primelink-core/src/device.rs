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
    /// Decoded fields (name, version, serial).
    pub fields: p::InfoFields,
    /// Human-readable lines; the first is a display name.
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
    /// Exclusive per-device lock, held while open (released on drop, or by the OS on a crash).
    _lock: Option<std::fs::File>,
}

/// Two programs reading the same HID device each get a copy of every reply, so they would
/// steal and corrupt each other's answers. Only one PrimeLink may use a calculator at a time.
fn lock_device(path: &str) -> Result<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let safe: String = path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("primelink-{safe}.lock")))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::InUse),
        Err(std::fs::TryLockError::Error(e)) => Err(Error::Io(e)),
    }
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
        let lock = lock_device(&info.path)?;
        let api = hidapi::HidApi::new()?;
        let path = std::ffi::CString::new(info.path.clone()).map_err(|e| Error::Open(e.to_string()))?;
        let dev = api.open_path(&path).map_err(|e| Error::Open(e.to_string()))?;
        let mut calc = Self::with_transport(Box::new(HidTransport::new(dev, info.pid)));
        calc._lock = Some(lock);
        // A previous program may have stopped reading in the middle of a reply (e.g. a full
        // read): the calculator delivers the rest to whoever opens it next. Discard it first.
        calc.stale = true;
        Ok(calc)
    }

    /// Open the first calculator found.
    pub fn open_first() -> Result<Self> {
        let devs = Self::find()?;
        let first = devs.first().ok_or(Error::NotFound)?;
        Self::open(first)
    }

    pub fn with_transport(t: Box<dyn Transport>) -> Self {
        Self { t, timeout: Duration::from_secs(8), stale: false, _lock: None }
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
        // The calculator sends a full read at about one object every 100 ms, so "quiet" must be
        // longer than that gap, or a cut-off stream would leak into the next reply.
        let start = std::time::Instant::now();
        let mut n = 0;
        while start.elapsed() < Duration::from_secs(15) && self.t.read_report(Duration::from_millis(300))?.is_some() {
            n += 1;
        }
        if n > 0 {
            log::info!("discarded {n} leftover reports from an earlier, interrupted exchange");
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
        Ok(CalcInfo { fields: p::decode_info(&raw), strings: p::info_strings(&raw), raw })
    }

    /// Returns an ordinary PNG (the calculator's RGB555 data is converted to RGB).
    pub fn screenshot(&mut self, fmt: ScreenshotFormat) -> Result<Vec<u8>> {
        self.send(&p::encode_screenshot(fmt))?;
        let msg = self.recv(Expect::Header)?;
        p::fix_screenshot_png(&p::decode_screenshot(msg, fmt)?)
    }

    /// Send one object. The calculator sends no reply on current firmware, so success is not
    /// known here: use [`Self::push_verified`] to check.
    pub fn push(&mut self, f: &PrimeFile) -> Result<()> {
        let msg = p::encode_send_file(f)?;
        log::debug!("send {} ({:?}): {} data bytes, message {} bytes", f.name, f.kind, f.data.len(), msg.len());
        self.send(&msg)?;
        // libhpcalcs expected a short status; a real G1-era Prime on recent firmware sends
        // none. Wait briefly in case some firmware does, without stalling for the full timeout.
        let old = self.timeout;
        self.timeout = Duration::from_millis(400);
        let r = self.recv(Expect::Fixed(1));
        self.timeout = old;
        match r {
            Ok(r) => log::debug!("push status: {r:02x?}"),
            Err(Error::Timeout) => {
                self.stale = false; // nothing was in flight
                log::debug!("no status after push (normal on current firmware)");
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// Send one object, then read the calculator back and check it is there with the same
    /// content. A full read takes about a second.
    pub fn push_verified(&mut self, f: &PrimeFile) -> Result<()> {
        self.push(f)?;
        let all = self.backup(|_| {})?;
        match all.iter().find(|g| g.name == f.name && g.kind == f.kind) {
            Some(g) if g.same_content(f) => Ok(()),
            Some(_) => Err(Error::Protocol(format!("'{}' is on the calculator but its content differs", f.name))),
            None => Err(Error::Protocol(format!("'{}' was not found on the calculator after sending", f.name))),
        }
    }

    /// Receive one object. The single-file request (`F8`) gets no answer on current firmware,
    /// so this reads everything (about a second) and picks the object.
    pub fn pull(&mut self, kind: FileType, name: &str) -> Result<PrimeFile> {
        self.backup(|_| {})?
            .into_iter()
            .find(|f| f.name == name && f.kind == kind)
            .ok_or_else(|| Error::File(format!("no {} named '{name}' on the calculator", kind.label().to_lowercase())))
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
                    log::debug!("received {} ({:?}, {} bytes, crc {})", f.name, f.kind, f.data.len(), if f.crc_ok { "ok" } else { "BAD" });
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
    fn device_lock_is_exclusive() {
        let path = format!("/dev/test-primelink-{}", std::process::id());
        let first = lock_device(&path).unwrap();
        assert!(matches!(lock_device(&path), Err(Error::InUse)));
        drop(first);
        lock_device(&path).unwrap();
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
        // Text arrives NUL-terminated (see protocol::encode_send_file).
        let summary = |v: &[PrimeFile]| v.iter().map(|f| (f.name.clone(), f.kind, f.text())).collect::<Vec<_>>();
        assert_eq!(summary(&got), summary(&files));
        assert_eq!(mock.lock().unwrap().written, vec![vec![0u8, 0xF9]]);
    }
}
