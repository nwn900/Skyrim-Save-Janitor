//! ESS/SKSE save-pair cleaner — GUI by default, CLI for scheduled/headless runs.
//!
//! Scans only the *root* of a user-configured catalog, keeps complete
//! `.ess`+`.skse` pairs under a megabyte budget (newest first), and can
//! self-update from GitHub Releases similarly to LibreWolf WinUpdater.

// Hide the console window for the GUI build on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cleaner;
mod config;
mod gui;
mod schedule;
mod updater;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use cleaner::{clean_catalog, format_report, now_stamp};
use config::Config;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "ess-skse-cleaner",
    version,
    about = "GUI cleaner for root-level Skyrim .ess/.skse save pairs"
)]
struct Cli {
    /// Path to config file (default: beside exe, else %AppData%\\ess-skse-cleaner)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// Run cleaner without deleting anything
    #[arg(long, global = true)]
    dry_run: bool,

    /// Skip the self-update check for this run
    #[arg(long, global = true)]
    no_update: bool,

    /// Force open the GUI even if other flags are present
    #[arg(long)]
    gui: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Scan catalog and enforce max_mb retention (headless)
    Run {
        /// Override catalog path for this run
        #[arg(long)]
        catalog: Option<PathBuf>,
        /// Override max megabytes for this run
        #[arg(long)]
        max_mb: Option<u64>,
    },
    /// Same as `run`, intended for Task Scheduler (no GUI)
    Scheduled,
    /// Create a daily Windows scheduled task
    CreateTask,
    /// Remove the daily Windows scheduled task
    RemoveTask,
    /// Print whether the scheduled task exists
    TaskStatus,
    /// Check GitHub for a newer release (no install)
    CheckUpdate,
    /// Check and install a newer release if available
    SelfUpdate,
    /// Write a default config
    Init {
        /// Catalog (saves folder) to store in config
        #[arg(long)]
        catalog: PathBuf,
        /// Max MB of newest pairs to keep
        #[arg(long, default_value_t = 512)]
        max_mb: u64,
    },
    /// Show resolved config
    ShowConfig,
    /// Open the graphical interface
    Gui,
}

fn main() -> ExitCode {
    match real_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Best-effort message (may be invisible under windows_subsystem).
            eprintln!("error: {e:#}");
            #[cfg(windows)]
            {
                let msg = format!("{e:#}");
                let _ = show_windows_error(&msg);
            }
            ExitCode::FAILURE
        }
    }
}

fn real_main() -> Result<()> {
    let cli = Cli::parse();
    let config_path = match &cli.config {
        Some(p) => p.clone(),
        None => Config::resolve_config_path()?,
    };
    let dry_run = cli.dry_run;
    let no_update = cli.no_update;

    // Default: open GUI when no subcommand is given.
    if cli.gui || cli.command.is_none() {
        return launch_gui(config_path);
    }

    let command = cli.command.expect("checked is_none above");

    match command {
        Commands::Gui => launch_gui(config_path),
        Commands::Init { catalog, max_mb } => {
            let mut cfg = Config::load_or_create(&config_path)?;
            cfg.settings.catalog = catalog;
            cfg.settings.max_mb = max_mb;
            cfg.save(&config_path)?;
            println!("Wrote config: {}", config_path.display());
            println!("  catalog = {}", cfg.settings.catalog.display());
            println!("  max_mb  = {}", cfg.settings.max_mb);
            Ok(())
        }
        Commands::ShowConfig => {
            let cfg = Config::load_or_create(&config_path)?;
            println!("config_path = {}", config_path.display());
            println!("{}", toml::to_string_pretty(&cfg)?);
            Ok(())
        }
        Commands::CreateTask => {
            schedule::create_daily_task()?;
            println!(
                "Created daily task '{}' (03:30, --scheduled).",
                schedule::task_name_for_user()
            );
            Ok(())
        }
        Commands::RemoveTask => {
            schedule::remove_daily_task()?;
            println!("Removed task '{}'.", schedule::task_name_for_user());
            Ok(())
        }
        Commands::TaskStatus => {
            let name = schedule::task_name_for_user();
            if schedule::task_exists() {
                println!("scheduled task present: {name}");
            } else {
                println!("scheduled task missing: {name}");
            }
            Ok(())
        }
        Commands::CheckUpdate => {
            let cfg = Config::load_or_create(&config_path)?;
            let check = updater::check_for_update(&cfg.settings.update_repo)?;
            print_update_check(&check);
            Ok(())
        }
        Commands::SelfUpdate => {
            let mut cfg = Config::load_or_create(&config_path)?;
            run_self_update(&mut cfg, &config_path)?;
            Ok(())
        }
        Commands::Scheduled => {
            let mut cfg = Config::load_or_create(&config_path)?;
            maybe_self_update(no_update, &mut cfg, &config_path)?;
            run_clean(&mut cfg, &config_path, None, None, dry_run, true)
        }
        Commands::Run { catalog, max_mb } => {
            let mut cfg = Config::load_or_create(&config_path)?;
            maybe_self_update(no_update, &mut cfg, &config_path)?;
            run_clean(
                &mut cfg,
                &config_path,
                catalog,
                max_mb,
                dry_run,
                false,
            )
        }
    }
}

fn launch_gui(config_path: PathBuf) -> Result<()> {
    gui::run_gui(config_path).map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}

fn maybe_self_update(no_update: bool, cfg: &mut Config, config_path: &PathBuf) -> Result<()> {
    if no_update || !cfg.settings.update_self {
        return Ok(());
    }
    match run_self_update(cfg, config_path) {
        Ok(()) => Ok(()),
        Err(e) => {
            eprintln!("update warning: {e:#}");
            cfg.log.last_update_check = Some(now_stamp());
            cfg.log.last_update_result = Some(format!("error: {e}"));
            let _ = cfg.save(config_path);
            Ok(())
        }
    }
}

fn run_self_update(cfg: &mut Config, config_path: &PathBuf) -> Result<()> {
    cfg.log.last_update_check = Some(now_stamp());
    let check = updater::check_for_update(&cfg.settings.update_repo)?;
    if !check.update_available {
        cfg.log.last_update_result = Some(format!(
            "no update (current {}, latest {})",
            check.current, check.latest
        ));
        cfg.save(config_path)?;
        println!(
            "No new version (current {}, latest {}).",
            check.current, check.latest
        );
        return Ok(());
    }

    println!(
        "New version available: {} -> {}. Downloading...",
        check.current, check.latest
    );
    let work = cfg.settings.work_dir.as_deref();
    let applied = updater::self_update(&cfg.settings.update_repo, work)?;
    cfg.log.last_update_result = Some(format!(
        "updated {} -> {}",
        applied.current, applied.latest
    ));
    cfg.save(config_path)?;
    println!(
        "Updated to {}. Restart the program to run the new build.",
        applied.latest
    );
    Ok(())
}

fn print_update_check(check: &updater::UpdateCheck) {
    println!("current = {}", check.current);
    println!("latest  = {}", check.latest);
    println!(
        "update  = {}",
        if check.update_available {
            "available"
        } else {
            "not needed"
        }
    );
    if let Some(a) = &check.asset_name {
        println!("asset   = {a}");
    }
}

fn run_clean(
    cfg: &mut Config,
    config_path: &PathBuf,
    catalog_override: Option<PathBuf>,
    max_mb_override: Option<u64>,
    dry_run: bool,
    quiet: bool,
) -> Result<()> {
    if let Some(c) = catalog_override {
        cfg.settings.catalog = c;
    }
    if let Some(m) = max_mb_override {
        cfg.settings.max_mb = m;
    }

    cfg.validate_for_clean()
        .with_context(|| format!("invalid config (edit {})", config_path.display()))?;

    if cfg.settings.catalog.as_os_str().is_empty() {
        bail!("catalog path is empty; set it in the GUI or run: ess-skse-cleaner init --catalog <path>");
    }

    let max_bytes = cfg.max_bytes();
    if !quiet {
        println!(
            "Scanning root of {} (max {} MB)...",
            cfg.settings.catalog.display(),
            cfg.settings.max_mb
        );
        if dry_run {
            println!("Dry run: no files will be deleted.");
        }
    }

    let report = clean_catalog(&cfg.settings.catalog, max_bytes, dry_run)?;
    let summary = format_report(&report);

    cfg.log.last_run = Some(now_stamp());
    cfg.log.last_result = Some(summary.clone());
    cfg.log.last_deleted_pairs = Some(report.pairs_deleted as u64);
    cfg.log.last_kept_pairs = Some(report.pairs_kept as u64);
    cfg.log.last_bytes_before = Some(report.bytes_before);
    cfg.log.last_bytes_after = Some(report.bytes_after);
    cfg.save(config_path)?;

    println!("{summary}");
    if !quiet {
        if !report.kept.is_empty() {
            println!("kept: {}", report.kept.join(", "));
        }
        if !report.deleted.is_empty() {
            println!("deleted pairs: {}", report.deleted.join(", "));
        }
        if !report.orphan_files.is_empty() {
            println!("removed orphans: {}", report.orphan_files.join(", "));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn show_windows_error(msg: &str) -> Result<(), ()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            h_wnd: *mut core::ffi::c_void,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let text = wide(msg);
    let caption = wide("ESS/SKSE Cleaner");
    unsafe {
        MessageBoxW(ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10);
    }
    Ok(())
}
