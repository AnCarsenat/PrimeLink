use anyhow::{bail, Context, Result};
use chrono::{Datelike, Timelike};
use clap::{Parser, Subcommand, ValueEnum};
use primelink_core::packet::Expect;
use primelink_core::protocol::DateTime;
use primelink_core::transport::hex;
use primelink_core::{Calculator, FileType, PrimeFile, ScreenshotFormat};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "primelink", version, about = "HP Prime connectivity tool (Linux, Windows, macOS)")]
struct Cli {
    /// Dump every USB report in hex (same as RUST_LOG=primelink_core=trace)
    #[arg(short, long, global = true)]
    verbose: bool,
    /// Reply timeout in seconds
    #[arg(long, global = true, default_value_t = 8)]
    timeout: u64,
    /// Use a simulated calculator (for testing without hardware)
    #[arg(long, global = true)]
    fake: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List connected calculators
    Devices,
    /// Show calculator information
    Info {
        /// Also print the raw reply
        #[arg(long)]
        raw: bool,
    },
    /// Save a screenshot as PNG
    Screenshot {
        #[arg(short, long, default_value = "screen.png")]
        output: PathBuf,
        #[arg(long, value_enum, default_value_t = Shot::Full)]
        format: Shot,
    },
    /// List programs, apps, notes and variables on the calculator
    Ls,
    /// Receive one object from the calculator
    Pull {
        name: String,
        /// prgm, note, app, list, matrix, appnote, appprgm, complex, real, settings
        #[arg(short, long, default_value = "prgm")]
        r#type: String,
        #[arg(short, long, default_value = ".")]
        output: PathBuf,
        /// Print program/note text to stdout instead of saving
        #[arg(long)]
        print: bool,
    },
    /// Send files: programs .ppl (no extension = compiled), notes .txt, apps .hpapp, ...
    /// Files inside a Programs/ Notes/ Apps/ ... folder (as written by `backup`) keep their kind.
    Push {
        files: Vec<PathBuf>,
        /// Don't read the calculator back to confirm (faster; the calculator itself sends no
        /// confirmation)
        #[arg(long)]
        no_verify: bool,
    },
    /// Receive everything into a folder (Programs/, Notes/, Apps/, Variables/, System/)
    Backup {
        #[arg(short, long, default_value = "prime-backup")]
        output: PathBuf,
    },
    /// Set the calculator clock to this computer's local time
    SetTime,
    /// Send a chat/text message
    Chat { text: String },
    /// Press a key (raw key code)
    Key { code: u8 },
    /// Debug: send raw hex bytes, print the reply
    Raw {
        /// e.g. "fa" or "fc 08"
        hex: String,
        /// Expect a fixed-size reply instead of one with a size header
        #[arg(long)]
        fixed: Option<usize>,
    },
    /// Firmware update (not available yet, see docs/FIRMWARE.md)
    Firmware,
    /// Show the calculator as a folder until Ctrl-C (Linux)
    #[cfg(target_os = "linux")]
    Mount {
        #[arg(default_value = "HPPrime")]
        mountpoint: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Shot {
    Full,
    Full4,
    Small,
    Small4,
}

impl From<Shot> for ScreenshotFormat {
    fn from(s: Shot) -> Self {
        match s {
            Shot::Full => ScreenshotFormat::Png320x240x16,
            Shot::Full4 => ScreenshotFormat::Png320x240x4,
            Shot::Small => ScreenshotFormat::Png160x120x16,
            Shot::Small4 => ScreenshotFormat::Png160x120x4,
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let level = if cli.verbose { "primelink_core=trace" } else { "warn" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level)).init();
    if let Err(e) = run(cli) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn open(timeout: u64, fake: bool) -> Result<Calculator> {
    let mut c = if fake {
        Calculator::with_transport(Box::new(primelink_core::fake::FakeCalc::new()))
    } else {
        Calculator::open_first()?
    };
    c.timeout = std::time::Duration::from_secs(timeout);
    Ok(c)
}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Devices => {
            let devs = Calculator::find()?;
            if devs.is_empty() {
                println!("no calculator found");
            }
            for d in devs {
                println!(
                    "{:04x}:{:04x}  {}  serial={}  {}",
                    d.vid,
                    d.pid,
                    d.product.as_deref().unwrap_or("?"),
                    d.serial.as_deref().unwrap_or("?"),
                    d.path
                );
            }
        }
        Cmd::Info { raw } => {
            let info = open(cli.timeout, cli.fake)?.info()?;
            for s in &info.strings {
                println!("{s}");
            }
            if raw || info.strings.is_empty() {
                println!("raw ({} bytes): {}", info.raw.len(), hex(&info.raw));
            }
        }
        Cmd::Screenshot { output, format } => {
            let png = open(cli.timeout, cli.fake)?.screenshot(format.into())?;
            std::fs::write(&output, png)?;
            println!("saved {}", output.display());
        }
        Cmd::Ls => {
            let mut calc = open(cli.timeout.max(15), cli.fake)?;
            let files = calc.backup(|_| {})?;
            let mut files: Vec<_> = files.iter().collect();
            files.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
            for f in files {
                println!("{:<16} {:>8}  {}", f.kind.label(), f.data.len(), primelink_core::naming::relative_path(f).display());
            }
        }
        Cmd::Pull { name, r#type, output, print } => {
            let kind = FileType::parse(&r#type).with_context(|| format!("unknown type '{type}'", type = r#type))?;
            let f = open(cli.timeout, cli.fake)?.pull(kind, &name)?;
            if !f.crc_ok {
                eprintln!("warning: checksum mismatch, file may be corrupt");
            }
            if print {
                println!("{}", f.text().context("not a text object")?);
            } else {
                std::fs::create_dir_all(&output)?;
                println!("saved {}", f.save(&output)?.display());
            }
        }
        Cmd::Push { files, no_verify } => {
            if files.is_empty() {
                bail!("no files given");
            }
            let mut calc = open(cli.timeout.max(15), cli.fake)?;
            let loaded = files.iter().map(|p| PrimeFile::load(p)).collect::<Result<Vec<_>, _>>()?;
            for f in &loaded {
                calc.push(f).with_context(|| format!("sending {}", f.disk_name()))?;
                println!("sent {} ({}, {} bytes)", f.disk_name(), f.kind.label(), f.data.len());
            }
            if !no_verify {
                // One read-back for all files (about a second).
                let on_calc = calc.backup(|_| {})?;
                for f in &loaded {
                    let found = on_calc.iter().find(|g| g.name == f.name && g.kind == f.kind);
                    match found {
                        Some(g) if g.text() == f.text() && (f.kind.is_text() || g.data == f.data) => {}
                        Some(_) => bail!("{} arrived with different content", f.disk_name()),
                        None => bail!("{} was not found on the calculator after sending", f.disk_name()),
                    }
                }
                println!("verified on the calculator");
            }
        }
        Cmd::Backup { output } => {
            std::fs::create_dir_all(&output)?;
            let mut calc = open(cli.timeout.max(15), cli.fake)?;
            let files = calc.backup(|f| eprintln!("  {} {}", f.kind.label(), f.name))?;
            for f in &files {
                primelink_core::naming::save_tree(f, &output)?;
            }
            println!("{} objects saved to {}", files.len(), output.display());
        }
        Cmd::SetTime => {
            let n = chrono::Local::now();
            open(cli.timeout, cli.fake)?.set_time(DateTime {
                year: n.year() as u16,
                month: n.month() as u8,
                day: n.day() as u8,
                hour: n.hour() as u8,
                minute: n.minute() as u8,
                second: n.second() as u8,
            })?;
            println!("clock set to {}", n.format("%Y-%m-%d %H:%M:%S"));
        }
        Cmd::Chat { text } => open(cli.timeout, cli.fake)?.send_chat(&text)?,
        Cmd::Key { code } => open(cli.timeout, cli.fake)?.send_key(code)?,
        Cmd::Raw { hex: h, fixed } => {
            let bytes = parse_hex(&h)?;
            let expect = fixed.map_or(Expect::Header, Expect::Fixed);
            let reply = open(cli.timeout, cli.fake)?.raw(&bytes, expect)?;
            println!("{} bytes: {}", reply.len(), hex(&reply));
        }
        #[cfg(target_os = "linux")]
        Cmd::Mount { mountpoint } => {
            std::fs::create_dir_all(&mountpoint)?;
            let calc = open(cli.timeout, cli.fake)?;
            eprintln!("reading calculator contents…");
            let fs = primelink_fs::PrimeFs::new(calc)?;
            let session = fs.spawn(&mountpoint).context("mount failed (is fuse3 installed?)")?;
            println!("mounted on {}, press Ctrl-C to unmount", mountpoint.display());
            let (tx, rx) = std::sync::mpsc::channel();
            ctrlc::set_handler(move || {
                let _ = tx.send(());
            })?;
            let _ = rx.recv();
            drop(session);
            println!("unmounted");
        }
        Cmd::Firmware => {
            bail!(
                "firmware update is not implemented yet: the update protocol has not been \
                 captured and verified. See docs/FIRMWARE.md. Use the official Connectivity Kit \
                 (or a Windows VM) to update."
            );
        }
    }
    Ok(())
}

/// Parse "fa", "fc 08", "fc,08" or "0xfc 0x08". Anything else is an error: silently dropping
/// characters would send different bytes than the user typed.
fn parse_hex(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for tok in s.split(|c: char| c.is_whitespace() || c == ',' || c == ':').filter(|t| !t.is_empty()) {
        let tok = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
        if tok.is_empty() || !tok.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("invalid hex '{tok}'");
        }
        if !tok.len().is_multiple_of(2) {
            bail!("odd number of hex digits in '{tok}'");
        }
        for i in (0..tok.len()).step_by(2) {
            out.push(u8::from_str_radix(&tok[i..i + 2], 16)?);
        }
    }
    if out.is_empty() {
        bail!("no bytes given");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::parse_hex;

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex("fa").unwrap(), vec![0xFA]);
        assert_eq!(parse_hex("fc 08").unwrap(), vec![0xFC, 0x08]);
        assert_eq!(parse_hex("0xfc,0x08").unwrap(), vec![0xFC, 0x08]);
        assert_eq!(parse_hex("fc08").unwrap(), vec![0xFC, 0x08]);
        assert!(parse_hex("fz").is_err());
        assert!(parse_hex("f").is_err());
        assert!(parse_hex("").is_err());
    }
}
