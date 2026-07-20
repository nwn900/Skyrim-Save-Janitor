//! Root-only .ess / .skse pair retention: keep newest complete pairs under a byte budget.

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One complete save pair: matching base name for `.ess` and `.skse`.
#[derive(Debug, Clone)]
pub struct SavePair {
    pub base_name: String,
    pub ess_path: PathBuf,
    pub skse_path: PathBuf,
    pub ess_size: u64,
    pub skse_size: u64,
    /// Newest mtime of the two files (used for ordering).
    pub mtime: SystemTime,
}

impl SavePair {
    pub fn total_size(&self) -> u64 {
        self.ess_size.saturating_add(self.skse_size)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CleanReport {
    pub pairs_found: usize,
    pub orphans_removed: usize,
    pub pairs_kept: usize,
    pub pairs_deleted: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub deleted: Vec<String>,
    pub kept: Vec<String>,
    pub orphan_files: Vec<String>,
}

/// Pure planning result: which pairs to keep / delete, which orphan paths to remove.
#[derive(Debug, Clone)]
pub struct CleanPlan {
    pub keep: Vec<SavePair>,
    pub delete: Vec<SavePair>,
    pub orphans: Vec<PathBuf>,
    pub bytes_before: u64,
}

/// Scan *only* the catalog root (non-recursive). Ignore files inside subfolders.
pub fn scan_root_pairs(catalog: &Path) -> Result<(Vec<SavePair>, Vec<PathBuf>)> {
    let mut ess: HashMap<String, (PathBuf, u64, SystemTime)> = HashMap::new();
    let mut skse: HashMap<String, (PathBuf, u64, SystemTime)> = HashMap::new();

    let entries = fs::read_dir(catalog)
        .with_context(|| format!("read catalog {}", catalog.display()))?;

    for entry in entries {
        let entry = entry.with_context(|| format!("read entry in {}", catalog.display()))?;
        let path = entry.path();

        // Only files directly in the catalog root.
        if !path.is_file() {
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };

        let meta = entry
            .metadata()
            .with_context(|| format!("metadata for {}", path.display()))?;
        let size = meta.len();
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);

        match ext.as_deref() {
            Some("ess") => {
                ess.insert(stem, (path, size, mtime));
            }
            Some("skse") => {
                skse.insert(stem, (path, size, mtime));
            }
            _ => {}
        }
    }

    let mut pairs = Vec::new();
    let mut orphans = Vec::new();

    // Complete pairs: ESS always requires matching SKSE.
    for (base, (ess_path, ess_size, ess_mtime)) in &ess {
        if let Some((skse_path, skse_size, skse_mtime)) = skse.get(base) {
            let mtime = if *ess_mtime > *skse_mtime {
                *ess_mtime
            } else {
                *skse_mtime
            };
            pairs.push(SavePair {
                base_name: base.clone(),
                ess_path: ess_path.clone(),
                skse_path: skse_path.clone(),
                ess_size: *ess_size,
                skse_size: *skse_size,
                mtime,
            });
        } else {
            orphans.push(ess_path.clone());
        }
    }

    for (base, (skse_path, _, _)) in &skse {
        if !ess.contains_key(base) {
            orphans.push(skse_path.clone());
        }
    }

    // Newest first.
    pairs.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.base_name.cmp(&b.base_name)));

    Ok((pairs, orphans))
}

/// Decide which complete pairs stay under `max_bytes`.
///
/// Keeps a **prefix of the newest pairs** only: walk newest → oldest, accumulate
/// until the next pair would exceed the budget, then delete that pair and all older ones.
/// Always keeps the single newest pair if any exist (even if it alone exceeds the budget),
/// so the catalog never becomes empty of valid pairs due to one large save.
pub fn plan_retention(pairs: Vec<SavePair>, orphans: Vec<PathBuf>, max_bytes: u64) -> CleanPlan {
    let bytes_before = pairs.iter().map(|p| p.total_size()).sum::<u64>()
        + orphans
            .iter()
            .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
            .sum::<u64>();

    let mut keep = Vec::new();
    let mut delete = Vec::new();
    let mut used: u64 = 0;
    let mut over_budget = false;

    for (idx, pair) in pairs.into_iter().enumerate() {
        let size = pair.total_size();
        if over_budget {
            delete.push(pair);
            continue;
        }
        if keep.is_empty() && idx == 0 {
            // Guarantee at least the newest pair.
            keep.push(pair);
            used = used.saturating_add(size);
            if used > max_bytes {
                over_budget = true;
            }
            continue;
        }
        if used.saturating_add(size) <= max_bytes {
            used = used.saturating_add(size);
            keep.push(pair);
        } else {
            over_budget = true;
            delete.push(pair);
        }
    }

    CleanPlan {
        keep,
        delete,
        orphans,
        bytes_before,
    }
}

/// Apply a plan: delete orphan singles and pairs outside the budget.
pub fn apply_plan(plan: &CleanPlan, dry_run: bool) -> Result<CleanReport> {
    let mut report = CleanReport {
        pairs_found: plan.keep.len() + plan.delete.len(),
        bytes_before: plan.bytes_before,
        ..Default::default()
    };

    for path in &plan.orphans {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        report.orphan_files.push(name.clone());
        if !dry_run {
            fs::remove_file(path)
                .with_context(|| format!("delete orphan {}", path.display()))?;
        }
        report.orphans_removed += 1;
    }

    for pair in &plan.delete {
        report.deleted.push(pair.base_name.clone());
        if !dry_run {
            fs::remove_file(&pair.ess_path)
                .with_context(|| format!("delete {}", pair.ess_path.display()))?;
            fs::remove_file(&pair.skse_path)
                .with_context(|| format!("delete {}", pair.skse_path.display()))?;
        }
        report.pairs_deleted += 1;
    }

    for pair in &plan.keep {
        report.kept.push(pair.base_name.clone());
        report.pairs_kept += 1;
    }

    report.bytes_after = if dry_run {
        plan.keep.iter().map(|p| p.total_size()).sum()
    } else {
        plan.keep
            .iter()
            .filter_map(|p| {
                let e = fs::metadata(&p.ess_path).ok()?.len();
                let s = fs::metadata(&p.skse_path).ok()?.len();
                Some(e + s)
            })
            .sum()
    };

    Ok(report)
}

/// Full clean pipeline for a catalog.
pub fn clean_catalog(catalog: &Path, max_bytes: u64, dry_run: bool) -> Result<CleanReport> {
    let (pairs, orphans) = scan_root_pairs(catalog)?;
    let plan = plan_retention(pairs, orphans, max_bytes);
    apply_plan(&plan, dry_run)
}

pub fn format_report(report: &CleanReport) -> String {
    let before_mb = report.bytes_before as f64 / (1024.0 * 1024.0);
    let after_mb = report.bytes_after as f64 / (1024.0 * 1024.0);
    format!(
        "pairs={} kept={} deleted={} orphans_removed={} size={:.2}MB->{:.2}MB",
        report.pairs_found,
        report.pairs_kept,
        report.pairs_deleted,
        report.orphans_removed,
        before_mb,
        after_mb
    )
}

pub fn now_stamp() -> String {
    let now: DateTime<Local> = Local::now();
    now.format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::thread;
    use std::time::Duration;
    use tempfile::tempdir;

    fn write_file(path: &Path, bytes: usize) {
        let mut f = fs::File::create(path).unwrap();
        f.write_all(&vec![0u8; bytes]).unwrap();
    }

    fn touch_pair(dir: &Path, name: &str, ess_sz: usize, skse_sz: usize) {
        write_file(&dir.join(format!("{name}.ess")), ess_sz);
        write_file(&dir.join(format!("{name}.skse")), skse_sz);
        // Ensure distinct mtimes between successive pairs.
        thread::sleep(Duration::from_millis(15));
    }

    #[test]
    fn ignores_subfolder_files() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "root_save", 100, 50);
        let sub = dir.path().join("nested");
        fs::create_dir(&sub).unwrap();
        write_file(&sub.join("hidden.ess"), 999);
        write_file(&sub.join("hidden.skse"), 999);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].base_name, "root_save");
        assert!(orphans.is_empty());
    }

    #[test]
    fn only_ess_and_skse_processed() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "game", 10, 10);
        write_file(&dir.path().join("notes.txt"), 500);
        write_file(&dir.path().join("photo.jpg"), 500);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert_eq!(pairs.len(), 1);
        assert!(orphans.is_empty());
    }

    #[test]
    fn orphan_ess_without_skse() {
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("lonely.ess"), 20);
        touch_pair(dir.path(), "ok", 10, 10);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(orphans.len(), 1);
        assert!(orphans[0].ends_with("lonely.ess"));
    }

    #[test]
    fn orphan_skse_without_ess() {
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("cosave_only.skse"), 20);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert!(pairs.is_empty());
        assert_eq!(orphans.len(), 1);
    }

    #[test]
    fn keeps_newest_under_budget() {
        let dir = tempdir().unwrap();
        // Older pair first (sleep between writes).
        touch_pair(dir.path(), "old", 100, 100); // 200
        touch_pair(dir.path(), "mid", 100, 100); // 200
        touch_pair(dir.path(), "new", 100, 100); // 200

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert_eq!(pairs.len(), 3);
        // Budget fits two newest pairs (400 bytes).
        let plan = plan_retention(pairs, orphans, 400);
        assert_eq!(plan.keep.len(), 2);
        assert_eq!(plan.delete.len(), 1);
        assert_eq!(plan.keep[0].base_name, "new");
        assert_eq!(plan.keep[1].base_name, "mid");
        assert_eq!(plan.delete[0].base_name, "old");
    }

    #[test]
    fn prefix_only_does_not_skip_middle_pair() {
        let dir = tempdir().unwrap();
        // old small, mid large, new medium — once mid doesn't fit after new, old is also dropped.
        touch_pair(dir.path(), "old", 10, 10); // 20
        touch_pair(dir.path(), "mid", 80, 80); // 160
        touch_pair(dir.path(), "new", 50, 50); // 100

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        // Budget 150: keep new (100); mid would be 260 → drop mid and all older.
        let plan = plan_retention(pairs, orphans, 150);
        assert_eq!(plan.keep.len(), 1);
        assert_eq!(plan.keep[0].base_name, "new");
        assert_eq!(plan.delete.len(), 2);
        let deleted: Vec<_> = plan.delete.iter().map(|p| p.base_name.as_str()).collect();
        assert!(deleted.contains(&"mid"));
        assert!(deleted.contains(&"old"));
    }

    #[test]
    fn always_keeps_newest_pair_even_if_over_budget() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "huge", 5000, 5000);
        touch_pair(dir.path(), "tiny", 10, 10);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        // Budget smaller than either pair total for huge; newest is tiny.
        let plan = plan_retention(pairs, orphans, 5);
        assert_eq!(plan.keep.len(), 1);
        assert_eq!(plan.keep[0].base_name, "tiny");
    }

    #[test]
    fn never_breaks_ess_skse_pair_on_delete() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "a", 100, 50);
        touch_pair(dir.path(), "b", 100, 50);

        let report = clean_catalog(dir.path(), 150, false).unwrap();
        assert_eq!(report.pairs_kept, 1);
        assert_eq!(report.pairs_deleted, 1);

        // Surviving pair must still have both files.
        let kept = &report.kept[0];
        assert!(dir.path().join(format!("{kept}.ess")).exists());
        assert!(dir.path().join(format!("{kept}.skse")).exists());

        let deleted = &report.deleted[0];
        assert!(!dir.path().join(format!("{deleted}.ess")).exists());
        assert!(!dir.path().join(format!("{deleted}.skse")).exists());
    }

    #[test]
    fn dry_run_does_not_delete() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "a", 100, 100);
        touch_pair(dir.path(), "b", 100, 100);

        let report = clean_catalog(dir.path(), 100, true).unwrap();
        assert_eq!(report.pairs_deleted, 1);
        assert!(dir.path().join("a.ess").exists() || dir.path().join("b.ess").exists());
        // Both pairs still on disk.
        assert!(dir.path().join("a.ess").exists());
        assert!(dir.path().join("b.ess").exists());
    }

    #[test]
    fn removes_orphans() {
        let dir = tempdir().unwrap();
        touch_pair(dir.path(), "ok", 10, 10);
        write_file(&dir.path().join("broken.ess"), 50);

        let report = clean_catalog(dir.path(), 1024 * 1024, false).unwrap();
        assert_eq!(report.orphans_removed, 1);
        assert!(!dir.path().join("broken.ess").exists());
        assert!(dir.path().join("ok.ess").exists());
        assert!(dir.path().join("ok.skse").exists());
    }

    #[test]
    fn case_insensitive_extensions() {
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("Save.ESS"), 10);
        write_file(&dir.path().join("Save.SKSE"), 10);

        let (pairs, orphans) = scan_root_pairs(dir.path()).unwrap();
        assert_eq!(pairs.len(), 1);
        assert!(orphans.is_empty());
        assert_eq!(pairs[0].base_name, "Save");
    }
}
