# Remove the daily scheduled task for ESS-SKSE-Cleaner.

$ErrorActionPreference = "Continue"
$taskName = "ESS-SKSE-Cleaner ($env:USERNAME)"

try {
    Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction Stop
    Write-Host "Removed scheduled task '$taskName'."
} catch {
    Write-Host "Task '$taskName' not found or could not be removed: $($_.Exception.Message)"
}
