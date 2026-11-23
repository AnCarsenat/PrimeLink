//! Device worker: the only thread that touches USB. The GUI talks to it through channels.

use primelink_core::{naming, Calculator, DeviceInfo, PrimeFile, ScreenshotFormat};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

pub enum Request {
    Info,
    Screenshot,
    List,
    /// Send files from disk.
    Push(Vec<PathBuf>),
    /// Send an object edited in the GUI.
    PushFile(PrimeFile),
    Backup(PathBuf),
    SetTime,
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
        if fake {
            let info = DeviceInfo {
                path: "fake".into(),
                vid: 0,
                pid: 0,
                serial: None,
                product: Some("fake".into()),
            };
            let c = Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::new()));
            calc = Some((info.clone(), c));
            send(Event::Connected(info));
        }
        // Last open error, so a persistent failure (e.g. missing udev rule) is reported once.
        let mut last_open_error: Option<String> = None;
        loop {
            // Hot-plug polling.
            let found = if fake {
                vec![]
            } else {
                Calculator::find().unwrap_or_default()
            };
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
                (Some((cur, _)), first) if !fake && first.map(|f| &f.path) != Some(&cur.path) => {
                    calc = None;
                    send(Event::Disconnected);
                }
                _ => {}
            }

            let req = match rx.recv_timeout(Duration::from_millis(1000)) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let Some((_, c)) = calc.as_mut() else {
                send(Event::Error("no calculator connected".into()));
                continue;
            };
            send(Event::Busy(true));
            let res = handle(c, req, &send);
            send(Event::Busy(false));
            if let Err(e) = res {
                send(Event::Error(e.to_string()));
            }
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

fn handle(c: &mut Calculator, req: Request, send: &dyn Fn(Event)) -> primelink_core::Result<()> {
    match req {
        Request::Info => send(Event::Info(c.info()?.strings)),
        Request::Screenshot => send(Event::Screenshot(
            c.screenshot(ScreenshotFormat::default())?,
        )),
        Request::List => {
            let files = read_all(c, send)?;
            send(Event::Status(format!(
                "{} objects on the calculator",
                files.len()
            )));
            send(Event::Files(files));
        }
        Request::Push(paths) => {
            let n = paths.len();
            for (i, p) in paths.iter().enumerate() {
                let result = PrimeFile::load(p).and_then(|f| {
                    send(Event::Status(format!("Sending {}…", f.disk_name())));
                    c.push(&f)?;
                    send(Event::Sent(f));
                    Ok(())
                });
                if let Err(e) = result {
                    let name = p.file_name().map_or_else(|| p.display().to_string(), |s| s.to_string_lossy().into_owned());
                    return Err(primelink_core::Error::File(format!(
                        "{name}: {e} ({i} of {n} sent before this, the rest were skipped)"
                    )));
                }
            }
            send(Event::Done(format!(
                "Sent {n} file{}",
                if n == 1 { "" } else { "s" }
            )));
        }
        Request::PushFile(f) => {
            send(Event::Status(format!("Sending {}…", f.disk_name())));
            c.push(&f)?;
            send(Event::Done(format!("Sent {}", f.disk_name())));
            send(Event::Sent(f));
        }
        Request::Backup(dir) => {
            let files = read_all(c, send)?;
            for f in &files {
                naming::save_tree(f, &dir)?;
            }
            send(Event::Done(format!(
                "Backed up {} objects to {}",
                files.len(),
                dir.display()
            )));
            send(Event::Files(files));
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
            send(Event::Done(format!(
                "Clock set to {}",
                n.format("%Y-%m-%d %H:%M:%S")
            )));
        }
    }
    Ok(())
}
