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
    if (Get-Command Screenshot -ErrorAction SilentlyContinue) { Show-Windows; Screenshot "failed" }
    throw "timed out: $What"
}
function Show-Windows {
    $r = Dock-Rect
    Write-Host "dock at $($r.L),$($r.T) to $($r.R),$($r.B), visible: $([Ui]::IsWindowVisible((Dock)))"
    Get-Process | Where-Object { $_.MainWindowHandle -ne 0 } | ForEach-Object {
        $r = New-Object Ui+Rect; [Ui]::GetWindowRect($_.MainWindowHandle, [ref]$r) | Out-Null
        Write-Host "window of $($_.Name) at $($r.L),$($r.T) to $($r.R),$($r.B), minimized: $([Ui]::IsIconic($_.MainWindowHandle))"
    }
}
function Desktop { Get-Process custom-desktop -ErrorAction SilentlyContinue }
function Guard { Get-Process custom-desktop-guard -ErrorAction SilentlyContinue }
function Log-Has([string]$Name, [string]$Text) {
    $file = Join-Path $data "$Name.log"
    (Test-Path $file) -and (Select-String -Path $file -SimpleMatch $Text -Quiet)
}

# This machine has next to no apps in its Start menu, so it gets some while ours is running.
function Add-Apps {
    $shell = New-Object -ComObject WScript.Shell
    $folder = Join-Path $env:APPDATA "Microsoft/Windows/Start Menu/Programs"
    New-Item -ItemType Directory -Force $folder | Out-Null
    foreach ($app in "Notepad=notepad", "Character Map=charmap", "Calculator=calc", "Task Manager=taskmgr", "Registry Editor=regedt32", "Resource Monitor=resmon", "System Information=msinfo32", "Disk Cleanup=cleanmgr", "Magnifier=magnify", "On-Screen Keyboard=osk", "Snipping Tool=snippingtool", "Remote Desktop Connection=mstsc", "Windows Explorer=explorer", "System Configuration=msconfig", "Performance Monitor=perfmon", "Volume Mixer=sndvol") {
        $name, $file = $app -split "="
        $path = "$env:SystemRoot\System32\$file.exe", "$env:SystemRoot\$file.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($path) { $link = $shell.CreateShortcut("$folder\$name.lnk"); $link.TargetPath = $path; $link.Save() }
    }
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
  public struct Point { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w, ref Point p);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr w, int how);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr w);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] static extern bool SystemParametersInfoW(int a, int b, out Rect r, int f);
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool Put(int a, int b, IntPtr on, int f);
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool Get(int a, int b, out int on, int f);
  public static bool Animations() { int on; Get(0x1042, 0, out on, 0); return on != 0; }
  public static void Animate(bool on) { Put(0x1043, 0, (IntPtr)(on ? 1 : 0), 0); }
  public static int FreeBottom() { Rect r; SystemParametersInfoW(48, 0, out r, 0); return r.B; }
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct Mode {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device; public short V1, V2, Size, Extra; public int Fields, X, Y, Turn, Fixed; public short Color, Duplex, YRes, TT, Collate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Form; public short Log; public int Bits, Width, Height, Flags, Hz, A, B, C, D, E, F, G, H; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int ChangeDisplaySettingsW(ref Mode m, int f);
  public static int Resolution(int w, int h) { var m = new Mode(); m.Size = (short)Marshal.SizeOf(typeof(Mode)); m.Width = w; m.Height = h; m.Fields = 0x180000; return ChangeDisplaySettingsW(ref m, 0); }
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  public static void RightClick(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(150); mouse_event(8,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(16,0,0,0,IntPtr.Zero); }
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  public static void Key(byte k) { keybd_event(k, 0, 0, IntPtr.Zero); System.Threading.Thread.Sleep(60); keybd_event(k, 0, 2, IntPtr.Zero); }
  public static void Wheel(int steps) { mouse_event(0x800,0,0,steps * 120,IntPtr.Zero); }
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(150); mouse_event(2,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4,0,0,0,IntPtr.Zero); }
}
"@
[Ui]::SetProcessDPIAware() | Out-Null
function Dock { [Ui]::FindWindowW("CustomDesktop.Dock", "Dock") }
function Dock-Rect { $r = New-Object Ui+Rect; [Ui]::GetWindowRect((Dock), [ref]$r) | Out-Null; $r }
function Notch { [Ui]::FindWindowW("CustomDesktop.Notch", "Notch") }
function Notch-Rect { $r = New-Object Ui+Rect; [Ui]::GetWindowRect((Notch), [ref]$r) | Out-Null; $r }
function Notch-High { $r = Notch-Rect; $r.B - $r.T }
function Notch-InPlace { $r = Notch-Rect; $b = [Ui]::GetSystemMetrics(0); $r.T -eq 0 -and $r.R -gt $r.L -and [Math]::Abs($r.L + $r.R - $b) -le 2 }
function Notch-Shot([string]$Name) {
    try {
        $w = [Ui]::GetSystemMetrics(0); $image = New-Object Drawing.Bitmap 620, 480
        [Drawing.Graphics]::FromImage($image).CopyFromScreen([int]($w / 2) - 310, 0, 0, 0, $image.Size)
        $m = New-Object IO.MemoryStream; $image.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no screenshot: $_" }
}
# The notch and the dock right below each other, to see whether they fit together.
function Family-Shot([string]$Name, [int]$High) {
    try {
        $d = Dock-Rect; $w = [Ui]::GetSystemMetrics(0); $x = [int]($w / 2) - 310; $low = $d.B - $d.T + 16
        $image = New-Object Drawing.Bitmap 620, ($High + $low); $g = [Drawing.Graphics]::FromImage($image)
        $g.CopyFromScreen($x, 0, 0, 0, (New-Object Drawing.Size 620, $High))
        $g.CopyFromScreen($x, $d.T - 8, 0, $High, (New-Object Drawing.Size 620, $low))
        $m = New-Object IO.MemoryStream; $image.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no screenshot: $_" }
}
# What moves, as a few pictures below each other.
function Frames([string]$Name, $Place) {
    try {
        $w = $Place.R - $Place.L + 80; $h = $Place.B - $Place.T + 20; $count = 8
        $image = New-Object Drawing.Bitmap $w, ($h * $count); $g = [Drawing.Graphics]::FromImage($image)
        $times = foreach ($i in 0..($count - 1)) { $g.CopyFromScreen($Place.L - 40, $Place.T - 20, 0, $h * $i, (New-Object Drawing.Size $w, $h)); [Environment]::TickCount; Start-Sleep -Milliseconds 40 }
        $m = New-Object IO.MemoryStream; $image.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "$Name after $(($times | ForEach-Object { $_ - $times[0] }) -join ', ') ms"
        Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no frames: $_" }
}
function Screenshot([string]$Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object Drawing.Bitmap $b.Width, $b.Height
    try { [Drawing.Graphics]::FromImage($image).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size); New-Item -ItemType Directory -Force shots | Out-Null; $image.Save("$PWD/shots/$Name.png"); $d = Dock-Rect; $c = $image.Clone([Drawing.Rectangle]::FromLTRB([Math]::Max(0, $d.L - 60), [Math]::Max(0, $d.T - 40), [Math]::Min($b.Width, $d.R + 60), $b.Height), $image.PixelFormat); $m = New-Object IO.MemoryStream; $c.Save($m, [Drawing.Imaging.ImageFormat]::Png); Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))" } catch { Write-Host "no screenshot: $_" }
}
Wait-Until "the dock window exists" { (Dock) -ne [IntPtr]::Zero }
# Windows that are already there may lie where the dock goes.
Show-Windows
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Name -notin "explorer", "custom-desktop" } | ForEach-Object { [Ui]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
Wait-Until "the dock is there when nothing is in its way" { [Ui]::IsWindowVisible((Dock)) }
Start-Sleep 1
$before = Dock-Rect
$animated = [Ui]::Animations()
[Ui]::Animate($true)
Write-Host "animations were on: $animated, now: $([Ui]::Animations())"
$form = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.Text = 'Dock test window'; `$f.StartPosition = 'Manual'; `$f.Location = '80,80'; [Windows.Forms.Application]::Run(`$f)"
function Test-Window { [Ui]::FindWindowW([NullString]::Value, "Dock test window") }
Wait-Until "a test window opens" { (Test-Window) -ne [IntPtr]::Zero }
Frames "frames-enter" $before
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
# A maximized window uses the whole screen, and the dock gets out of its way.
$wide = [Ui]::GetSystemMetrics(0); $tall = [Ui]::GetSystemMetrics(1); $middle = [int]($wide / 2)
function Dock-Out { [Ui]::IsWindowVisible((Dock)) }
[Ui]::SetCursorPos(200, 200) | Out-Null
Start-Sleep 1
if (-not (Dock-Out)) { throw "the dock hides although nothing is in its way" }
$free = [Ui]::FreeBottom()
Write-Host "screen $($wide)x$tall, free down to $free"
[Ui]::ShowWindow((Test-Window), 3) | Out-Null
Frames "frames-away" $r
Wait-Until "the dock slides away for a maximized window" { -not (Dock-Out) }
Start-Sleep 1
if (Dock-Out) { throw "the dock did not stay away" }
Screenshot "dock-away"
[Ui]::SetCursorPos(300, $tall - 1) | Out-Null
Frames "frames-back" $r
Wait-Until "touching the edge brings it back" { Dock-Out }
[Ui]::SetCursorPos($middle, $r.T + 30) | Out-Null
Start-Sleep 2
if (-not (Dock-Out)) { throw "the dock left while the mouse was on it" }
Screenshot "dock-over-window"
[Ui]::SetCursorPos(200, 200) | Out-Null
Wait-Until "it leaves again after the mouse" { -not (Dock-Out) }
[Ui]::ShowWindow((Test-Window), 9) | Out-Null
Wait-Until "it comes back when there is room" { Dock-Out }
Start-Sleep 1
[Ui]::Animate($false)
[Ui]::ShowWindow((Test-Window), 3) | Out-Null
Frames "frames-animations-off" $r
Wait-Until "it also hides without animations" { -not (Dock-Out) }
[Ui]::ShowWindow((Test-Window), 9) | Out-Null
Wait-Until "and comes back" { Dock-Out }
[Ui]::Animate($true)

# The Start menu.
Set-Content "$data/settings.toml" "[start]`nwindows_key = true"
Start-Sleep 2
function Dock-High { $d = Dock-Rect; $d.B - $d.T }
function Menu-Open { (Dock-High) -gt 300 }
function Menu-Closed { (Dock-High) -lt 150 }
$half = [int](((Dock-High) - 12) / 2)
# The dock does not move when the menu opens around it.
function Start-Click { $d = Dock-Rect; if (Menu-Closed) { $script:button = $d.L + $half }; [Ui]::Click($script:button, $d.B - 12 - $half); [Ui]::SetCursorPos(5, 300) | Out-Null }
function Type-Keys([string]$Keys) { [Windows.Forms.SendKeys]::SendWait($Keys); Start-Sleep -Milliseconds 700 }
function Front-Name { $w = [Ui]::GetForegroundWindow(); (Get-Process | Where-Object { $_.MainWindowHandle -eq $w } | Select-Object -First 1).Name }
# What moves over a bigger area, each picture at a third of its size.
function Small-Frames([string]$Name) {
    $size = New-Object Drawing.Size 760, 700; $top = [Math]::Max(0, $tall - 700); $shots = @(); $times = @()
    foreach ($i in 0..8) { $b = New-Object Drawing.Bitmap 760, 700; [Drawing.Graphics]::FromImage($b).CopyFromScreen($middle - 380, $top, 0, 0, $size); $shots += $b; $times += [Environment]::TickCount; Start-Sleep -Milliseconds 15 }
    $image = New-Object Drawing.Bitmap 1140, 1050; $g = [Drawing.Graphics]::FromImage($image)
    foreach ($i in 0..8) { $g.DrawImage($shots[$i], ($i % 3) * 380, [Math]::Floor($i / 3) * 350, 380, 350) }
    $m = New-Object IO.MemoryStream; $image.Save($m, [Drawing.Imaging.ImageFormat]::Png)
    Write-Host "$Name after $(($times | ForEach-Object { $_ - $times[0] }) -join ', ') ms"
    Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
}
Write-Host "Windows lists $((Get-StartApps).Count) apps"
Add-Apps
Wait-Until "Windows lists the new apps" { (Get-StartApps).Name -contains "Notepad" }
Write-Host "Windows lists $((Get-StartApps).Count) apps"
Wait-Until "the Start menu notices them" { [int]((Select-String "$data/desktop.log" -Pattern 'Start menu: (\d+) apps').Matches | Select-Object -Last 1).Groups[1].Value -gt 10 }
[Ui]::Click(200, 95)
Start-Sleep 1
$front = [Ui]::GetForegroundWindow()
Start-Click
Small-Frames "frames-start"
Wait-Until "the button opens the Start menu" { Menu-Open }
Start-Sleep 1
Screenshot "start-welcome"
if ([Ui]::GetForegroundWindow() -ne (Dock)) { throw "the Start menu did not get the keyboard" }
Type-Keys "disp"
Screenshot "start-search"
Type-Keys "zzzz"
Screenshot "start-nothing"
Type-Keys "{ESC}"
if (-not (Menu-Open)) { throw "Escape should clear the text first" }
Type-Keys "{ESC}"
Wait-Until "Escape closes it" { Menu-Closed }
if ([Ui]::GetForegroundWindow() -ne $front) { throw "the keyboard did not go back to the window before" }
Start-Click
Wait-Until "it opens again" { Menu-Open }
Start-Click
Wait-Until "the button closes it too" { Menu-Closed }
[Ui]::Key(0x5B)
Wait-Until "the Windows key opens it" { Menu-Open }
Start-Sleep 1
if ([Ui]::GetForegroundWindow() -ne (Dock)) { throw "the Windows key did not bring the keyboard along" }
[Ui]::Click(110, 200)
Wait-Until "a click somewhere else closes it" { Menu-Closed }
Start-Click
Wait-Until "it opens once more" { Menu-Open }
Type-Keys "notepad"
Screenshot "start-notepad"
Type-Keys "{ENTER}"
Wait-Until "Enter opens an app" { Get-Process notepad -ErrorAction SilentlyContinue }
Wait-Until "and closes the menu" { Menu-Closed }
Start-Sleep 2
Write-Host "in front after that: $(Front-Name)"
Get-Process notepad | Stop-Process -Force
if (-not (Test-Path "$data/opened.txt")) { throw "the opened app was not remembered" }
[Ui]::ShowWindow((Test-Window), 3) | Out-Null
Wait-Until "the dock hides again" { -not (Dock-Out) }
Start-Sleep 1
[Ui]::Key(0x5B)
Wait-Until "the Windows key brings the hidden dock back with the menu" { (Dock-Out) -and (Menu-Open) }
Start-Sleep 1
Screenshot "start-over-window"
[Ui]::Key(0x5B)
Wait-Until "and closes it" { Menu-Closed }
Wait-Until "then the dock hides" { -not (Dock-Out) }
[Ui]::ShowWindow((Test-Window), 9) | Out-Null
Wait-Until "the dock is back" { Dock-Out }
Start-Sleep 1
[Ui]::Animate($false)
Start-Click
Small-Frames "frames-start-still"
Wait-Until "it opens without animations" { Menu-Open }
Type-Keys "{ESC}"
Wait-Until "and closes without them" { Menu-Closed }
[Ui]::Animate($true)
Write-Host "times: $((Select-String "$data/desktop.log" -Pattern 'opened in .*').Matches.Value -join ' | ')"

# The notch.
$wide = [Ui]::GetSystemMetrics(0); $tall = [Ui]::GetSystemMetrics(1); $middle = [int]($wide / 2)
Wait-Until "the notch is at the top, in the middle" { [Ui]::IsWindowVisible((Notch)) -and (Notch-InPlace) }
$rest = Notch-High
Write-Host "notch is $rest high"
Notch-Shot "notch-rest"
$front = [Ui]::GetForegroundWindow()
[Ui]::SetCursorPos($middle, 10) | Out-Null
Start-Sleep -Milliseconds 250
Frames "frames-notch" @{ L = $middle - 240; T = 20; R = $middle + 240; B = 130 }
Wait-Until "it opens when the mouse rests on it" { (Notch-High) -gt $rest }
Start-Sleep 1
Notch-Shot "notch-open"
[Ui]::Click($middle + 194, 38)
Wait-Until "the wheel opens the settings of Windows" { Log-Has desktop "Windows settings opened" }
Start-Sleep 3
Get-Process SystemSettings, ApplicationFrameHost -ErrorAction SilentlyContinue | Stop-Process -Force
$settings = Join-Path $Bin "custom-desktop-settings.exe"
$borrowed = -not (Test-Path $settings)
if ($borrowed) { Copy-Item "$env:SystemRoot/System32/whoami.exe" $settings }
[Ui]::RightClick($middle, 10)
Start-Sleep 1
Notch-Shot "notch-menu"
[Windows.Forms.SendKeys]::SendWait("{DOWN}{ENTER}")
Wait-Until "a right-click leads to our own settings" { Log-Has desktop "INFO  settings opened" }
if ($borrowed) { Start-Sleep 1; Remove-Item $settings } else { ./tests/settings.ps1 $settings $data }
[Ui]::SetCursorPos(200, 400) | Out-Null
Wait-Until "it closes when the mouse leaves" { (Notch-High) -eq $rest }
$front = [Ui]::GetForegroundWindow()
[Ui]::Click($middle, 10); [Ui]::SetCursorPos(200, 400) | Out-Null
Start-Sleep 2
if ((Notch-High) -le $rest) { throw "a click did not keep the notch open" }
if ([Ui]::GetForegroundWindow() -ne $front) { throw "the notch took the keyboard focus" }
[Ui]::Click(600, 500)
Wait-Until "a click somewhere else closes it" { (Notch-High) -eq $rest }

# Glass that Windows cannot blur on this machine.
Write-Host "glass: $((Select-String "$data/desktop.log" -Pattern 'glass: .*').Matches.Value -join ' | ')"
if (-not (Log-Has desktop "glass: simple")) { throw "blur was not switched off on a machine without a graphics card" }
Set-Content "$data/settings.toml" "[look]`nglass = 'blur'"
Wait-Until "blur can be forced" { Log-Has desktop "glass: blur" }
Start-Sleep 1
Notch-Shot "notch-forced-blur"
Set-Content "$data/settings.toml" "[notch]`nenabled = false"
Wait-Until "the notch goes away when it is off" { (Notch) -eq [IntPtr]::Zero }
Set-Content "$data/settings.toml" "[look]`nfont = 'Georgia'`n[notch]`nwidth = 260`nheight = 40"
Wait-Until "it comes back in another size" { $r = Notch-Rect; ($r.R - $r.L) -ge 260 -and ($r.B - $r.T) -ge 40 }
Wait-Until "another font can be chosen" { Log-Has desktop "font: Georgia" }
Start-Sleep 1
Notch-Shot "notch-font"
Set-Content "$data/settings.toml" ""

# A player that only says what is on. Nothing makes a sound.
Wait-Until "the notch rests again" { (Notch-High) -eq $rest }
cargo build -q --release --locked -p cd-win --example player
$player = Start-Process "$Bin/examples/player.exe" -PassThru -NoNewWindow
foreach ($i in 1..2000) { if ((Notch-High) -gt $rest) { break }; Start-Sleep -Milliseconds 5 }
Frames "frames-song" @{ L = $middle - 260; T = 20; R = $middle + 260; B = 100 }
Wait-Until "a new song pops up, also with do not disturb ($(Log-Has desktop 'do not disturb is on'))" { (Notch-High) -gt $rest }
Start-Sleep -Milliseconds 400
Notch-Shot "notch-song"
Start-Sleep -Milliseconds 1600
Frames "frames-song-over" @{ L = $middle - 260; T = 20; R = $middle + 260; B = 100 }
Wait-Until "and fades back" { (Notch-High) -eq $rest }
[Ui]::SetCursorPos($middle, 10) | Out-Null
Wait-Until "resting on it opens the small player" { (Notch-High) -gt $rest * 2 }
Start-Sleep 1
Notch-Shot "notch-player"
[Ui]::SetCursorPos(200, 400) | Out-Null
Stop-Process -Id $player.Id -Force

# A game, and a screen that changes.
$game = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.FormBorderStyle = 'None'; `$f.StartPosition = 'Manual'; `$f.Location = '0,0'; `$f.Size = '$wide,$tall'; `$f.Add_Shown({ `$f.Activate() }); [Windows.Forms.Application]::Run(`$f)"
Wait-Until "dock and notch hide for a fullscreen window" { -not [Ui]::IsWindowVisible((Notch)) -and -not [Ui]::IsWindowVisible((Dock)) }
Stop-Process -Id $game.Id -Force
Wait-Until "and come back after it" { [Ui]::IsWindowVisible((Notch)) -and [Ui]::IsWindowVisible((Dock)) -and (Notch-InPlace) }
if ($wide -ne 1280 -and [Ui]::Resolution(1280, 720) -eq 0) {
    Wait-Until "both follow another screen size" { $d = Dock-Rect; [Ui]::GetSystemMetrics(0) -eq 1280 -and (Notch-InPlace) -and [Math]::Abs($d.L + $d.R - 1280) -le 2 -and $d.B -le 720 }
    [Ui]::Resolution($wide, $tall) | Out-Null
    Wait-Until "and back" { $d = Dock-Rect; [Ui]::GetSystemMetrics(0) -eq $wide -and (Notch-InPlace) -and $d.T -ge $r.T - 2 }
} else { Write-Host "the screen size cannot be changed here" }

Stop-Process -Id $form.Id -Force
Wait-Until "the dock shrinks when it closes" { $n = Dock-Rect; ($n.R - $n.L) -lt ($r.R - $r.L) }

$first = (Desktop).Id
# Somebody who has used the Start menu for a while.
$ids = (Get-StartApps | Where-Object { $_.AppID -notmatch "^http|\.(url|txt|html?)$" }).AppID | Select-Object -First 26
$seconds = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$n = 0; $ids | Select-Object -Skip 4 | ForEach-Object { $n++; "$(30 - $n).0`t$($seconds - 60 * (($n * 7) % 23))`t$_" } | Set-Content "$data/opened.txt"
Set-Content "$data/settings.toml" "[start]`npinned = [$(($ids | Select-Object -First 4 | ForEach-Object { "'$_'" }) -join ', ')]"
Set-Content "$data/taskbar-hidden" "appbar-state=2"
Stop-Process -Id $first -Force
Wait-Until "the guard brings the taskbar back after a crash" { -not (Test-Path "$data/taskbar-hidden") }
Wait-Until "the guard restarts the app" { (Desktop) -and (Desktop).Id -ne $first }
Start-Sleep 2

$now = Desktop
$now.Refresh(); $cpu = $now.TotalProcessorTime.TotalMilliseconds
Start-Sleep 20
$now.Refresh()
Write-Host ("idle: app {0:n1} MB, guard {1:n1} MB private, {2:n0} ms CPU in 20 s" -f ($now.PrivateMemorySize64 / 1MB), ((Guard).PrivateMemorySize64 / 1MB), ($now.TotalProcessorTime.TotalMilliseconds - $cpu))

Start-Click
Wait-Until "the menu opens with apps in it" { Menu-Open }
Start-Sleep 1
Screenshot "start-home"
Type-Keys "{DOWN}{RIGHT}"
$d = Dock-Rect
[Ui]::SetCursorPos($d.L + 300, $d.T + 160) | Out-Null
Start-Sleep 1
Screenshot "start-chosen"
[Ui]::RightClick($d.L + 65, $d.T + 160)
Start-Sleep 1
Screenshot "start-right-click"
Type-Keys "{ESC}"
[Ui]::Click($d.R - 38, $d.T + 38)
Start-Sleep 1
Screenshot "start-power"
Type-Keys "{ESC}"
if (-not (Menu-Open)) { throw "closing the small menu closed the Start menu" }
$now.Refresh(); $cpu = $now.TotalProcessorTime.TotalMilliseconds
Start-Sleep 10
$now.Refresh()
Write-Host ("idle: with the Start menu open {0:n1} MB, {1:n0} ms CPU in 10 s" -f ($now.PrivateMemorySize64 / 1MB), ($now.TotalProcessorTime.TotalMilliseconds - $cpu))
Type-Keys "{ESC}"
Wait-Until "it closes" { Menu-Closed }
Start-Sleep 20
Write-Host "--- desktop.log"; Get-Content "$data/desktop.log" | Select-Object -Last 45
if (-not (Log-Has desktop "of processor time")) { throw "no report after a minute" }
Set-Content "$data/settings.toml" "version = 1`n[dock]`nreserve_space = true"
Wait-Until "space can still be reserved" { [Ui]::FreeBottom() -lt $free }
Start-Process $app -ArgumentList "--quit" -Wait
Wait-Until "quit closes the app and the guard" { -not (Desktop) -and -not (Guard) }
Wait-Until "no space stays reserved" { [Ui]::FreeBottom() -eq $free }

# The notch with made-up devices and music, because this machine has none.
Set-Content "$data/settings.toml" ""
$env:CUSTOM_DESKTOP_SAMPLE = "1"
[Ui]::SetCursorPos(200, 400) | Out-Null
Start-Process $app
Wait-Until "it starts with sample data" { [Ui]::IsWindowVisible((Notch)) -and [Ui]::IsWindowVisible((Dock)) }
Start-Sleep 5
Family-Shot "sample-rest" 60
Frames "frames-music" @{ L = $middle - 160; T = 20; R = $middle + 160; B = 34 }
$now = Desktop; $cpu = $now.TotalProcessorTime.TotalMilliseconds; Start-Sleep 10; $now.Refresh()
Write-Host ("idle: with music {0:n0} ms CPU in 10 s" -f ($now.TotalProcessorTime.TotalMilliseconds - $cpu))
[Ui]::SetCursorPos($middle, 10) | Out-Null
Wait-Until "the player opens with sample data" { (Notch-High) -gt $rest * 2 }
Start-Sleep 1
Family-Shot "sample-player" 130
[Ui]::Click($middle - 60, 90)
Wait-Until "a click opens the quick settings" { (Notch-High) -gt $rest * 6 }
Start-Sleep 1
Family-Shot "sample-settings" 480
# The lists in it.
$front = [Ui]::GetForegroundWindow()
if ($front -eq (Notch)) { throw "the notch took the keyboard too early" }
function Key([string]$Keys) { [Windows.Forms.SendKeys]::SendWait($Keys); Start-Sleep -Milliseconds 500 }
[Ui]::Click($middle - 102, 99)
Frames "frames-list" @{ L = $middle - 240; T = 20; R = $middle + 240; B = 130 }
Wait-Until "a click into a list takes the keyboard" { [Ui]::GetForegroundWindow() -eq (Notch) }
Start-Sleep 1
Notch-Shot "list-wifi"
Key "{ESC}"
Notch-Shot "list-back"
[Ui]::Click($middle + 116, 99); Start-Sleep 1
Notch-Shot "list-bluetooth"
[Ui]::Wheel(-3); Start-Sleep 1
Notch-Shot "list-scrolled"
foreach ($i in 1..3) { Key "{DOWN}" }
Notch-Shot "list-keys"
Key "{ESC}"
[Ui]::Click($middle - 87, 236); Start-Sleep 1
Notch-Shot "list-sound"
Key "{ESC}"
Key "{ESC}"
Wait-Until "Escape closes it step by step" { (Notch-High) -eq $rest }
Wait-Until "and the keyboard goes back" { [Ui]::GetForegroundWindow() -eq $front }
Start-Process $app -ArgumentList "--quit" -Wait
Wait-Until "and quits" { -not (Desktop) -and -not (Guard) }

Remove-Item env:CUSTOM_DESKTOP_SAMPLE
. "$PSScriptRoot/monitors.ps1"
