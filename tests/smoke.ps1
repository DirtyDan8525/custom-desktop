# Runs the real programs: start, change settings, crash, recover, quit.
param([string]$Bin = "target/release")
$ErrorActionPreference = "Stop"
$app = Join-Path $Bin "custom-desktop.exe"
$env:LOCALAPPDATA = Join-Path ([IO.Path]::GetTempPath()) "cd-smoke-$PID"
$data = Join-Path $env:LOCALAPPDATA "CustomDesktop-data"
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null

function Wait-Until([string]$What, [scriptblock]$Check) {
    foreach ($i in 1..80) {
        if (& $Check) { Write-Host "ok  $What"; return }
        Start-Sleep -Milliseconds 250
    }
    Get-ChildItem $data -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_ }
    throw "timed out: $What"
}
function Desktop { Get-Process custom-desktop -ErrorAction SilentlyContinue }
function Guard { Get-Process custom-desktop-guard -ErrorAction SilentlyContinue }
function Log-Has([string]$Name, [string]$Text) {
    $file = Join-Path $data "$Name.log"
    (Test-Path $file) -and (Select-String -Path $file -SimpleMatch $Text -Quiet)
}

Start-Process $app
Wait-Until "the app and its guard start" { (Guard) -and (Log-Has desktop "started") }
Wait-Until "a settings file is created" { Test-Path "$data/settings.toml" }
Start-Sleep 2

Set-Content "$data/settings.toml" "[dock]`ngap = 20"
Wait-Until "a settings change is picked up" { Log-Has desktop "settings changed" }
Set-Content "$data/settings.toml" "gap = = oops"
Wait-Until "a broken settings file is reported" { Log-Has desktop "keeping the old settings" }
if (-not (Desktop)) { throw "a broken settings file closed the app" }

$first = (Desktop).Id
Set-Content "$data/taskbar-hidden" "appbar-state=2"
Stop-Process -Id $first -Force
Wait-Until "the guard brings the taskbar back after a crash" { -not (Test-Path "$data/taskbar-hidden") }
Wait-Until "the guard restarts the app" { (Desktop) -and (Desktop).Id -ne $first }
Start-Sleep 2

$now = Desktop
$now.Refresh(); $cpu = $now.TotalProcessorTime.TotalMilliseconds
Start-Sleep 5
$now.Refresh()
Write-Host ("idle: app {0:n1} MB, guard {1:n1} MB private, {2:n0} ms CPU in 5 s" -f ($now.PrivateMemorySize64 / 1MB), ((Guard).PrivateMemorySize64 / 1MB), ($now.TotalProcessorTime.TotalMilliseconds - $cpu))

Start-Process $app -ArgumentList "--quit" -Wait
Wait-Until "quit closes the app and the guard" { -not (Desktop) -and -not (Guard) }
