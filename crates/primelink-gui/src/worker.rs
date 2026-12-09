//! Device worker: the only thread that touches USB. The GUI talks to it through channels.

use primelink_core::packet::Expect;
use primelink_core::transport::hex;
use primelink_core::{naming, Calculator, DeviceInfo, PrimeFile, ScreenshotFormat};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

pub enum Request {
    Info,
    Screenshot(ScreenshotFormat),
    List,
    /// Send files from disk, then read back to confirm.
    Push(Vec<PathBuf>),
    /// Send an object edited in the GUI, then read back to confirm.
    PushFile(PrimeFile),
    /// Send objects downloaded from the community view, then read back to confirm.
    PushObjects(Vec<PrimeFile>),
    Backup(PathBuf),
    /// Send every file of a backup folder (as written by Backup).
    Restore(PathBuf),
    SetTime,
    /// Text message shown on the calculator.
    Chat(String),
    /// Raw key code press.
    Key(u8),
    /// Debug: raw message bytes; `None` expects a reply with a size header.
    Raw { bytes: Vec<u8>, fixed: Option<usize> },
    /// Show the calculator as a folder (Linux). The worker hands the device to the mount.
    #[cfg(target_os = "linux")]
    Mount(PathBuf),
    #[cfg(target_os = "linux")]
    Unmount,
}

pub enum Event {
    Connected(DeviceInfo),
    Disconnected,
    Info(Vec<String>),
    Screenshot(Vec<u8>),
    Files(Vec<PrimeFile>),
    /// An object now on the calculator (after a send), to update the list without re-reading.
    Sent(PrimeFile),
    /// Objects read so far during a full read (list or backup).
    Progress(usize),
    /// A request finished successfully; shown as a notification.
    Done(String),
    /// Reply to a raw command (for the tools window).
    RawReply(String),
    /// Folder view state: `Some(dir)` mounted, `None` not mounted.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Mounted(Option<PathBuf>),
    Status(String),
    Error(String),
    Busy(bool),
}

pub fn spawn(rx: Receiver<Request>, tx: Sender<Event>, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let send = |e: Event| {
            let _ = tx.send(e);
            wake();
        };
        let mut calc: Option<(DeviceInfo, Calculator)> = None;
        // PRIMELINK_FAKE=1: simulated calculator, for trying the GUI without hardware.
        let fake = std::env::var_os("PRIMELINK_FAKE").is_some();
        let fake_info = DeviceInfo {
            path: "fake".into(),
            vid: 0,
            pid: 0,
            serial: None,
            product: Some("fake".into()),
        };
        // While the folder view is on, the mount owns the device.
        #[cfg(target_os = "linux")]
        let mut mount: Option<(PathBuf, fuser::BackgroundSession)> = None;
        #[cfg(not(target_os = "linux"))]
        let mount: Option<(PathBuf, ())> = None;
        // Last open error, so a persistent failure (e.g. missing udev rule) is reported once.
        let mut last_open_error: Option<String> = None;
        loop {
            // Hot-plug polling (paused while the folder view owns the device).
            if mount.is_none() {
                if fake {
                    if calc.is_none() {
                        let c = Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::new()));
                        calc = Some((fake_info.clone(), c));
                        send(Event::Connected(fake_info.clone()));
                    }
                } else {
                    let found = Calculator::find().unwrap_or_default();
                    match (&calc, found.first()) {
                        (None, Some(info)) => match Calculator::open(info) {
                            Ok(c) => {
                                last_open_error = None;
                                calc = Some((info.clone(), c));
                                send(Event::Connected(info.clone()));
                            }
                            Err(e) => {
                                let msg = e.to_string();
                                if last_open_error.as_ref() != Some(&msg) {
                                    send(Event::Error(msg.clone()));
                                    last_open_error = Some(msg);
                                }
                            }
                        },
                        (Some((cur, _)), first) if first.map(|f| &f.path) != Some(&cur.path) => {
                            calc = None;
                            send(Event::Disconnected);
                        }
                        _ => {}
                    }
                }
            }

            let req = match rx.recv_timeout(Duration::from_millis(1000)) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };

            #[cfg(target_os = "linux")]
            match req {
                Request::Unmount => {
                    if let Some((dir, session)) = mount.take() {
                        drop(session); // unmounts; the device is reopened by hot-plug polling
                        send(Event::Mounted(None));
                        send(Event::Done(format!("Folder view closed ({})", dir.display())));
                    }
                    continue;
                }
                Request::Mount(dir) => {
                    let Some((_, c)) = calc.take() else {
                        send(Event::Error("no calculator connected".into()));
                        continue;
                    };
                    send(Event::Busy(true));
                    let res = std::fs::create_dir_all(&dir)
                        .map_err(|e| e.to_string())
                        .and_then(|_| primelink_fs::PrimeFs::new(c).map_err(|e| e.to_string()))
                        .and_then(|fs| fs.spawn(&dir).map_err(|e| format!("mount failed (is fuse3 installed?): {e}")));
                    send(Event::Busy(false));
                    match res {
                        Ok(session) => {
                            mount = Some((dir.clone(), session));
                            send(Event::Mounted(Some(dir)));
                        }
                        // The device was consumed; hot-plug polling reopens it.
                        Err(e) => send(Event::Error(e)),
                    }
                    continue;
                }
                _ if mount.is_some() => {
                    send(Event::Error("The folder view is using the calculator. Close it first.".into()));
                    continue;
                }
                _ => {}
            }

            let Some((_, c)) = calc.as_mut() else {
                send(Event::Error("no calculator connected".into()));
                continue;
            };
            send(Event::Busy(true));
            if let Err(e) = handle(c, req, &send) {
                send(Event::Error(e.to_string()));
            }
            send(Event::Busy(false));
        }
    });
}

fn read_all(c: &mut Calculator, send: &dyn Fn(Event)) -> primelink_core::Result<Vec<PrimeFile>> {
    let previous = c.timeout;
    c.timeout = previous.max(Duration::from_secs(15));
    let mut n = 0;
    let r = c.backup(|f| {
        n += 1;
        send(Event::Progress(n));
        send(Event::Status(format!("Reading {}…", f.disk_name())));
    });
    c.timeout = previous;
    r
}

/// The calculator sends no confirmation after a file, so read everything back (about a
/// second) and check each sent object is there. Updates the GUI list as a side effect.
fn verify(c: &mut Calculator, sent: &[PrimeFile], send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    send(Event::Status("Checking the calculator…".into()));
    let on_calc = read_all(c, send)?;
    let missing: Vec<String> = sent
        .iter()
        .filter(|f| {
            !on_calc
                .iter()
                .any(|g| g.name == f.name && g.kind == f.kind && g.same_content(f))
        })
        .map(PrimeFile::disk_name)
        .collect();
    send(Event::Files(on_calc));
    if missing.is_empty() {
        Ok(())
    } else {
        Err(primelink_core::Error::Protocol(format!("not found on the calculator after sending: {}", missing.join(", "))))
    }
}

/// All files under a backup folder, skipping hidden files.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            walk(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

fn push_all(c: &mut Calculator, files: &[PrimeFile], send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    for (i, f) in files.iter().enumerate() {
        send(Event::Status(format!("Sending {} ({}/{})…", f.disk_name(), i + 1, files.len())));
        c.push(f).map_err(|e| {
            primelink_core::Error::File(format!(
                "{}: {e} ({i} of {} sent before this, the rest were skipped)",
                f.disk_name(),
                files.len()
            ))
        })?;
        send(Event::Sent(f.clone()));
    }
    verify(c, files, send)
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn handle(c: &mut Calculator, req: Request, send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    match req {
        Request::Info => send(Event::Info(c.info()?.strings)),
        Request::Screenshot(fmt) => send(Event::Screenshot(c.screenshot(fmt)?)),
        Request::List => {
            let files = read_all(c, send)?;
            send(Event::Status(format!("{} on the calculator", plural(files.len(), "object"))));
            send(Event::Files(files));
        }
        Request::Push(paths) => {
            // Load everything first so a bad file stops before anything is sent.
            let files = paths.iter().map(|p| PrimeFile::load(p)).collect::<Result<Vec<_>, _>>()?;
            push_all(c, &files, send)?;
            send(Event::Done(format!("Sent {}, checked on the calculator", plural(files.len(), "file"))));
        }
        Request::PushObjects(files) => {
            push_all(c, &files, send)?;
            send(Event::Done(format!("Sent {}, checked on the calculator", plural(files.len(), "object"))));
        }
        Request::PushFile(f) => {
            push_all(c, std::slice::from_ref(&f), send)?;
            send(Event::Done(format!("Sent {}, checked on the calculator", f.disk_name())));
        }
        Request::Backup(dir) => {
            let files = read_all(c, send)?;
            for f in &files {
                naming::save_tree(f, &dir)?;
            }
            send(Event::Done(format!("Backed up {} to {}", plural(files.len(), "object"), dir.display())));
            send(Event::Files(files));
        }
        Request::Restore(dir) => {
            let mut paths = Vec::new();
            walk(&dir, &mut paths)?;
            let (mut files, mut skipped) = (Vec::new(), Vec::new());
            for p in &paths {
                match PrimeFile::load(p) {
                    Ok(f) => files.push(f),
                    Err(_) => skipped.push(p.strip_prefix(&dir).unwrap_or(p).display().to_string()),
                }
            }
            if files.is_empty() {
                return Err(primelink_core::Error::File(format!("no calculator files found in {}", dir.display())));
            }
            push_all(c, &files, send)?;
            let mut msg = format!("Restored {}, checked on the calculator", plural(files.len(), "object"));
            if !skipped.is_empty() {
                msg.push_str(&format!(" ({} skipped: {})", skipped.len(), skipped.join(", ")));
            }
            send(Event::Done(msg));
        }
        Request::SetTime => {
            use chrono::{Datelike, Timelike};
            let n = chrono::Local::now();
            c.set_time(primelink_core::protocol::DateTime {
                year: n.year() as u16,
                month: n.month() as u8,
                day: n.day() as u8,
                hour: n.hour() as u8,
                minute: n.minute() as u8,
                second: n.second() as u8,
            })?;
            send(Event::Done(format!("Clock set to {}", n.format("%Y-%m-%d %H:%M:%S"))));
        }
        Request::Chat(text) => {
            c.send_chat(&text)?;
            send(Event::Done("Message sent".into()));
        }
        Request::Key(code) => {
            c.send_key(code)?;
            send(Event::Done(format!("Key {code} sent")));
        }
        Request::Raw { bytes, fixed } => {
            let expect = fixed.map_or(Expect::Header, Expect::Fixed);
            let line = match c.raw(&bytes, expect) {
                Ok(reply) => format!("-> {}\n<- {} bytes: {}", hex(&bytes), reply.len(), hex(&reply)),
                Err(e) => format!("-> {}\n<- {e}", hex(&bytes)),
            };
            send(Event::RawReply(line));
        }
        #[cfg(target_os = "linux")]
        Request::Mount(_) | Request::Unmount => unreachable!("handled by the worker loop"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// Send a request and collect events until the worker goes idle again.
    fn run(tx: &Sender<Request>, rx: &Receiver<Event>, req: Request) -> Vec<Event> {
        tx.send(req).unwrap();
        let mut out = Vec::new();
        let mut started = false;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(10)) {
            match ev {
                Event::Busy(true) => started = true,
                Event::Busy(false) if started => return out,
                Event::Error(e) if !started => panic!("error before start: {e}"),
                e => out.push(e),
            }
        }
        panic!("worker did not finish");
    }

    fn done(events: &[Event]) -> Option<&str> {
        events.iter().find_map(|e| if let Event::Done(s) = e { Some(s.as_str()) } else { None })
    }

    fn error(events: &[Event]) -> Option<&str> {
        events.iter().find_map(|e| if let Event::Error(s) = e { Some(s.as_str()) } else { None })
    }

    #[test]
    fn worker_flows_against_fake_calculator() {
        // SAFETY: only this test in this binary reads the variable; set before spawning.
        unsafe { std::env::set_var("PRIMELINK_FAKE", "1") };
        let (req_tx, req_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        spawn(req_rx, ev_tx, || {});
        assert!(matches!(ev_rx.recv_timeout(Duration::from_secs(5)).unwrap(), Event::Connected(_)));

        let tmp = std::env::temp_dir().join(format!("primelink-worker-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();

        // Send a file: confirmed by reading back, list refreshed.
        let prog = tmp.join("NEWONE.ppl");
        std::fs::write(&prog, "EXPORT NEWONE()\nBEGIN\nEND;\n").unwrap();
        let ev = run(&req_tx, &ev_rx, Request::Push(vec![prog]));
        assert!(done(&ev).is_some_and(|d| d.contains("checked")), "{:?}", done(&ev));
        assert!(ev.iter().any(|e| matches!(e, Event::Files(f) if f.iter().any(|f| f.name == "NEWONE"))));

        // Backup then restore that folder.
        let bk = tmp.join("bk");
        let ev = run(&req_tx, &ev_rx, Request::Backup(bk.clone()));
        assert!(done(&ev).is_some(), "{:?}", error(&ev));
        std::fs::write(bk.join("Programs/.hidden"), "x").unwrap(); // skipped (hidden)
        std::fs::write(bk.join("README.md"), "x").unwrap(); // skipped (not a calculator file)
        let ev = run(&req_tx, &ev_rx, Request::Restore(bk.clone()));
        let d = done(&ev).unwrap_or_else(|| panic!("{:?}", error(&ev)));
        assert!(d.contains("Restored") && d.contains("README.md"), "{d}");

        // Raw command: info reply comes back in the tools log.
        let ev = run(&req_tx, &ev_rx, Request::Raw { bytes: vec![0xfa], fixed: None });
        assert!(ev.iter().any(|e| matches!(e, Event::RawReply(l) if l.contains("114 bytes"))));

        // A bad file stops before anything is sent.
        let bad = tmp.join("bad.doc");
        std::fs::write(&bad, "x").unwrap();
        let ev = run(&req_tx, &ev_rx, Request::Push(vec![bad]));
        assert!(error(&ev).is_some());

        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
