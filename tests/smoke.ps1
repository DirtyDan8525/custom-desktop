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

$theme = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
Write-Host "transparency effects were: $((Get-ItemProperty $theme -ErrorAction SilentlyContinue).EnableTransparency)"
Set-ItemProperty $theme EnableTransparency 1 -Type DWord
Start-Process $app
Wait-Until "the app and its guard start" { (Guard) -and (Log-Has desktop "started") }
Wait-Until "a settings file is created" { Test-Path "$data/settings.toml" }
Start-Sleep 2

Set-Content "$data/settings.toml" "[dock]`ngap = 20"
Wait-Until "a settings change is picked up" { Log-Has desktop "settings changed" }
Set-Content "$data/settings.toml" "gap = = oops"
Wait-Until "a broken settings file is reported" { Log-Has desktop "keeping the old settings" }
if (-not (Desktop)) { throw "a broken settings file closed the app" }

# A real window, and real clicks on the dock.
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Ui {
  public struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr w);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(150); mouse_event(2,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4,0,0,0,IntPtr.Zero); }
}
"@
[Ui]::SetProcessDPIAware() | Out-Null
function Dock { [Ui]::FindWindowW("CustomDesktop.Dock", "Dock") }
function Dock-Rect { $r = New-Object Ui+Rect; [Ui]::GetWindowRect((Dock), [ref]$r) | Out-Null; $r }
function Screenshot([string]$Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object Drawing.Bitmap $b.Width, $b.Height
    try { [Drawing.Graphics]::FromImage($image).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size); New-Item -ItemType Directory -Force shots | Out-Null; $image.Save("$PWD/shots/$Name.png"); $d = Dock-Rect; $c = $image.Clone([Drawing.Rectangle]::FromLTRB([Math]::Max(0, $d.L - 60), [Math]::Max(0, $d.T - 40), [Math]::Min($b.Width, $d.R + 60), $b.Height), $image.PixelFormat); $m = New-Object IO.MemoryStream; $c.Save($m, [Drawing.Imaging.ImageFormat]::Png); Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))" } catch { Write-Host "no screenshot: $_" }
}
Wait-Until "the dock window exists" { (Dock) -ne [IntPtr]::Zero }
$before = Dock-Rect
$form = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.Text = 'Dock test window'; `$f.StartPosition = 'Manual'; `$f.Location = '80,80'; [Windows.Forms.Application]::Run(`$f)"
function Test-Window { [Ui]::FindWindowW([NullString]::Value, "Dock test window") }
Wait-Until "a test window opens" { (Test-Window) -ne [IntPtr]::Zero }
Wait-Until "the dock grows for it" { $r = Dock-Rect; [Ui]::IsWindowVisible((Dock)) -and ($r.R - $r.L) -gt ($before.R - $before.L) }
Start-Sleep 1
$r = Dock-Rect
Write-Host "dock at $($r.L),$($r.T) size $($r.R - $r.L)x$($r.B - $r.T)"
Screenshot "dock"
$x = $r.R - 24; $y = [int](($r.T + $r.B) / 2)
[Ui]::Click($x, $y); Start-Sleep 1
if (-not [Ui]::IsIconic((Test-Window))) { [Ui]::Click($x, $y) }
Wait-Until "clicking its icon minimizes it" { [Ui]::IsIconic((Test-Window)) }
Start-Sleep 1
[Ui]::Click($x, $y)
Wait-Until "clicking again brings it back" { -not [Ui]::IsIconic((Test-Window)) }
Start-Sleep 1
Screenshot "dock-hover"
Stop-Process -Id $form.Id -Force
Wait-Until "the dock shrinks when it closes" { $n = Dock-Rect; ($n.R - $n.L) -lt ($r.R - $r.L) }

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
