//! Application configuration (Settings + Log), inspired by LibreWolf WinUpdater's .ini.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_MAX_MB: u64 = 512;
const DEFAULT_UPDATE_SELF: bool = true;

/// GitHub repo used for self-updates: `owner/name`.
/// Override via config or `ESS_SKSE_CLEANER_REPO` env var for private forks.
pub const DEFAULT_UPDATE_REPO: &str = "example/ess-skse-cleaner";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    pub log: LogSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Catalog (folder) whose *root* is scanned for .ess / .skse pairs.
    pub catalog: PathBuf,
    /// Maximum total size (MB) of newest complete pairs to keep.
    pub max_mb: u64,
    /// Check GitHub for a newer build of this tool and replace the binary.
    pub update_self: bool,
    /// `owner/repo` for GitHub Releases self-update.
    pub update_repo: String,
    /// Optional work directory for downloads (default: system temp).
    pub work_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogSection {
    pub last_run: Option<String>,
    pub last_result: Option<String>,
    pub last_deleted_pairs: Option<u64>,
    pub last_kept_pairs: Option<u64>,
    pub last_bytes_before: Option<u64>,
    pub last_bytes_after: Option<u64>,
    pub last_update_check: Option<String>,
    pub last_update_result: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            catalog: PathBuf::new(),
            max_mb: DEFAULT_MAX_MB,
            update_self: DEFAULT_UPDATE_SELF,
            update_repo: DEFAULT_UPDATE_REPO.to_string(),
            work_dir: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            log: LogSection::default(),
        }
    }
}

impl Config {
    pub fn config_path_beside_exe() -> Result<PathBuf> {
        let exe = std::env::current_exe().context("resolve current executable path")?;
        let dir = exe
            .parent()
            .context("executable has no parent directory")?;
        Ok(dir.join("ess-skse-cleaner.toml"))
    }

    pub fn appdata_config_path() -> Result<PathBuf> {
        let base = dirs::data_dir().context("resolve user data directory")?;
        Ok(base.join("ess-skse-cleaner").join("ess-skse-cleaner.toml"))
    }

    /// Prefer config next to the binary; fall back to AppData (WinUpdater pattern).
    pub fn resolve_config_path() -> Result<PathBuf> {
        let beside = Self::config_path_beside_exe()?;
        if beside.exists() {
            return Ok(beside);
        }
        let appdata = Self::appdata_config_path()?;
        if appdata.exists() {
            return Ok(appdata);
        }
        // Prefer writing next to exe if that folder is writable; else AppData.
        if can_write_in(beside.parent().unwrap_or(Path::new("."))) {
            Ok(beside)
        } else {
            if let Some(parent) = appdata.parent() {
                fs::create_dir_all(parent).ok();
            }
            Ok(appdata)
        }
    }

    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let text = fs::read_to_string(path)
                .with_context(|| format!("read config {}", path.display()))?;
            let mut cfg: Config = toml::from_str(&text)
                .with_context(|| format!("parse config {}", path.display()))?;
            if let Ok(repo) = std::env::var("ESS_SKSE_CLEANER_REPO") {
                if !repo.trim().is_empty() {
                    cfg.settings.update_repo = repo;
                }
            }
            return Ok(cfg);
        }
        let mut cfg = Config::default();
        if let Ok(repo) = std::env::var("ESS_SKSE_CLEANER_REPO") {
            if !repo.trim().is_empty() {
                cfg.settings.update_repo = repo;
            }
        }
        cfg.save(path)?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create config dir {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(self).context("serialize config")?;
        fs::write(path, text).with_context(|| format!("write config {}", path.display()))?;
        Ok(())
    }

    pub fn validate_for_clean(&self) -> Result<()> {
        if self.settings.catalog.as_os_str().is_empty() {
            bail!(
                "Settings.catalog is empty. Edit the config and set the saves folder path."
            );
        }
        if !self.settings.catalog.is_dir() {
            bail!(
                "catalog is not a directory: {}",
                self.settings.catalog.display()
            );
        }
        if self.settings.max_mb == 0 {
            bail!("Settings.max_mb must be greater than 0");
        }
        Ok(())
    }

    pub fn max_bytes(&self) -> u64 {
        self.settings
            .max_mb
            .saturating_mul(1024)
            .saturating_mul(1024)
    }
}

fn can_write_in(dir: &Path) -> bool {
    let probe = dir.join(".ess-skse-cleaner-write-test");
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfg.toml");
        let mut cfg = Config::default();
        cfg.settings.catalog = PathBuf::from(r"C:\Games\Saves");
        cfg.settings.max_mb = 256;
        cfg.save(&path).unwrap();
        let loaded = Config::load_or_create(&path).unwrap();
        assert_eq!(loaded.settings.max_mb, 256);
        assert_eq!(loaded.settings.catalog, PathBuf::from(r"C:\Games\Saves"));
    }

    #[test]
    fn max_bytes_conversion() {
        let mut cfg = Config::default();
        cfg.settings.max_mb = 2;
        assert_eq!(cfg.max_bytes(), 2 * 1024 * 1024);
    }
}
