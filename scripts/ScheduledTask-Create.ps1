# Create a daily scheduled task for ESS-SKSE-Cleaner (LibreWolf WinUpdater-style helper).
# Run from the folder that contains ess-skse-cleaner.exe, or pass -ExePath.

param(
    [string]$ExePath = (Join-Path $PSScriptRoot "..\target\release\ess-skse-cleaner.exe"),
    [string]$Time = "03:30"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $ExePath)) {
    # Fall back to script directory / current directory
    $candidates = @(
        (Join-Path $PSScriptRoot "ess-skse-cleaner.exe"),
        (Join-Path (Get-Location) "ess-skse-cleaner.exe"),
        $ExePath
    )
    $found = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $found) {
        Write-Error "ess-skse-cleaner.exe not found. Build with 'cargo build --release' or pass -ExePath."
    }
    $ExePath = (Resolve-Path -LiteralPath $found).Path
} else {
    $ExePath = (Resolve-Path -LiteralPath $ExePath).Path
}

$taskName = "ESS-SKSE-Cleaner ($env:USERNAME)"
$action = New-ScheduledTaskAction -Execute $ExePath -Argument "--scheduled"
$trigger = New-ScheduledTaskTrigger -Daily -At $Time
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited

Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Write-Host "Created scheduled task '$taskName' daily at $Time."
Write-Host "Executable: $ExePath --scheduled"
