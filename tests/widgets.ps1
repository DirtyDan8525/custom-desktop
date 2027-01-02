# Puts real widgets on the desktop, uses them with the mouse and the keyboard, and takes pictures.
# Everything shown is made up: drawn pictures, and the weather of a large city.
param([string]$Bin = "target/release")
$ErrorActionPreference = "Stop"
$app = Join-Path $Bin "custom-desktop.exe"
$env:LOCALAPPDATA = Join-Path ([IO.Path]::GetTempPath()) "cd-widgets-$PID"
$data = Join-Path $env:LOCALAPPDATA "CustomDesktop-data"
New-Item -ItemType Directory -Force $data, shots | Out-Null
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Desk {
  public struct Rect { public int L, T, R, B; public override string ToString() { return L + "," + T + " " + (R - L) + "x" + (B - T); } }
  delegate bool Each(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr w, int how);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(System.Drawing.Point p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool SystemParametersInfoW(int a, int b, string s, int f);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool SystemParametersInfoW(int a, int b, out Rect r, int f);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr w, int m, IntPtr a, IntPtr b);
  // The test machine shows this by itself, at any moment.
  [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr w, out int process);
  public static int[] DialogOwners() { var all = new List<int>(); foreach (var w in All("#32770", "")) if (IsWindowVisible(w)) { int p; GetWindowThreadProcessId(w, out p); all.Add(p); PostMessageW(w, 0x10, IntPtr.Zero, IntPtr.Zero); } return all.ToArray(); }
  public static void TrayMenu() { PostMessageW(All("CustomDesktop.Main", "")[0], 0x8001, IntPtr.Zero, (IntPtr)0x205); }
  public static void Wallpaper(string path) { SystemParametersInfoW(20, 0, path, 3); }
  public static Rect Free() { Rect r; SystemParametersInfoW(48, 0, out r, 0); return r; }
  public static Rect Place(IntPtr w) { Rect r; GetWindowRect(w, out r); return r; }
  public static List<IntPtr> All(string cls, string name) {
    var found = new List<IntPtr>();
    EnumWindows((w, p) => { var s = new StringBuilder(200); GetClassNameW(w, s, 200); if (s.ToString() == cls) { GetWindowTextW(w, s, 200); if (name == "" || s.ToString() == name) found.Add(w); } return true; }, IntPtr.Zero);
    return found;
  }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct Mode {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device; public short V1, V2, Size, Extra; public int Fields, X, Y, Turn, Fixed; public short Color, Duplex, YRes, TT, Collate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Form; public short Log; public int Bits, Width, Height, Flags, Hz, A, B, C, D, E, F, G, H; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsW(ref Mode m, int f);
  public static int Resolution(int w, int h) { var m = new Mode(); m.Size = (short)Marshal.SizeOf(typeof(Mode)); m.Width = w; m.Height = h; m.Fields = 0x180000; return ChangeDisplaySettingsW(ref m, 0); }
}
"@ -ReferencedAssemblies System.Drawing.Primitives, System.Collections, System.Runtime.InteropServices, System.Console
[Desk]::SetProcessDPIAware() | Out-Null

function Wait-Until([string]$What, [scriptblock]$Check, [int]$Seconds = 20) {
    foreach ($i in 1..($Seconds * 4)) { if (& $Check) { Write-Host "ok  $What"; return }; Start-Sleep -Milliseconds 250 }
    Show-Log; Shot "widgets-failed"
    throw "timed out: $What"
}
function Show-Log { Write-Host "--- desktop.log"; Get-Content "$data/desktop.log" -ErrorAction SilentlyContinue | Select-Object -Last 60 }
function Log-Has([string]$Text) { (Test-Path "$data/desktop.log") -and (Select-String -Path "$data/desktop.log" -Pattern $Text -SimpleMatch -Quiet) }
# Jpeg, because a whole screen as png is too much for the log.
function Shot([string]$Name, $Place = $null) {
    try {
        if (-not $Place) { $Place = @{ L = 0; T = 0; R = [Desk]::GetSystemMetrics(0); B = [Desk]::GetSystemMetrics(1) } }
        $image = New-Object Drawing.Bitmap ($Place.R - $Place.L), ($Place.B - $Place.T)
        [Drawing.Graphics]::FromImage($image).CopyFromScreen($Place.L, $Place.T, 0, 0, $image.Size)
        $image.Save("$PWD/shots/$Name.png")
        $codec = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq "image/jpeg"
        $quality = New-Object Drawing.Imaging.EncoderParameters 1
        $quality.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality), ([long]90)
        $m = New-Object IO.MemoryStream; $image.Save($m, $codec, $quality)
        Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no screenshot: $_" }
}
function Widget([string]$Name, [int]$At = 0) { $all = [Desk]::All("CustomDesktop.Widget", $Name); if ($all.Count -gt $At) { $all[$At] } else { [IntPtr]::Zero } }
function Place([string]$Name, [int]$At = 0) { [Desk]::Place((Widget $Name $At)) }
function Move-Mouse([int]$X, [int]$Y) { [Desk]::SetCursorPos($X, $Y) | Out-Null; [Desk]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 25 }
function Drag([int]$X, [int]$Y, [int]$DX, [int]$DY) {
    Move-Mouse $X $Y; Start-Sleep -Milliseconds 100
    [Desk]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 80
    foreach ($i in 1..12) { Move-Mouse ($X + $DX * $i / 12) ($Y + $DY * $i / 12) }
    Start-Sleep -Milliseconds 80
    [Desk]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 400
}
function Click([int]$X, [int]$Y, [switch]$Right) {
    Move-Mouse $X $Y; Start-Sleep -Milliseconds 120
    $down, $up = if ($Right) { 8, 16 } else { 2, 4 }
    [Desk]::mouse_event($down, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60; [Desk]::mouse_event($up, 0, 0, 0, [IntPtr]::Zero)
}
function Type-Keys([string]$Keys) { [Windows.Forms.SendKeys]::SendWait($Keys) }
function Menu { [Desk]::All("#32768", "") | Where-Object { [Desk]::IsWindowVisible($_) } }
function Editor { [Desk]::All("CustomDesktop.Editor", "").Count -gt 0 }

# Closing one of them can open the next, so the program behind them goes as well.
function Close-Dialogs {
    foreach ($i in 1..3) {
        $owners = [Desk]::DialogOwners()
        if (-not $owners) { return }
        Get-Process -Id $owners -ErrorAction SilentlyContinue | Where-Object Name -notin "explorer", "custom-desktop" | Stop-Process -Force
        Start-Sleep -Milliseconds 400
    }
}

# A hill at dusk, in different colours.
function Paint([string]$Path, [int]$W, [int]$H, [string]$High, [string]$Low, [string]$Hill, [double]$SunX, [double]$SunY) {
    $image = New-Object Drawing.Bitmap $W, $H; $g = [Drawing.Graphics]::FromImage($image); $g.SmoothingMode = "AntiAlias"
    $all = New-Object Drawing.Rectangle 0, 0, $W, $H
    $sky = New-Object Drawing.Drawing2D.LinearGradientBrush $all, ([Drawing.ColorTranslator]::FromHtml($High)), ([Drawing.ColorTranslator]::FromHtml($Low)), 78.0
    $g.FillRectangle($sky, $all)
    foreach ($i in 1..14) { $r = $H * 0.045 * $i; $g.FillEllipse((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(14, 255, 244, 214))), [single]($W * $SunX - $r), [single]($H * $SunY - $r), [single]($r * 2), [single]($r * 2)) }
    $r = $H * 0.06; $g.FillEllipse((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(235, 255, 248, 230))), [single]($W * $SunX - $r), [single]($H * $SunY - $r), [single]($r * 2), [single]($r * 2))
    $dark = [Drawing.ColorTranslator]::FromHtml($Hill)
    foreach ($layer in 0..2) {
        $points = foreach ($i in 0..60) { $x = $i / 60; New-Object Drawing.PointF ([single]($W * $x)), ([single]($H * (0.64 + $layer * 0.11 - 0.07 * [Math]::Sin($x * (4 + $layer) + $layer * 2) - 0.025 * [Math]::Sin($x * 13 + $layer)))) }
        $points += New-Object Drawing.PointF $W, $H; $points += New-Object Drawing.PointF 0, $H
        $g.FillPolygon((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(110 + 70 * $layer, $dark))), [Drawing.PointF[]]$points)
    }
    $g.Dispose(); $image.Save($Path)
}
$art = Join-Path $env:LOCALAPPDATA "art"; New-Item -ItemType Directory -Force $art | Out-Null
[Desk]::Resolution(1920, 1080) | Out-Null
Start-Sleep 2
$wide = [Desk]::GetSystemMetrics(0); $tall = [Desk]::GetSystemMetrics(1)
Write-Host "screen $($wide)x$tall, free $([Desk]::Free())"
Paint "$art/wall.png" $wide $tall "#27407a" "#f0a07c" "#1c2748" 0.62 0.5
Paint "$art/one.png" 1200 900 "#5b8fc9" "#f6d9a8" "#2f5d50" 0.3 0.35
Paint "$art/two.png" 900 1200 "#e58a6c" "#fbe3b5" "#6b3350" 0.6 0.45
Paint "$art/three.png" 1200 1200 "#3a6f8f" "#a9d8c8" "#1d3f4f" 0.7 0.25
Paint "$art/four.png" 1400 800 "#8a6fb8" "#f3b8c0" "#40305f" 0.45 0.5
[Desk]::Wallpaper("$art/wall.png")
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Name -ne "explorer" } | ForEach-Object { [Desk]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }

# Several sets of widgets, by name of the picture.
$script:id = 0
function New-Widget([string]$Kind, [string]$Look, [int]$X, [int]$Y, [int]$W, [int]$H, [string]$More = "") {
    $script:id++
    "[[widgets.placed]]`nid = $($script:id)`nwidget = '$Kind'`nlook = '$Look'`nhome = 'test'`n$More`n[widgets.placed.spots.test]`nx = $X.0`ny = $Y.0`nwidth = $W.0`nheight = $H.0`n"
}
$first = @(
    (New-Widget clock large 40 50 360 180),
    (New-Widget clock dial 420 40 200 200),
    (New-Widget weather days 40 260 340 190),
    (New-Widget weather picture 400 260 240 250),
    (New-Widget pictures pile 40 470 300 280),
    (New-Widget pictures bubble 660 40 200 200),
    (New-Widget weather simple 660 260 120 64)
) -join "`n"
$second = @(
    (New-Widget calendar month 40 50 280 280),
    (New-Widget calendar upcoming 340 50 300 240),
    (New-Widget to-do list 340 310 300 240),
    (New-Widget notes paper 40 350 220 220),
    (New-Widget notes glass 660 50 220 160),
    (New-Widget pc-stats bars 660 230 280 190),
    (New-Widget pc-stats numbers 660 440 300 120),
    (New-Widget batteries list 40 590 260 150),
    (New-Widget visualizer bars 320 590 320 120),
    (New-Widget now-playing bar 660 590 340 120)
) -join "`n"
function Pictures([string[]]$Names) { ($Names | ForEach-Object { "'$art/$_.png'" }) -join ", " }
Set-Content "$data/widget-contents.toml" @"
[widgets.5]
pictures = [$(Pictures one, two, three, four)]
[widgets.6]
pictures = [$(Pictures three)]
[widgets.10]
tasks = [{ id = 1, title = "Water the plants", done = true }, { id = 2, title = "Order filament" }, { id = 3, title = "Book the train" }]
[widgets.11]
note = "Paint for the hallway\nAsk about the garden chairs"
"@

Start-Process $app
Wait-Until "the app starts" { Log-Has "started" }
Start-Sleep 3
if ([Desk]::All("CustomDesktop.Widget", "").Count -or (Test-Path "$data/built-in-widgets")) { throw "there are widgets that nobody added" }
function Idle([string]$What) {
    $p = Get-Process custom-desktop; $cpu = $p.TotalProcessorTime.TotalMilliseconds
    Start-Sleep 20; $p.Refresh()
    Write-Host ("idle: {0}: {1:n1} MB private, {2:n0} ms CPU in 20 s" -f $What, ($p.PrivateMemorySize64 / 1MB), ($p.TotalProcessorTime.TotalMilliseconds - $cpu))
}
Idle "without widgets"
Close-Dialogs
Set-Content "$data/settings.toml" "version = 1`n$first"
Wait-Until "seven widgets appear" { [Desk]::All("CustomDesktop.Widget", "").Count -eq 7 }
Start-Sleep 3
Shot "widgets-start"

# The place for the weather, typed by hand.
Close-Dialogs
$r = Place "Weather" 0
Click (($r.L + $r.R) / 2) (($r.T + $r.B) / 2)
Wait-Until "a click asks for the place" { Editor }
Start-Sleep -Milliseconds 500
Type-Keys "Chicago"
Start-Sleep -Milliseconds 300
Shot "widgets-place" $(Place "Weather" 0)
Type-Keys "{ENTER}"
Wait-Until "places are found" { Menu }
Start-Sleep -Milliseconds 500
Type-Keys "{DOWN}{ENTER}"
Wait-Until "a place is chosen" { Log-Has "a place for the weather was chosen" }
Wait-Until "the weather arrives" { Test-Path "$data/weather.json" } 40
if ((Get-Content "$data/widget-secrets.bin" -Raw) -match "Chicago") { throw "the place can be read" }
if (Select-String -Path "$data/*.log", "$data/settings.toml" -Pattern "Chicago" -Quiet) { throw "the place is in a log or the settings" }
Start-Sleep 2
Shot "widgets-first"

# Moving, catching and resizing.
Close-Dialogs; Start-Sleep 1
$clock = Widget "Clock" 0
$all = [Desk]::All("CustomDesktop.Widget", "Clock")
foreach ($w in $all) { $r = [Desk]::Place($w); if (($r.R - $r.L) -gt 300) { $clock = $w } }
$front = [Desk]::GetForegroundWindow()
$r = [Desk]::Place($clock); $x = ($r.L + $r.R) / 2; $y = ($r.T + $r.B) / 2
Drag $x $y 510 410
$n = [Desk]::Place($clock)
Write-Host "the clock went from $r to $n"
if ([Math]::Abs($n.L - $r.L - 510) -gt 12 -or [Math]::Abs($n.T - $r.T - 410) -gt 12) { throw "dragging did not move the clock" }
Wait-Until "the new place is saved" { (Get-Content "$data/settings.toml" -Raw) -match "DISPLAY" }
$free = [Desk]::Free()
Drag (($n.L + $n.R) / 2) (($n.T + $n.B) / 2) ($free.R - 11 - $n.R) 0
$n = [Desk]::Place($clock)
if ($n.R -ne $free.R - 16) { throw "the clock did not catch on the edge: $n" }
Write-Host "ok  it catches on the edge"
Drag ($n.L + 3) ($n.B - 3) -200 100
$m = [Desk]::Place($clock)
Write-Host "resized from $n to $m"
if (($m.R - $m.L) -lt ($n.R - $n.L) + 180 -or $m.R -ne $n.R -or $m.B -le $n.B) { throw "resizing did not work" }
Write-Host "ok  resizing works"
if ([Desk]::GetForegroundWindow() -ne $front) { throw "a widget came to the front" }
Start-Sleep 1
Move-Mouse 5 5
Shot "widgets-moved"
$r = Place "Pictures" 0
Click (($r.L + $r.R) / 2) (($r.T + $r.B) / 2)
Start-Sleep 1
Click (($r.L + $r.R) / 2) (($r.T + $r.B) / 2) -Right
Wait-Until "a right-click opens the menu" { Menu }
Start-Sleep -Milliseconds 500
Shot "widgets-menu" @{ L = $r.L; T = $r.T; R = [Math]::Min($wide, $r.L + 700); B = [Math]::Min($tall, $r.T + 560) }
Type-Keys "{ESC}"
Start-Sleep 1
Idle "seven widgets"

Set-Content "$data/settings.toml" "version = 1`n$second"
Wait-Until "the other widgets appear" { [Desk]::All("CustomDesktop.Widget", "").Count -eq 10 }
Start-Sleep 5
Close-Dialogs; Start-Sleep 1
Shot "widgets-second"
Idle "ten others, with readings"

# Typing in a note and a task, and ticking one.
function Big([string]$Name, [int]$Left) { foreach ($w in [Desk]::All("CustomDesktop.Widget", $Name)) { $r = [Desk]::Place($w); if ($r.L -eq $Left) { return $r } } }
Close-Dialogs
$r = Big "Sticky note" 40
Click ($r.L + 90) ($r.B - 60)
Wait-Until "a click opens the note" { Editor }
Start-Sleep -Milliseconds 400
Type-Keys "{ENTER}Typed with a real keyboard"
Start-Sleep -Milliseconds 300
Shot "widgets-note" $r
Click 1500 300
Wait-Until "a click somewhere else saves it" { (Get-Content "$data/widget-contents.toml" -Raw) -match "Typed with a real keyboard" }
$r = Big "To do" 340
Click ($r.L + 60) ($r.B - 28)
Wait-Until "a new task can be written" { Editor }
Start-Sleep -Milliseconds 400
Type-Keys "Fix the gate{ENTER}"
Wait-Until "the task is saved" { (Get-Content "$data/widget-contents.toml" -Raw) -match "Fix the gate" }
Click ($r.L + 26) ($r.T + 61)
Wait-Until "a click ticks it" { ([regex]::Matches((Get-Content "$data/widget-contents.toml" -Raw), "done = true")).Count -eq 2 }

# A public calendar with holidays, added from the menu.
$r = Big "Calendar" 340
Click ($r.L + 100) ($r.T + 60) -Right
Wait-Until "the calendar has a menu" { Menu }
Start-Sleep -Milliseconds 300
Type-Keys "{DOWN}{ENTER}"
Wait-Until "it asks for the address" { Editor }
Start-Sleep -Milliseconds 400
Type-Keys "https://calendar.google.com/calendar/ical/en.usa{%}23holiday{%}40group.v.calendar.google.com/public/basic.ics{ENTER}"
foreach ($i in 1..80) { if (Log-Has "events in the coming weeks") { break }; Start-Sleep -Milliseconds 250 }
Write-Host "calendar read: $(Log-Has 'events in the coming weeks')"
if (Select-String -Path "$data/*.log", "$data/settings.toml", "$data/widget-contents.toml", "$data/widget-secrets.bin" -Pattern "group.v.calendar" -Quiet) { throw "the calendar address can be read" }
$player = if (Test-Path "$Bin/examples/player.exe") { Start-Process "$Bin/examples/player.exe" -PassThru -NoNewWindow }
Start-Sleep 7
Shot "widgets-second-used"
if ($player) { Stop-Process -Id $player.Id -Force }

# A window over all of them.
$form = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.Text = 'Cover'; `$f.WindowState = 'Maximized'; `$f.Add_Shown({ `$f.Activate() }); [Windows.Forms.Application]::Run(`$f)"
Start-Sleep 5
Shot "widgets-covered" @{ L = 0; T = 0; R = 700; B = 300 }
Idle "covered by a window"
Stop-Process -Id $form.Id -Force
Start-Sleep 2
$plain = $second -replace "home = 'test'", "home = 'test'`nbackground = 'none'"
Set-Content "$data/settings.toml" "version = 1`n$plain"
Start-Sleep 4
Shot "widgets-no-glass"

Set-Content "$data/settings.toml" "version = 1"
Wait-Until "all of them go away" { [Desk]::All("CustomDesktop.Widget", "").Count -eq 0 }

# Adding one from the icon next to the clock, and removing it again.
Move-Mouse 1000 500
[Desk]::TrayMenu()
Wait-Until "the tray menu opens" { Menu }
Start-Sleep -Milliseconds 400
Type-Keys "{UP 2}{RIGHT}{DOWN}{DOWN}"
Start-Sleep -Milliseconds 400
Shot "widgets-tray" @{ L = 800; T = 300; R = 1500; B = 800 }
Type-Keys "{ENTER}"
Wait-Until "a clock is added" { [Desk]::All("CustomDesktop.Widget", "Clock").Count -eq 1 }
$r = Place "Clock"; $free = [Desk]::Free()
if ($r.R -ne $free.R - 16 -or $r.T -ne $free.T + 16) { throw "the new clock is at $r" }
Click (($r.L + $r.R) / 2) (($r.T + $r.B) / 2) -Right
Wait-Until "it has a menu" { Menu }
Start-Sleep -Milliseconds 300
Type-Keys "{UP}{ENTER}"
Wait-Until "and can be removed" { [Desk]::All("CustomDesktop.Widget", "").Count -eq 0 }
Show-Log
Start-Process $app -ArgumentList "--quit" -Wait
Wait-Until "the app closes" { -not (Get-Process custom-desktop -ErrorAction SilentlyContinue) }
