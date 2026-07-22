# Skyrim Save Folder Janitor

Windows **GUI** app (egui) that keeps Skyrim save **pairs** under a size budget.
Double-click the exe to open the window.

**Formerly ESS/SKSE Cleaner.**

## What it does

1. Points at a **catalog** (folder) you configure — typically your Skyrim `Saves` directory.
2. Looks **only at files in that folder's root**. Anything inside subfolders is ignored.
3. Considers only `*.ess` and `*.skse`.
4. Treats matching basenames as a pair (`MySave.ess` + `MySave.skse`).  
   Every kept ESS always keeps its matching SKSE; pairs are deleted together.
5. Sorts complete pairs by newest modification time and **keeps the newest ones** until a configurable **megabyte limit** is reached.
6. Removes orphan singles (ESS without SKSE or vice versa).
7. Runs **every day** via Task Scheduler at your chosen hour.

## Build

```powershell
cd C:\Users\micha\Desktop\Projects\ess-skse-cleaner
cargo test
cargo build --release
```

Binary: `target\release\Skyrim-Save-Janitor.exe`

## Quick start (GUI)

```powershell
.\target\release\Skyrim-Save-Janitor.exe
```

In the UI:

1. **Browse…** to your Skyrim `Saves` folder  
2. Set **Keep at most N MB**  
3. Optionally enable the **daily scheduled task** and set the run time  
4. **Dry run** to preview, then **Clean now**

## Headless / Task Scheduler

CLI subcommands still work for automation (no window):

```powershell
.\target\release\Skyrim-Save-Janitor.exe init --catalog "D:\Games\Skyrim\Saves" --max-mb 512
.\target\release\Skyrim-Save-Janitor.exe run --dry-run
.\target\release\Skyrim-Save-Janitor.exe run
.\target\release\Skyrim-Save-Janitor.exe scheduled
.\target\release\Skyrim-Save-Janitor.exe create-task
```

## Config (`ess-skse-cleaner.toml`)

Resolved next to the executable when writable, otherwise under  
`%AppData%\ess-skse-cleaner\ess-skse-cleaner.toml`.

```toml
[settings]
catalog = "D:\\Games\\Skyrim\\Saves"
max_mb = 512

[log]
# filled automatically after runs
```

| Setting       | Meaning                                              |
|---------------|------------------------------------------------------|
| `catalog`     | Folder whose **root** is scanned                     |
| `max_mb`      | Keep newest complete pairs under this total size     |
| `schedule_hour` | Hour of day (0.0–23.75) for the daily scheduled task |

## Commands

| Command | Purpose |
|---------|---------|
| `run` | Clean now |
| `scheduled` | Same as run; used by Task Scheduler |
| `create-task` / `remove-task` / `task-status` | Daily task management |
| `init` / `show-config` | Config bootstrap / inspect |
| `--dry-run` | Plan only, no deletes |
| `--config PATH` | Use a specific config file |

## Pair rules

- Root only — nested folders are never touched.
- Incomplete pairs are removed as orphans so an ESS is never left without its SKSE counterpart after a clean.
- If the newest pair alone exceeds `max_mb`, it is still kept so the catalog is never emptied of a valid pair by one large save.

## License

MIT
