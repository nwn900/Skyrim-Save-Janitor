# ESS/SKSE Cleaner

Windows **GUI** app (egui) that keeps Skyrim save **pairs** under a size budget. Double-click the exe to open the window.

## What it does

1. Points at a **catalog** (folder) you configure — typically your Skyrim `Saves` directory.
2. Looks **only at files in that folder’s root**. Anything inside subfolders is ignored.
3. Considers only `*.ess` and `*.skse`.
4. Treats matching basenames as a pair (`MySave.ess` + `MySave.skse`).  
   Every kept ESS always keeps its matching SKSE; pairs are deleted together.
5. Sorts complete pairs by newest modification time and **keeps the newest ones** until a configurable **megabyte limit** is reached.
6. Removes orphan singles (ESS without SKSE or vice versa).
7. Can run **every day** via Task Scheduler and **self-update** from GitHub Releases (LibreWolf WinUpdater-style).

## Build

```powershell
cd C:\Users\micha\Projects\ess-skse-cleaner
cargo test
cargo build --release
```

Binary: `target\release\ess-skse-cleaner.exe`

## Quick start (GUI)

```powershell
# Opens the dark settings window (default when launched with no args)
.\target\release\ess-skse-cleaner.exe
```

In the UI:

1. **Browse…** to your Skyrim `Saves` folder  
2. Set **Keep at most N MB**  
3. Optionally enable the **daily scheduled task** checkbox  
4. **Dry run** to preview, then **Clean now**

## Headless / Task Scheduler

CLI subcommands still work for automation (no window):

```powershell
.\target\release\ess-skse-cleaner.exe init --catalog "D:\Games\Skyrim\Saves" --max-mb 512
.\target\release\ess-skse-cleaner.exe run --dry-run
.\target\release\ess-skse-cleaner.exe run
.\target\release\ess-skse-cleaner.exe scheduled
.\target\release\ess-skse-cleaner.exe create-task
```

## Config (`ess-skse-cleaner.toml`)

Resolved next to the executable when writable, otherwise under  
`%AppData%\ess-skse-cleaner\ess-skse-cleaner.toml` (same idea as WinUpdater’s AppData copy).

```toml
[settings]
catalog = "D:\\Games\\Skyrim\\Saves"
max_mb = 512
update_self = true
update_repo = "example/ess-skse-cleaner"
# work_dir = "D:\\Temp"

[log]
# filled automatically after runs
```

| Setting       | Meaning                                              |
|---------------|------------------------------------------------------|
| `catalog`     | Folder whose **root** is scanned                     |
| `max_mb`      | Keep newest complete pairs under this total size     |
| `update_self` | On run, check GitHub for a newer build (`true`/`false`) |
| `update_repo` | `owner/repo` for Releases API                        |
| `work_dir`    | Optional download directory (default: system temp)   |

Override repo without editing the file: env `ESS_SKSE_CLEANER_REPO=owner/repo`.

## Commands

| Command | Purpose |
|---------|---------|
| `run` | Clean now (default) |
| `scheduled` | Same as run; used by Task Scheduler |
| `create-task` / `remove-task` / `task-status` | Daily task management |
| `check-update` / `self-update` | GitHub release check / install |
| `init` / `show-config` | Config bootstrap / inspect |
| `--dry-run` | Plan only, no deletes |
| `--no-update` | Skip self-update for this invocation |
| `--config PATH` | Use a specific config file |

## Update mechanism (WinUpdater-like)

- Settings + log live in a local config file (TOML instead of INI).
- Optional **self-update**: query `https://api.github.com/repos/{update_repo}/releases/latest`, compare versions, download `.exe` or `.zip`, verify `.sha256` when present, rename the running binary to `.exe.bak`, install the new file.
- **Scheduled task** runs `ess-skse-cleaner.exe --scheduled` daily (default 03:30).
- PowerShell helpers in `scripts/` mirror WinUpdater’s Create/Remove task scripts.
- Update failures never abort a scheduled clean; they are logged under `[log]`.

Publish releases with an asset named like `ess-skse-cleaner-windows-x86_64.exe` (and optional `*.sha256`).

## Pair rules

- Root only — nested folders are never touched.
- Incomplete pairs are removed as orphans so an ESS is never left without its SKSE counterpart after a clean.
- If the newest pair alone exceeds `max_mb`, it is still kept so the catalog is never emptied of a valid pair by one large save.

## License

MIT
