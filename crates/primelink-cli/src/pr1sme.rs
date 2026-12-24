//! `primelink pr1sme …`: the guided first test of Pr1sme on an HP Prime G2 (RAM boot over USB,
//! nothing written to the calculator). The logic lives in `primelink-pr1sme`; this file only
//! wires it to the terminal.

use anyhow::{bail, Result};
use clap::Subcommand;
use primelink_pr1sme::check::{self, Options};
use primelink_pr1sme::host::{Host, RambootPlan, RealHost, SimHost};
use primelink_pr1sme::wizard::{self, Ask, Context, Io, Page, Wizard, STEPS};
use primelink_pr1sme::{report, udev, PrismeRepo};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Subcommand)]
pub enum Pr1smeCmd {
    /// Read-only checks of this computer before the first G2 test: kit, uuu, USB access, disk
    Check {
        /// The RAM-boot kit (default: Pr1sme's ~/.cache/prisme/image/out-g2/kit)
        #[arg(long)]
        kit: Option<PathBuf>,
        /// Your Pr1sme checkout (default: $PRISME_REPO); runs its tools/g2/check.sh on the kit
        #[arg(long)]
        prisme: Option<PathBuf>,
        /// Don't run Pr1sme's check.sh (it builds its checker with cargo the first time)
        #[arg(long)]
        no_rules: bool,
    },
    /// Guided RAM boot of Pr1sme on a G2: opening, Serial Download mode, Pr1sme's ramboot.sh,
    /// console, report. Writes nothing to the calculator.
    Ramboot {
        #[arg(long)]
        kit: Option<PathBuf>,
        /// Your Pr1sme checkout (default: $PRISME_REPO); its ramboot.sh does the USB part
        #[arg(long)]
        prisme: Option<PathBuf>,
        /// Walk every step with a simulated calculator: no USB, uuu is never called
        #[arg(long)]
        dry_run: bool,
        /// With --dry-run: answer every question automatically
        #[arg(long, requires = "dry_run")]
        yes: bool,
        /// With --dry-run: the simulated calculator never appears (walks the "not found" help)
        #[arg(long, requires = "dry_run")]
        simulate_not_found: bool,
        /// Seconds to wait for the calculator's ROM (USB 15a2:0080)
        #[arg(long, default_value_t = 120)]
        wait: u64,
        /// Folder for the report folders (default: PrimeLink's data folder, pr1sme-reports/)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Print the udev rule for the i.MX ROM (15a2:0080) and the USB console (0525:a4a7)
    UdevRule,
    /// List the step photos, where PrimeLink looks for them, and which are present
    Photos,
}

fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

fn reports_root(out: Option<PathBuf>) -> PathBuf {
    out.unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("primelink/pr1sme-reports")
    })
}

fn user_photo_dir() -> Vec<PathBuf> {
    dirs::data_dir()
        .map(|d| vec![d.join("primelink/pr1sme-photos")])
        .unwrap_or_default()
}

fn resolve(kit: Option<PathBuf>, prisme: Option<PathBuf>) -> Result<(PathBuf, Option<PathBuf>)> {
    let kit = match kit.or_else(|| primelink_pr1sme::default_kit(home().as_deref())) {
        Some(k) => k,
        None => bail!("no home folder: pass --kit DIR"),
    };
    // Absolute, so the command shown and the one run don't depend on the report folder.
    let kit = std::fs::canonicalize(&kit).unwrap_or(kit);
    Ok((kit, prisme.or_else(primelink_pr1sme::env_prisme_repo)))
}

pub fn run(cmd: Pr1smeCmd) -> Result<()> {
    match cmd {
        Pr1smeCmd::UdevRule => {
            print!("{}", udev::RULES);
            eprintln!(
                "\n# Install (needs sudo, your decision):\n{}",
                udev::install_commands()
            );
        }
        Pr1smeCmd::Photos => {
            let dirs = primelink_pr1sme::photo_dirs(&user_photo_dir());
            for p in wizard::PHOTOS {
                match primelink_pr1sme::find_photo(p.file, &dirs) {
                    Some(f) => println!("present  {:<28} {}", p.file, f.display()),
                    None => println!("missing  {:<28} {}", p.file, p.caption),
                }
            }
            println!("\nSearched, in order:");
            for d in dirs {
                println!("  {}", d.display());
            }
        }
        Pr1smeCmd::Check {
            kit,
            prisme,
            no_rules,
        } => {
            primelink_pr1sme::refuse_root(primelink_pr1sme::euid()).map_err(anyhow::Error::msg)?;
            let (kit, repo) = resolve(kit, prisme)?;
            if repo.is_some() && !no_rules {
                eprintln!(
                    "Running Pr1sme's tools/g2/check.sh (the first time it builds its checker)…"
                );
            }
            let facts = check::gather(&Options {
                kit,
                repo,
                run_repo_check: !no_rules,
                cache: primelink_pr1sme::prisme_cache(home().as_deref()),
                report_dir: reports_root(None),
            });
            let r = check::evaluate(&facts);
            print!("{}", r.render());
            if !r.ready() {
                std::process::exit(1);
            }
        }
        Pr1smeCmd::Ramboot {
            kit,
            prisme,
            dry_run,
            yes,
            simulate_not_found,
            wait,
            out,
        } => ramboot(kit, prisme, dry_run, yes, simulate_not_found, wait, out)?,
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ramboot(
    kit: Option<PathBuf>,
    prisme: Option<PathBuf>,
    dry_run: bool,
    yes: bool,
    simulate_not_found: bool,
    wait: u64,
    out: Option<PathBuf>,
) -> Result<()> {
    primelink_pr1sme::refuse_root(primelink_pr1sme::euid()).map_err(anyhow::Error::msg)?;
    if !cfg!(target_os = "linux") && !dry_run {
        bail!("the G2 RAM-boot kit runs on Linux only (try --dry-run to read the steps)");
    }
    let (kit, repo_path) = resolve(kit, prisme)?;
    let repo = match &repo_path {
        Some(p) => Some(PrismeRepo::open(p).map_err(anyhow::Error::msg)?),
        None if dry_run => None,
        None => bail!(
            "a Pr1sme checkout is needed: its tools/g2/ramboot/ramboot.sh does the USB part.\n\
             git clone https://github.com/AnCarsenat/prisme, then pass --prisme DIR or set PRISME_REPO=DIR"
        ),
    };
    let root = reports_root(out);
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let report_dir = root.join(report::folder_name(&stamp, dry_run));

    // Host checks first (Pr1sme's check.sh is left to ramboot.sh, which always runs it).
    let facts = check::gather(&Options {
        kit: kit.clone(),
        repo: repo_path,
        run_repo_check: false,
        cache: primelink_pr1sme::prisme_cache(home().as_deref()),
        report_dir: root.clone(),
    });
    let checked = check::evaluate(&facts);
    println!("== Checks\n{}", checked.render());
    if !checked.ready() {
        if dry_run {
            println!("DRY RUN: a real run stops here. Walking the steps anyway.\n");
        } else {
            bail!("fix the FAIL lines above first (primelink pr1sme check). Nothing was sent.");
        }
    }

    let w = Wizard::new(Context {
        simulated: dry_run,
        kit: facts.kit.clone(),
        plan: RambootPlan {
            script: repo.as_ref().map(PrismeRepo::ramboot),
            kit,
            report_dir: report_dir.clone(),
        },
        wait: Duration::from_secs(wait),
    })
    .map_err(anyhow::Error::msg)?;

    let mut host: Box<dyn Host> = if dry_run {
        Box::new(SimHost::new(if simulate_not_found {
            None
        } else {
            Some(3)
        }))
    } else {
        Box::new(RealHost::default())
    };
    let mut io = Terminal {
        auto: yes,
        photo_dirs: primelink_pr1sme::photo_dirs(&user_photo_dir()),
    };
    let rendered = checked.render();
    let w = wizard::run(w, host.as_mut(), &mut io, Some(&rendered));
    match w.cancelled() {
        Some(why) => bail!("{why}"),
        None => {
            println!("\nFinished. Report folder: {}", report_dir.display());
            Ok(())
        }
    }
}

/// The terminal as the wizard's user.
struct Terminal {
    auto: bool,
    photo_dirs: Vec<PathBuf>,
}

impl Io for Terminal {
    fn show(&mut self, p: &Page) {
        println!(
            "\n━━ Step {}/{} — {}",
            p.step.number(),
            STEPS.len(),
            p.title
        );
        for l in &p.lines {
            println!("{l}");
        }
        if let Some(d) = p.diagram {
            println!("\n{d}\n");
        }
        for ph in &p.photos {
            match primelink_pr1sme::find_photo(ph.file, &self.photo_dirs) {
                Some(f) => println!("  📷 {}: {}", ph.caption, f.display()),
                None => println!(
                    "  📷 [photo to add: docs/pr1sme/photos/{}] {}",
                    ph.file, ph.caption
                ),
            }
        }
        for (label, url) in &p.links {
            println!("  🔗 {label}: {url}");
        }
    }

    fn say(&mut self, t: &str) {
        println!("{t}");
    }

    fn ask(&mut self, prompt: &str, kind: Ask) -> Option<String> {
        print!("{prompt}: ");
        let _ = std::io::stdout().flush();
        if self.auto {
            let a = wizard::auto_answer(kind);
            println!("{a}");
            return Some(a);
        }
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => {
                println!();
                None
            }
            Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }
    }
}
