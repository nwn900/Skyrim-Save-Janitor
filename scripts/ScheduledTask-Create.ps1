# Create a daily scheduled task for Skyrim Save Janitor (LibreWolf WinUpdater-style helper).
# Run from the folder that contains Skyrim-Save-Janitor.exe, or pass -ExePath.

param(
    [string]$ExePath = (Join-Path $PSScriptRoot "..\target\release\Skyrim-Save-Janitor.exe"),
    [string]$Time = "03:30"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $ExePath)) {
    # Fall back to script directory / current directory
    $candidates = @(
        (Join-Path $PSScriptRoot "Skyrim-Save-Janitor.exe"),
        (Join-Path (Get-Location) "Skyrim-Save-Janitor.exe"),
        $ExePath
    )
    $found = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $found) {
        Write-Error "Skyrim-Save-Janitor.exe not found. Build with 'cargo build --release' or pass -ExePath."
    }
    $ExePath = (Resolve-Path -LiteralPath $found).Path
} else {
    $ExePath = (Resolve-Path -LiteralPath $ExePath).Path
}

$taskName = "Skyrim Save Janitor ($env:USERNAME)"
$action = New-ScheduledTaskAction -Execute $ExePath -Argument "--scheduled"
$trigger = New-ScheduledTaskTrigger -Daily -At $Time
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited

Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Write-Host "Created scheduled task '$taskName' daily at $Time."
Write-Host "Executable: $ExePath --scheduled"
