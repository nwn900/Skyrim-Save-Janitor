//! Self-update via GitHub Releases (LibreWolf WinUpdater-style).

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const USER_AGENT: &str = concat!("ess-skse-cleaner/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone)]
pub struct UpdateCheck {
    pub current: String,
    pub latest: String,
    pub update_available: bool,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Normalize tags like `v1.2.3` → `1.2.3`.
pub fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches('v').trim().to_string()
}

/// Semver-ish compare: returns true if `latest` is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let a = parse_parts(latest);
    let b = parse_parts(current);
    a > b
}

fn parse_parts(v: &str) -> Vec<u64> {
    normalize_version(v)
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn github_api(url: &str) -> Result<String> {
    let mut resp = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .with_context(|| format!("GET {url}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        bail!("GitHub API {url} returned HTTP {status}: {body}");
    }
    resp.body_mut()
        .read_to_string()
        .context("read GitHub API response body")
}

/// Pick the best Windows binary asset from a release.
fn pick_windows_asset(assets: &[GhAsset]) -> Option<&GhAsset> {
    let prefer = |name: &str| -> i32 {
        let n = name.to_ascii_lowercase();
        if !n.ends_with(".exe") && !n.ends_with(".zip") {
            return -1;
        }
        let mut score = 0;
        if n.contains("ess-skse-cleaner") {
            score += 10;
        }
        if n.ends_with(".exe") {
            score += 5;
        }
        if n.contains("windows") || n.contains("win64") || n.contains("x86_64") || n.contains("x64")
        {
            score += 3;
        }
        if n.contains("sha256") || n.contains(".sha") {
            score = -1;
        }
        score
    };

    assets
        .iter()
        .filter(|a| prefer(&a.name) >= 0)
        .max_by_key(|a| prefer(&a.name))
}

fn pick_checksum_asset<'a>(assets: &'a [GhAsset], binary_name: &str) -> Option<&'a GhAsset> {
    let bin_lower = binary_name.to_ascii_lowercase();
    assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        (n.ends_with(".sha256") || n.contains("sha256") || n == "sha256sums.txt")
            && (n.contains(&bin_lower) || n.contains("sha256sums") || n.ends_with(".sha256"))
    })
}

pub fn check_for_update(repo: &str) -> Result<UpdateCheck> {
    let current = current_version().to_string();
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let body = match github_api(&url) {
        Ok(b) => b,
        Err(e) => {
            // Repo may not exist yet; treat as no update rather than hard-fail scheduled runs.
            return Ok(UpdateCheck {
                current,
                latest: current_version().to_string(),
                update_available: false,
                asset_name: None,
                download_url: None,
                sha256_url: None,
            }
            .with_note(e));
        }
    };

    let release: GhRelease = serde_json::from_str(&body).context("parse GitHub release JSON")?;
    let latest = normalize_version(&release.tag_name);
    let asset = pick_windows_asset(&release.assets);
    let sha = asset.and_then(|a| pick_checksum_asset(&release.assets, &a.name));

    Ok(UpdateCheck {
        current: current.clone(),
        latest: latest.clone(),
        update_available: is_newer(&latest, &current),
        asset_name: asset.map(|a| a.name.clone()),
        download_url: asset.map(|a| a.browser_download_url.clone()),
        sha256_url: sha.map(|a| a.browser_download_url.clone()),
    })
}

trait WithNote {
    fn with_note(self, _err: anyhow::Error) -> Self;
}

impl WithNote for UpdateCheck {
    fn with_note(self, _err: anyhow::Error) -> Self {
        self
    }
}

pub fn file_sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1024 * 64];
    loop {
        let n = file.read(&mut buf).context("read for hash")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn download_to(url: &str, dest: &Path) -> Result<()> {
    let mut resp = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .with_context(|| format!("download {url}"))?;
    if !resp.status().is_success() {
        bail!("download {url} failed: HTTP {}", resp.status());
    }
    let mut reader = resp.body_mut().as_reader();
    let mut file =
        fs::File::create(dest).with_context(|| format!("create {}", dest.display()))?;
    std::io::copy(&mut reader, &mut file).context("write download")?;
    file.flush()?;
    Ok(())
}

fn parse_expected_hash(checksum_body: &str, asset_name: &str) -> Option<String> {
    for line in checksum_body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Formats: "<hash>  file" | "<hash> *file" | "<hash>"
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.to_ascii_lowercase();
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(name) = parts.next() {
            let name = name.trim_start_matches('*');
            if name.eq_ignore_ascii_case(asset_name) || line.contains(asset_name) {
                return Some(hash);
            }
        } else {
            return Some(hash);
        }
    }
    None
}

/// Download latest release asset, verify optional SHA-256, replace running exe (Windows).
/// Returns true if a replacement was performed (caller should exit; new process may be started).
pub fn self_update(repo: &str, work_dir: Option<&Path>) -> Result<UpdateCheck> {
    let check = check_for_update(repo)?;
    if !check.update_available {
        return Ok(check);
    }
    let url = check
        .download_url
        .as_deref()
        .context("update available but no downloadable Windows asset")?;
    let asset_name = check
        .asset_name
        .as_deref()
        .context("update available but asset name missing")?;

    let work = match work_dir {
        Some(p) => p.to_path_buf(),
        None => env::temp_dir(),
    };
    fs::create_dir_all(&work).ok();
    let download_path = work.join(asset_name);

    download_to(url, &download_path)?;

    if let Some(sha_url) = &check.sha256_url {
        let body = ureq::get(sha_url)
            .header("User-Agent", USER_AGENT)
            .call()
            .context("download checksum")?
            .body_mut()
            .read_to_string()
            .context("read checksum body")?;
        if let Some(expected) = parse_expected_hash(&body, asset_name) {
            let actual = file_sha256(&download_path)?;
            if actual != expected {
                let _ = fs::remove_file(&download_path);
                bail!(
                    "checksum mismatch for {asset_name}: expected {expected}, got {actual}"
                );
            }
        }
    }

    let new_exe = if asset_name.to_ascii_lowercase().ends_with(".zip") {
        extract_exe_from_zip(&download_path, &work)?
    } else {
        download_path.clone()
    };

    replace_running_executable(&new_exe)?;
    let _ = fs::remove_file(&download_path);

    Ok(check)
}

/// Minimal ZIP extraction for a single `.exe` without extra crate deps:
/// shell out to PowerShell Expand-Archive on Windows; on other OS require raw .exe asset.
fn extract_exe_from_zip(zip_path: &Path, work: &Path) -> Result<PathBuf> {
    let extract_dir = work.join("ess-skse-cleaner-extract");
    if extract_dir.exists() {
        let _ = fs::remove_dir_all(&extract_dir);
    }
    fs::create_dir_all(&extract_dir)?;

    #[cfg(windows)]
    {
        let status = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                    zip_path.display(),
                    extract_dir.display()
                ),
            ])
            .status()
            .context("run Expand-Archive")?;
        if !status.success() {
            bail!("Expand-Archive failed for {}", zip_path.display());
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (zip_path, &extract_dir);
        bail!("ZIP self-update is only supported on Windows; publish a raw binary asset");
    }

    find_exe_recursive(&extract_dir)?
        .ok_or_else(|| anyhow::anyhow!("no .exe found inside update archive"))
}

fn find_exe_recursive(dir: &Path) -> Result<Option<PathBuf>> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d)? {
            let entry = entry?;
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
            {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// Windows: move running exe aside, copy new one into place.
fn replace_running_executable(new_exe: &Path) -> Result<()> {
    let current = env::current_exe().context("current_exe")?;
    let bak = current.with_extension("exe.bak");

    if bak.exists() {
        let _ = fs::remove_file(&bak);
    }

    // Running image cannot always be overwritten; rename first (WinUpdater .wubak pattern).
    fs::rename(&current, &bak)
        .with_context(|| format!("rename {} -> {}", current.display(), bak.display()))?;

    match fs::copy(new_exe, &current) {
        Ok(_) => {
            // Best-effort cleanup of backup on next successful start; leave .bak if locked.
            Ok(())
        }
        Err(e) => {
            // Roll back.
            let _ = fs::rename(&bak, &current);
            Err(e).context("copy new executable into place")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_normalize() {
        assert_eq!(normalize_version("v1.2.3"), "1.2.3");
        assert_eq!(normalize_version("1.0.0"), "1.0.0");
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.1"));
        assert!(is_newer("v1.2.0", "1.1.9"));
    }

    #[test]
    fn parse_sha_line() {
        let body = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789  ess-skse-cleaner.exe\n";
        let h = parse_expected_hash(body, "ess-skse-cleaner.exe").unwrap();
        assert_eq!(h.len(), 64);
    }

    #[test]
    fn pick_asset_prefers_named_exe() {
        let assets = vec![
            GhAsset {
                name: "notes.txt".into(),
                browser_download_url: "http://x/notes".into(),
            },
            GhAsset {
                name: "ess-skse-cleaner-windows-x86_64.exe".into(),
                browser_download_url: "http://x/bin".into(),
            },
            GhAsset {
                name: "ess-skse-cleaner-windows-x86_64.exe.sha256".into(),
                browser_download_url: "http://x/sha".into(),
            },
        ];
        let a = pick_windows_asset(&assets).unwrap();
        assert!(a.name.ends_with(".exe"));
        assert!(!a.name.contains("sha256"));
    }
}
