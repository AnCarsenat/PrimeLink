//! FUSE view of the calculator (Linux).
//!
//! ```text
//! <mountpoint>/
//! ├── info.txt          read-only, from the info command
//! ├── screenshot.png    read-only, refreshed every time it is opened
//! ├── Programs/  NAME.ppl (source, UTF-8) · NAME (compiled, raw)
//! ├── Notes/     NAME.txt (UTF-8)
//! ├── Apps/  Variables/  System/
//! ```
//! File naming and conversion rules: see [`view`].
//!
//! Contents are read once at mount with the backup command (no directory command is known),
//! so sizes are exact. Files are sent to the calculator when closed.
//!
//! Files whose name does not map to a calculator object (editor temp files, wrong folder)
//! live only in memory ("scratch"). Renaming a scratch file onto a valid name sends it, which
//! is how most editors save. Scratch files can be deleted; objects on the calculator cannot
//! (delete command not decoded yet).
#![cfg(target_os = "linux")]

/// Naming rules live in core so the CLI and GUI use the same ones.
pub use primelink_core::naming as view;

use fuser::{
    Errno, FileAttr, FileHandle, FileType as FuseType, Filesystem, FopenFlags, Generation, INodeNo, LockOwner,
    OpenFlags, RenameFlags, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen,
    ReplyWrite, Request, WriteFlags,
};
use primelink_core::{Calculator, ScreenshotFormat};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use view::DIRS;

const TTL: Duration = Duration::from_secs(1);
const INO_INFO: u64 = 2;
const INO_SHOT: u64 = 3;
const INO_DIR0: u64 = 10;
const INO_FILE0: u64 = 1000;
/// Largest file accepted. Calculator objects are far smaller; this stops a stray seek+write
/// or truncate from allocating gigabytes in memory.
const MAX_FILE: u64 = 32 * 1024 * 1024;

struct Entry {
    dir: usize,
    name: String,
    /// File bytes as shown (UTF-8 for text objects).
    data: Vec<u8>,
    dirty: bool,
    /// Exists on the calculator (so it cannot be deleted from here).
    on_calc: bool,
}

struct State {
    calc: Calculator,
    entries: Vec<Option<Entry>>,
    info: Vec<u8>,
    screenshot: Vec<u8>,
    uid: u32,
    gid: u32,
    mounted_at: SystemTime,
}

pub struct PrimeFs {
    st: Mutex<State>,
}

impl PrimeFs {
    /// Reads the calculator contents (can take a while) and builds the tree.
    pub fn new(mut calc: Calculator) -> primelink_core::Result<Self> {
        let info = calc
            .info()
            .map(|i| i.strings.join("\n") + "\n")
            .unwrap_or_else(|e| format!("info unavailable: {e}\n"));
        let screenshot = calc.screenshot(ScreenshotFormat::default()).unwrap_or_default();
        let old = calc.timeout;
        calc.timeout = old.max(Duration::from_secs(15));
        let files = calc.backup(|f| log::info!("read {}", f.name));
        calc.timeout = old;
        let entries = files?
            .iter()
            .map(|f| {
                let (dir, name, data) = view::to_file(f);
                Some(Entry { dir, name, data, dirty: false, on_calc: true })
            })
            .collect();
        // SAFETY: getuid/getgid have no preconditions.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Ok(Self {
            st: Mutex::new(State {
                calc,
                entries,
                info: info.into_bytes(),
                screenshot,
                uid,
                gid,
                mounted_at: SystemTime::now(),
            }),
        })
    }

    /// Mount in the background. Unmounts when the returned session is dropped.
    pub fn spawn(self, mountpoint: &Path) -> std::io::Result<fuser::BackgroundSession> {
        let mut cfg = fuser::Config::default();
        cfg.mount_options = vec![
            fuser::MountOption::FSName("primelink".into()),
            fuser::MountOption::Subtype("primelink".into()),
            fuser::MountOption::NoExec,
            fuser::MountOption::NoAtime,
        ];
        fuser::spawn_mount(self, mountpoint, &cfg)
    }
}

fn dir_index(ino: u64) -> Option<usize> {
    let d = ino.checked_sub(INO_DIR0)? as usize;
    (d < DIRS.len()).then_some(d)
}

impl State {
    fn attr(&self, ino: u64) -> Option<FileAttr> {
        let (kind, size, perm) = match ino {
            1 => (FuseType::Directory, 0, 0o755),
            INO_INFO => (FuseType::RegularFile, self.info.len() as u64, 0o444),
            INO_SHOT => (FuseType::RegularFile, self.screenshot.len() as u64, 0o444),
            d if dir_index(d).is_some() => (FuseType::Directory, 0, 0o755),
            f if f >= INO_FILE0 => (FuseType::RegularFile, self.entry(f)?.data.len() as u64, 0o644),
            _ => return None,
        };
        let t = self.mounted_at;
        Some(FileAttr {
            ino: INodeNo(ino),
            size,
            blocks: size.div_ceil(512),
            atime: t,
            mtime: t,
            ctime: t,
            crtime: t,
            kind,
            perm,
            nlink: if kind == FuseType::Directory { 2 } else { 1 },
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        })
    }

    fn find(&self, dir: usize, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.as_ref().is_some_and(|e| e.dir == dir && e.name == name))
    }

    fn lookup(&self, parent: u64, name: &str) -> Option<u64> {
        if parent == 1 {
            return match name {
                "info.txt" => Some(INO_INFO),
                "screenshot.png" => Some(INO_SHOT),
                _ => DIRS.iter().position(|d| *d == name).map(|i| INO_DIR0 + i as u64),
            };
        }
        self.find(dir_index(parent)?, name).map(|i| INO_FILE0 + i as u64)
    }

    fn entry(&self, ino: u64) -> Option<&Entry> {
        self.entries.get(ino.checked_sub(INO_FILE0)? as usize)?.as_ref()
    }

    fn entry_mut(&mut self, ino: u64) -> Option<&mut Entry> {
        self.entries.get_mut(ino.checked_sub(INO_FILE0)? as usize)?.as_mut()
    }

    fn data(&self, ino: u64) -> Option<&[u8]> {
        match ino {
            INO_INFO => Some(&self.info),
            INO_SHOT => Some(&self.screenshot),
            f => self.entry(f).map(|e| e.data.as_slice()),
        }
    }

    /// Send the file if it changed and maps to a calculator object.
    fn push_if_dirty(&mut self, idx: usize) -> Result<(), Errno> {
        let Some(e) = self.entries.get_mut(idx).and_then(Option::as_mut) else { return Ok(()) };
        if !e.dirty {
            return Ok(());
        }
        let Some(file) = view::from_file(e.dir, &e.name, &e.data) else {
            if !e.data.is_empty() && !view::is_scratch_name(&e.name) && view::may_create(e.dir, &e.name) {
                // A real name whose content can't be converted (e.g. a .ppl that isn't UTF-8):
                // report it instead of silently keeping it local.
                log::error!("not sent: {} is not valid UTF-8 text", e.name);
                return Err(Errno::EINVAL);
            }
            return Ok(()); // scratch file, stays local
        };
        let name = e.name.clone();
        // Stays dirty if sending fails, so the next flush/close/fsync retries.
        self.calc.push(&file).map_err(|err| {
            log::error!("sending {name} failed: {err}");
            Errno::EIO
        })?;
        log::info!("sent {name}");
        if let Some(e) = self.entries[idx].as_mut() {
            e.dirty = false;
            e.on_calc = true;
        }
        Ok(())
    }

    fn push_ino(&mut self, ino: u64) -> Result<(), Errno> {
        match ino.checked_sub(INO_FILE0) {
            Some(i) => self.push_if_dirty(i as usize),
            None => Ok(()),
        }
    }
}

impl Filesystem for PrimeFs {
    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let st = self.st.lock().unwrap();
        match name.to_str().and_then(|n| st.lookup(parent.0, n)).and_then(|i| st.attr(i)) {
            Some(a) => reply.entry(&TTL, &a, Generation(0)),
            None => reply.error(Errno::ENOENT),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        match self.st.lock().unwrap().attr(ino.0) {
            Some(a) => reply.attr(&TTL, &a),
            None => reply.error(Errno::ENOENT),
        }
    }

    fn setattr(
        &self,
        _req: &Request,
        ino: INodeNo,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<fuser::TimeOrNow>,
        _mtime: Option<fuser::TimeOrNow>,
        _ctime: Option<SystemTime>,
        _fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<fuser::BsdFileFlags>,
        reply: ReplyAttr,
    ) {
        let mut st = self.st.lock().unwrap();
        if let Some(size) = size {
            if size > MAX_FILE {
                return reply.error(Errno::EFBIG);
            }
            match st.entry_mut(ino.0) {
                Some(e) => {
                    e.data.resize(size as usize, 0);
                    e.dirty = true;
                }
                None => return reply.error(Errno::EACCES),
            }
        }
        match st.attr(ino.0) {
            Some(a) => reply.attr(&TTL, &a),
            None => reply.error(Errno::ENOENT),
        }
    }

    fn open(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        if ino.0 == INO_SHOT {
            let mut st = self.st.lock().unwrap();
            match st.calc.screenshot(ScreenshotFormat::default()) {
                Ok(png) => st.screenshot = png,
                Err(e) => log::warn!("screenshot refresh failed: {e}"),
            }
            // Size changes between opens: bypass the page cache.
            return reply.opened(FileHandle(0), FopenFlags::FOPEN_DIRECT_IO);
        }
        reply.opened(FileHandle(0), FopenFlags::empty());
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let st = self.st.lock().unwrap();
        match st.data(ino.0) {
            Some(d) => {
                let start = (offset as usize).min(d.len());
                let end = (start + size as usize).min(d.len());
                reply.data(&d[start..end]);
            }
            None => reply.error(Errno::ENOENT),
        }
    }

    fn write(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let mut st = self.st.lock().unwrap();
        let Some(e) = st.entry_mut(ino.0) else { return reply.error(Errno::EACCES) };
        if offset.saturating_add(data.len() as u64) > MAX_FILE {
            return reply.error(Errno::EFBIG);
        }
        let off = offset as usize;
        if e.data.len() < off + data.len() {
            e.data.resize(off + data.len(), 0);
        }
        e.data[off..off + data.len()].copy_from_slice(data);
        e.dirty = true;
        reply.written(data.len() as u32);
    }

    fn create(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _flags: i32,
        reply: ReplyCreate,
    ) {
        let Some(name) = name.to_str() else { return reply.error(Errno::EINVAL) };
        let Some(dir) = dir_index(parent.0) else { return reply.error(Errno::EACCES) };
        if !view::may_create(dir, name) {
            log::warn!("refused {}/{name}: programs go in Programs/ as .ppl, notes in Notes/ as .txt", DIRS[dir]);
            return reply.error(Errno::EINVAL);
        }
        let mut st = self.st.lock().unwrap();
        let entry = Entry { dir, name: name.to_string(), data: Vec::new(), dirty: true, on_calc: false };
        let idx = match st.find(dir, name) {
            Some(i) => {
                let on_calc = st.entries[i].as_ref().is_some_and(|e| e.on_calc);
                st.entries[i] = Some(Entry { on_calc, ..entry });
                i
            }
            None => {
                st.entries.push(Some(entry));
                st.entries.len() - 1
            }
        };
        let attr = st.attr(INO_FILE0 + idx as u64).expect("just inserted");
        reply.created(&TTL, &attr, Generation(0), FileHandle(0), FopenFlags::empty());
    }

    fn flush(&self, _req: &Request, ino: INodeNo, _fh: FileHandle, _lo: LockOwner, reply: ReplyEmpty) {
        // flush runs on every close(), including the extra close a shell does right after
        // creating a file (`echo x > f` opens, dups, closes): the buffer is still empty then.
        // Sending it would put an empty object on the calculator, overwriting the real one.
        // Empty buffers are sent on the final close (release) instead, which also covers a
        // deliberate truncation.
        let mut st = self.st.lock().unwrap();
        if st.entry(ino.0).is_some_and(|e| e.data.is_empty()) {
            return reply.ok();
        }
        match st.push_ino(ino.0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn release(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        _flags: OpenFlags,
        _lo: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        match self.st.lock().unwrap().push_ino(ino.0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn fsync(&self, _req: &Request, ino: INodeNo, _fh: FileHandle, _datasync: bool, reply: ReplyEmpty) {
        match self.st.lock().unwrap().push_ino(ino.0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn unlink(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let mut st = self.st.lock().unwrap();
        let Some(idx) = name.to_str().zip(dir_index(parent.0)).and_then(|(n, d)| st.find(d, n)) else {
            return reply.error(Errno::ENOENT);
        };
        if st.entries[idx].as_ref().is_some_and(|e| e.on_calc) {
            return reply.error(Errno::EPERM); // delete command not decoded yet
        }
        st.entries[idx] = None;
        reply.ok();
    }

    fn rename(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        reply: ReplyEmpty,
    ) {
        if flags.contains(RenameFlags::RENAME_EXCHANGE) || flags.contains(RenameFlags::RENAME_WHITEOUT) {
            return reply.error(Errno::EINVAL);
        }
        let mut st = self.st.lock().unwrap();
        let (Some(name), Some(newname)) = (name.to_str(), newname.to_str()) else { return reply.error(Errno::EINVAL) };
        let (Some(dir), Some(newdir)) = (dir_index(parent.0), dir_index(newparent.0)) else {
            return reply.error(Errno::EACCES);
        };
        let Some(src) = st.find(dir, name) else { return reply.error(Errno::ENOENT) };
        if st.entries[src].as_ref().is_some_and(|e| e.on_calc) {
            // Renaming would need deleting the old object on the calculator.
            return reply.error(Errno::EPERM);
        }
        if flags.contains(RenameFlags::RENAME_NOREPLACE) && st.find(newdir, newname).is_some_and(|d| d != src) {
            return reply.error(Errno::EEXIST);
        }
        let mut moved = st.entries[src].take().expect("found above");
        moved.dir = newdir;
        moved.name = newname.to_string();
        moved.dirty = true;
        // Replacing a file (editor "safe save"). The kernel keeps the source inode under the new
        // name, so the data stays in the source slot and the target slot is dropped.
        if let Some(dst) = st.find(newdir, newname) {
            moved.on_calc = st.entries[dst].as_ref().is_some_and(|e| e.on_calc);
            st.entries[dst] = None;
        }
        st.entries[src] = Some(moved);
        let idx = src;
        match st.push_if_dirty(idx) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    // No extended attributes. ENOSYS makes the kernel stop asking; answering here only avoids
    // fuser's "not implemented" log lines.
    fn getxattr(&self, _req: &Request, _ino: INodeNo, _name: &OsStr, _size: u32, reply: fuser::ReplyXattr) {
        reply.error(Errno::ENOSYS);
    }

    fn listxattr(&self, _req: &Request, _ino: INodeNo, _size: u32, reply: fuser::ReplyXattr) {
        reply.error(Errno::ENOSYS);
    }

    fn readdir(&self, _req: &Request, ino: INodeNo, _fh: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let st = self.st.lock().unwrap();
        let mut list: Vec<(u64, FuseType, String)> =
            vec![(ino.0, FuseType::Directory, ".".into()), (1, FuseType::Directory, "..".into())];
        match ino.0 {
            1 => {
                list.push((INO_INFO, FuseType::RegularFile, "info.txt".into()));
                list.push((INO_SHOT, FuseType::RegularFile, "screenshot.png".into()));
                for (i, d) in DIRS.iter().enumerate() {
                    list.push((INO_DIR0 + i as u64, FuseType::Directory, (*d).into()));
                }
            }
            d if dir_index(d).is_some() => {
                let dir = dir_index(d).unwrap();
                for (i, e) in st.entries.iter().enumerate() {
                    if let Some(e) = e.as_ref().filter(|e| e.dir == dir) {
                        list.push((INO_FILE0 + i as u64, FuseType::RegularFile, e.name.clone()));
                    }
                }
            }
            _ => return reply.error(Errno::ENOTDIR),
        }
        for (i, (ino, kind, name)) in list.into_iter().enumerate().skip(offset as usize) {
            if reply.add(INodeNo(ino), (i + 1) as u64, kind, name) {
                break;
            }
        }
        reply.ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primelink_core::transport::Transport;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// Transport that fails writes while `broken` is set, otherwise acts like a calculator
    /// that acknowledges every message.
    struct Flaky(Arc<AtomicBool>, std::collections::VecDeque<Vec<u8>>);
    impl Transport for Flaky {
        fn write_report(&mut self, _d: &[u8]) -> primelink_core::Result<()> {
            if self.0.load(Ordering::SeqCst) {
                return Err(primelink_core::Error::Usb("cable pulled".into()));
            }
            self.1.push_back(vec![0, 0x01]);
            Ok(())
        }
        fn read_report(&mut self, _t: Duration) -> primelink_core::Result<Option<Vec<u8>>> {
            Ok(self.1.pop_front())
        }
    }

    fn state(broken: Arc<AtomicBool>) -> State {
        State {
            calc: Calculator::with_transport(Box::new(Flaky(broken, Default::default()))),
            entries: Vec::new(),
            info: Vec::new(),
            screenshot: Vec::new(),
            uid: 0,
            gid: 0,
            mounted_at: SystemTime::now(),
        }
    }

    fn entry(name: &str, data: &[u8]) -> Option<Entry> {
        Some(Entry { dir: view::PROGRAMS, name: name.into(), data: data.to_vec(), dirty: true, on_calc: false })
    }

    #[test]
    fn failed_send_is_retried() {
        let broken = Arc::new(AtomicBool::new(true));
        let mut st = state(broken.clone());
        st.entries.push(entry("P.ppl", b"EXPORT P()\nBEGIN\nEND;"));
        assert_eq!(st.push_if_dirty(0), Err(Errno::EIO));
        assert!(st.entries[0].as_ref().unwrap().dirty, "must stay dirty after a failed send");
        broken.store(false, Ordering::SeqCst);
        assert_eq!(st.push_if_dirty(0), Ok(()));
        let e = st.entries[0].as_ref().unwrap();
        assert!(!e.dirty && e.on_calc);
    }

    #[test]
    fn invalid_utf8_program_is_reported() {
        let mut st = state(Arc::new(AtomicBool::new(false)));
        st.entries.push(entry("P.ppl", &[0xFF, 0xFE, 0x41]));
        st.entries.push(entry(".P.ppl.swp", &[0xFF])); // scratch: silently local
        assert_eq!(st.push_if_dirty(0), Err(Errno::EINVAL));
        assert_eq!(st.push_if_dirty(1), Ok(()));
    }
}
