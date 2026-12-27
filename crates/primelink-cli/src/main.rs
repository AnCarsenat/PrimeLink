mod logging;
mod pr1sme;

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
    /// Show the log in the terminal, including every USB report in hex (also saved to the log file)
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
        /// Send to every connected calculator (the kit's "Send to class", over USB)
        #[arg(long)]
        all: bool,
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
    /// Copy everything from one calculator to another (both plugged in), then check it
    Clone {
        /// Target device path, as listed by `primelink devices`
        #[arg(long)]
        to: String,
        /// Source device path (default: the first calculator that isn't the target)
        #[arg(long)]
        from: Option<String>,
    },
    /// Firmware update (not available yet, see docs/FIRMWARE.md)
    Firmware,
    /// Show the calculator as a folder until Ctrl-C (Linux)
    #[cfg(target_os = "linux")]
    Mount {
        #[arg(default_value = "HPPrime")]
        mountpoint: PathBuf,
    },
    /// Browse and download programs shared on hpcalc.org and GitHub
    #[command(subcommand)]
    Community(CommunityCmd),
    /// Pr1sme on an HP Prime G2: host checks and the guided first test (RAM boot, nothing written)
    #[command(subcommand)]
    Pr1sme(pr1sme::Pr1smeCmd),
    /// Share your programs: creates a public GitHub repository tagged hp-prime
    Share {
        files: Vec<PathBuf>,
        /// Repository name (default: hp-prime-<first file>)
        #[arg(long)]
        repo: Option<String>,
        #[arg(short, long, default_value = "")]
        description: String,
        /// Don't ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum CommunityCmd {
    /// List entries, optionally filtered by words
    List {
        query: Vec<String>,
        /// Only one source
        #[arg(long, value_enum)]
        source: Option<SourceArg>,
    },
    /// Show what an entry contains (id from `community list`, e.g. hpcalc:games/bejeweled)
    Show { id: String },
    /// Download an entry: save its files and/or send them to the calculator
    Get {
        id: String,
        /// Save the sendable files into this folder
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Send the readable programs and notes to the calculator
        #[arg(long)]
        send: bool,
        /// Also send what can't be reviewed (compiled programs, kit files, apps)
        #[arg(long)]
        include_unreviewed: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum SourceArg {
    Hpcalc,
    Github,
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
    logging::init(cli.verbose);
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
        Cmd::Push { files, no_verify, all } => {
            if files.is_empty() {
                bail!("no files given");
            }
            let loaded = files.iter().map(|p| PrimeFile::load(p)).collect::<Result<Vec<_>, _>>()?;
            // Either the first calculator, or every connected one (`--all`).
            let targets: Vec<Option<primelink_core::DeviceInfo>> = if all && !cli.fake {
                let devs = Calculator::find()?;
                if devs.is_empty() {
                    bail!(primelink_core::Error::NotFound);
                }
                devs.into_iter().map(Some).collect()
            } else {
                vec![None]
            };
            let n = targets.len();
            for (i, target) in targets.iter().enumerate() {
                let mut calc = match target {
                    Some(d) => {
                        println!("calculator {}/{n}: {}", i + 1, d.path);
                        let mut c = Calculator::open(d)?;
                        c.timeout = std::time::Duration::from_secs(cli.timeout.max(15));
                        c
                    }
                    None => open(cli.timeout.max(15), cli.fake)?,
                };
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
                            Some(g) if g.same_content(f) => {}
                            Some(_) => bail!("{} arrived with different content", f.disk_name()),
                            None => bail!("{} was not found on the calculator after sending", f.disk_name()),
                        }
                    }
                    println!("verified on the calculator");
                }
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
        Cmd::Community(c) => community(c, cli.timeout, cli.fake)?,
        Cmd::Pr1sme(c) => pr1sme::run(c)?,
        Cmd::Share { files, repo, description, yes } => {
            use primelink_community::share;
            let req = share::ShareRequest {
                repo: repo.unwrap_or_else(|| share::default_repo_name(&files)),
                description,
                files,
            };
            req.validate()?;
            if !share::gh_ready() {
                println!("{}", share::manual_steps(&req));
                return Ok(());
            }
            if !yes {
                println!(
                    "This creates a PUBLIC repository \"{}\" on your GitHub account with {} file(s), \
                     tagged hp-prime. Continue? [y/N]",
                    req.repo,
                    req.files.len()
                );
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if !answer.trim().eq_ignore_ascii_case("y") {
                    bail!("cancelled");
                }
            }
            let url = share::share_with_gh(&req)?;
            println!("shared: {url}");
        }
        Cmd::Clone { to, from } => {
            let devs = Calculator::find()?;
            let target = devs.iter().find(|d| d.path == to).with_context(|| format!("no calculator at {to} (see `primelink devices`)"))?;
            let source = match &from {
                Some(f) => devs.iter().find(|d| &d.path == f).with_context(|| format!("no calculator at {f}"))?,
                None => devs.iter().find(|d| d.path != to).context("plug in the calculator to copy from")?,
            };
            if source.path == target.path {
                bail!("source and target are the same calculator");
            }
            let mut src = Calculator::open(source)?;
            src.timeout = std::time::Duration::from_secs(cli.timeout.max(15));
            let files = src.backup(|f| eprintln!("  read {}", f.disk_name()))?;
            drop(src);
            let mut dst = Calculator::open(target)?;
            dst.timeout = std::time::Duration::from_secs(cli.timeout.max(15));
            for f in &files {
                dst.push(f).with_context(|| format!("sending {}", f.disk_name()))?;
            }
            let on_dst = dst.backup(|_| {})?;
            let missing: Vec<String> = files
                .iter()
                .filter(|f| !on_dst.iter().any(|g| g.name == f.name && g.kind == f.kind && g.same_content(f)))
                .map(|f| f.disk_name())
                .collect();
            if !missing.is_empty() {
                bail!("not confirmed on the target: {}", missing.join(", "));
            }
            println!("cloned {} objects from {} to {}, checked", files.len(), source.path, target.path);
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

fn community(cmd: CommunityCmd, timeout: u64, fake: bool) -> Result<()> {
    use primelink_community as pc;
    match cmd {
        CommunityCmd::List { query, source } => {
            let (items, errors) = match source {
                Some(SourceArg::Hpcalc) => (pc::hpcalc::list()?, vec![]),
                Some(SourceArg::Github) => (pc::github::list()?, vec![]),
                None => pc::browse_all(),
            };
            for e in &errors {
                eprintln!("warning: {e}");
            }
            let q = query.join(" ");
            let shown: Vec<_> = items.iter().filter(|i| pc::matches(i, &q)).collect();
            for i in &shown {
                println!("{:<40} {:<32} {}", i.id(), truncate(&i.title, 32), truncate(&i.author, 30));
            }
            eprintln!("{} of {} entries", shown.len(), items.len());
        }
        CommunityCmd::Show { id } => {
            let item = pc::resolve(&id).with_context(|| format!("unknown id '{id}' (use hpcalc:... or gh:owner/repo)"))?;
            let candidates = pc::fetch(&item)?;
            if candidates.is_empty() {
                println!("nothing that can be sent to a calculator");
            }
            for c in &candidates {
                println!(
                    "{:<32} {:<30} {}{}",
                    c.kind.label(),
                    c.name,
                    if c.reviewable { "" } else { "[not reviewable] " },
                    c.path
                );
                if let Some(b) = &c.blocked {
                    println!("    CAN'T BE SENT: {b}");
                } else if let Some(n) = &c.note {
                    println!("    {n}");
                }
            }
        }
        CommunityCmd::Get { id, output, send, include_unreviewed } => {
            let item = pc::resolve(&id).with_context(|| format!("unknown id '{id}'"))?;
            let candidates = pc::fetch(&item)?;
            if let Some(dir) = &output {
                for c in candidates.iter().filter(|c| c.blocked.is_none()) {
                    for f in &c.files {
                        let p = primelink_core::naming::save_tree(f, dir)?;
                        println!("saved {}", p.display());
                    }
                }
            }
            if send {
                for c in candidates.iter().filter(|c| c.blocked.is_some()) {
                    eprintln!("skipping {} ({}): {}", c.name, c.kind.label(), c.blocked.as_deref().unwrap_or_default());
                }
                let chosen: Vec<_> =
                    candidates.iter().filter(|c| c.blocked.is_none() && (c.reviewable || include_unreviewed)).collect();
                let skipped = candidates.len() - chosen.len();
                if chosen.is_empty() {
                    bail!("nothing reviewable to send (use --include-unreviewed to send compiled programs, kit files or apps)");
                }
                let mut calc = open(timeout.max(15), fake)?;
                let files: Vec<PrimeFile> = chosen.iter().flat_map(|c| c.files.clone()).collect();
                for f in &files {
                    calc.push(f).with_context(|| format!("sending {}", f.disk_name()))?;
                    println!("sent {}", f.disk_name());
                }
                let on_calc = calc.backup(|_| {})?;
                for f in &files {
                    if !on_calc.iter().any(|g| g.name == f.name && g.kind == f.kind && g.same_content(f)) {
                        bail!("{} is missing or different on the calculator after sending", f.disk_name());
                    }
                }
                println!("verified on the calculator");
                if skipped > 0 {
                    println!("{skipped} unreviewable item(s) not sent (use --include-unreviewed)");
                }
            }
            if output.is_none() && !send {
                bail!("nothing to do: add --output DIR and/or --send");
            }
        }
    }
    Ok(())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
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
