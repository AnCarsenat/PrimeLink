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
    /// Copy everything from the current calculator to another connected one, then check it.
    CloneTo(DeviceInfo),
    /// Send objects to every connected calculator (the kit's "Send to class", over USB).
    PushToAll(Vec<PrimeFile>),
    /// Show the calculator as a folder (Linux). The worker hands the device to the mount.
    #[cfg(target_os = "linux")]
    Mount(PathBuf),
    #[cfg(target_os = "linux")]
    Unmount,
}

pub enum Event {
    Connected(DeviceInfo),
    /// All calculators currently plugged in (for clone).
    Devices(Vec<DeviceInfo>),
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
        // Second fake calculator (PRIMELINK_FAKE=2), a clone target for testing.
        let fake2_info = DeviceInfo { path: "fake2".into(), product: Some("fake 2".into()), ..fake_info.clone() };
        let fake_count = std::env::var("PRIMELINK_FAKE").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1);
        let mut devices: Vec<DeviceInfo> = Vec::new();
        // Last open error, so a persistent failure (e.g. missing udev rule) is reported once.
        let mut last_open_error: Option<String> = None;
        loop {
            // Hot-plug polling (paused while the folder view owns the device).
            if mount.is_none() {
                let now: Vec<DeviceInfo> = if fake {
                    if fake_count >= 2 { vec![fake_info.clone(), fake2_info.clone()] } else { vec![fake_info.clone()] }
                } else {
                    Calculator::find().unwrap_or_default()
                };
                if now != devices {
                    devices = now.clone();
                    send(Event::Devices(now.clone()));
                }
                if fake {
                    if calc.is_none() {
                        let c = Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::new()));
                        calc = Some((fake_info.clone(), c));
                        send(Event::Connected(fake_info.clone()));
                    }
                } else {
                    let found = now;
                    match (&calc, found.first()) {
                        (None, Some(info)) => match Calculator::open(info) {
                            Ok(c) => {
                                log::info!("connected {:04x}:{:04x} {}", info.vid, info.pid, info.path);
                                last_open_error = None;
                                calc = Some((info.clone(), c));
                                send(Event::Connected(info.clone()));
                            }
                            Err(e) => {
                                let msg = e.to_string();
                                if last_open_error.as_ref() != Some(&msg) {
                                    log::warn!("cannot open {}: {msg}", info.path);
                                    send(Event::Error(msg.clone()));
                                    last_open_error = Some(msg);
                                }
                            }
                        },
                        // Gone = no longer listed at all (with two calculators the order can change).
                        (Some((cur, _)), _) if !found.iter().any(|f| f.path == cur.path) => {
                            calc = None;
                            log::info!("disconnected");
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

            let Some((cur, c)) = calc.as_mut() else {
                send(Event::Error("no calculator connected".into()));
                continue;
            };
            if let Request::PushToAll(files) = req {
                send(Event::Busy(true));
                let others: Vec<DeviceInfo> = devices.iter().filter(|d| d.path != cur.path).cloned().collect();
                if let Err(e) = push_to_all(c, &others, &files, fake, &send) {
                    log::error!("{e}");
                    send(Event::Error(e.to_string()));
                }
                send(Event::Busy(false));
                continue;
            }
            if let Request::CloneTo(target) = req {
                send(Event::Busy(true));
                if let Err(e) = clone_to(c, &cur.path, &target, fake, &send) {
                    log::error!("{e}");
                    send(Event::Error(e.to_string()));
                }
                send(Event::Busy(false));
                continue;
            }
            send(Event::Busy(true));
            if let Err(e) = handle(c, req, &send) {
                log::error!("{e}");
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
    log::info!("read back {} objects to check {} sent", on_calc.len(), sent.len());
    let problems: Vec<String> = sent
        .iter()
        .filter_map(|f| {
            let p = check_one(f, &on_calc)?;
            log::warn!("check failed for {} ({:?}): {p}", f.name, f.kind);
            Some(format!("{}: {p}", f.disk_name()))
        })
        .collect();
    send(Event::Files(on_calc));
    if problems.is_empty() {
        log::info!("all {} objects confirmed on the calculator", sent.len());
        Ok(())
    } else {
        Err(primelink_core::Error::Protocol(format!(
            "the calculator doesn't have what was sent. {} (details in Tools → Log)",
            problems.join("; ")
        )))
    }
}

/// Why `f` isn't confirmed on the calculator, or `None` if it is.
fn check_one(f: &PrimeFile, on_calc: &[PrimeFile]) -> Option<String> {
    if let Some(g) = on_calc.iter().find(|g| g.name == f.name && g.kind == f.kind) {
        if g.same_content(f) {
            return None;
        }
        log::debug!("sent    {} bytes: {}", f.data.len(), preview(&f.data));
        log::debug!("on calc {} bytes: {}", g.data.len(), preview(&g.data));
        return Some(format!("present but different (sent {} bytes, calculator has {})", f.data.len(), g.data.len()));
    }
    if let Some(g) = on_calc.iter().find(|g| g.name == f.name) {
        return Some(format!("not found as {}, but there is a {} with that name", f.kind.label(), g.kind.label()));
    }
    let lower = f.name.to_lowercase();
    let similar: Vec<String> = on_calc
        .iter()
        .filter(|g| {
            let n = g.name.to_lowercase();
            n.contains(&lower) || lower.contains(n.trim_start_matches('&'))
        })
        .map(|g| format!("{} ({})", g.name, g.kind.label()))
        .take(5)
        .collect();
    Some(if similar.is_empty() {
        "not found (the calculator ignored it)".to_string()
    } else {
        format!("not found; similar names on the calculator: {}", similar.join(", "))
    })
}

/// First bytes in hex, for the log.
fn preview(d: &[u8]) -> String {
    let hex: Vec<String> = d.iter().take(48).map(|b| format!("{b:02x}")).collect();
    format!("{}{}", hex.join(" "), if d.len() > 48 { " …" } else { "" })
}

fn describe(r: &Request) -> String {
    match r {
        Request::Info => "info".into(),
        Request::Screenshot(f) => format!("screenshot {f:?}"),
        Request::List => "read all".into(),
        Request::Push(p) => format!("send {} file(s): {}", p.len(), p.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")),
        Request::PushFile(f) => format!("send edited {}", f.disk_name()),
        Request::PushObjects(v) => format!("send {} downloaded object(s)", v.len()),
        Request::Backup(d) => format!("backup to {}", d.display()),
        Request::Restore(d) => format!("restore from {}", d.display()),
        Request::SetTime => "set clock".into(),
        Request::Chat(_) => "message".into(),
        Request::Key(k) => format!("key {k}"),
        Request::Raw { bytes, .. } => format!("raw {} bytes", bytes.len()),
        #[cfg(target_os = "linux")]
        Request::Mount(d) => format!("mount {}", d.display()),
        Request::CloneTo(d) => format!("clone to {}", d.path),
        Request::PushToAll(v) => format!("send {} object(s) to all calculators", v.len()),
        #[cfg(target_os = "linux")]
        Request::Unmount => "unmount".into(),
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
        log::info!("sending {} ({:?}, {} bytes) {}/{}", f.name, f.kind, f.data.len(), i + 1, files.len());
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

/// Send to the current calculator, then to each other one; every one is checked. Stops at
/// the first failure, saying which calculators already got the files.
fn push_to_all(c: &mut Calculator, others: &[DeviceInfo], files: &[PrimeFile], fake: bool, send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    let total = others.len() + 1;
    push_all(c, files, send).map_err(|e| primelink_core::Error::File(format!("calculator 1 of {total}: {e}")))?;
    for (i, d) in others.iter().enumerate() {
        log::info!("send to all: {} ({}/{total})", d.path, i + 2);
        let mut other = if fake {
            Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::empty()))
        } else {
            Calculator::open(d)?
        };
        other.timeout = Duration::from_secs(15);
        push_all(&mut other, files, send).map_err(|e| {
            primelink_core::Error::File(format!("calculator {} of {total} ({}): {e}; the first {} got the files", i + 2, d.path, i + 1))
        })?;
    }
    send(Event::Done(format!(
        "Sent {} to {} calculator{}, checked on each",
        plural(files.len(), "object"),
        total,
        if total == 1 { "" } else { "s" }
    )));
    Ok(())
}

/// Read everything from `c`, send it all to `target`, and check it there.
fn clone_to(c: &mut Calculator, from: &str, target: &DeviceInfo, fake: bool, send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    if target.path == from {
        return Err(primelink_core::Error::File("source and target are the same calculator".into()));
    }
    log::info!("clone {from} -> {}", target.path);
    let files = read_all(c, send)?;
    let mut dst = if fake {
        Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::empty()))
    } else {
        Calculator::open(target)?
    };
    dst.timeout = Duration::from_secs(15);
    // Settings first, then everything else, in the order they were read.
    push_all(&mut dst, &files, send)?;
    send(Event::Done(format!("Cloned {} to the other calculator, checked", plural(files.len(), "object"))));
    Ok(())
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn handle(c: &mut Calculator, req: Request, send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    log::info!("request: {}", describe(&req));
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
        Request::CloneTo(_) | Request::PushToAll(_) => unreachable!("handled by the worker loop"),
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
        unsafe { std::env::set_var("PRIMELINK_FAKE", "2") };
        let (req_tx, req_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        spawn(req_rx, ev_tx, || {});
        let mut devices = Vec::new();
        loop {
            match ev_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                Event::Devices(d) => devices = d,
                Event::Connected(_) => break,
                _ => {}
            }
        }
        assert_eq!(devices.len(), 2, "two fake calculators listed");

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

        // Send to every calculator (both fakes).
        let p = PrimeFile::from_text("CLASS", primelink_core::FileType::Program, "EXPORT CLASS()\nBEGIN\nEND;");
        let ev = run(&req_tx, &ev_rx, Request::PushToAll(vec![p]));
        assert!(done(&ev).is_some_and(|d| d.contains("to 2 calculators")), "{:?}", error(&ev));

        // Clone everything to the second (empty) fake calculator, checked there.
        let ev = run(&req_tx, &ev_rx, Request::CloneTo(devices[1].clone()));
        assert!(done(&ev).is_some_and(|d| d.starts_with("Cloned")), "{:?}", error(&ev));
        // Cloning onto itself is refused.
        let ev = run(&req_tx, &ev_rx, Request::CloneTo(devices[0].clone()));
        assert!(error(&ev).is_some_and(|e| e.contains("same calculator")));

        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
