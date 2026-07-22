//! Windows Task Scheduler helpers (daily run).

use anyhow::{bail, Context, Result};
use std::env;
use std::process::Command;

pub const TASK_NAME: &str = "Skyrim-Save-Folder-Janitor";

pub fn task_name_for_user() -> String {
    let user = env::var("USERNAME").unwrap_or_else(|_| "User".into());
    format!("{TASK_NAME} ({user})")
}

/// Convert an hour value (0.0–24.0) to HH:MM format for schtasks.
pub fn format_hour(hour: f32) -> String {
    let h = hour.floor() as u32;
    let m = ((hour - hour.floor()) * 60.0).round() as u32;
    let h = h.min(23);
    let m = m.min(59);
    format!("{h:02}:{m:02}")
}

/// Create a daily scheduled task that runs this executable with `--scheduled`.
pub fn create_daily_task(hour: f32) -> Result<()> {
    let exe = env::current_exe().context("current_exe for scheduled task")?;
    let name = task_name_for_user();
    let time = format_hour(hour);

    // Remove first so recreate is idempotent.
    let _ = remove_daily_task();

    let status = Command::new("schtasks")
        .args([
            "/Create",
            "/TN",
            &name,
            "/TR",
            &format!("\"{}\" scheduled", exe.display()),
            "/SC",
            "DAILY",
            "/ST",
            &time,
            "/RL",
            "LIMITED",
            "/F",
        ])
        .status()
        .context("run schtasks /Create")?;

    if !status.success() {
        bail!(
            "schtasks failed to create task '{name}'. Try running from an elevated prompt if needed."
        );
    }
    Ok(())
}

pub fn remove_daily_task() -> Result<()> {
    let name = task_name_for_user();
    let status = Command::new("schtasks")
        .args(["/Delete", "/TN", &name, "/F"])
        .status()
        .context("run schtasks /Delete")?;

    // Exit code 1 often means "task not found" — treat as success for remove.
    if !status.success() {
        // Query to distinguish missing vs real error is noisy; soft-ok.
        return Ok(());
    }
    Ok(())
}

pub fn task_exists() -> bool {
    let name = task_name_for_user();
    Command::new("schtasks")
        .args(["/Query", "/TN", &name])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
