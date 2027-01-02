# Desktop widgets above a pretend Wallpaper Engine and below normal windows. `layer` has to pass
# everything. `child` and `owned` are the other ways to do it, and only get a report.
param([string]$Bin = "target/debug/examples", [string[]]$Approaches = @("layer", "owned", "child"))
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Ui {
  public struct Rect { public int L, T, R, B; }
  public struct Point { public int X, Y; }
  delegate bool Each(IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr w, uint c);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr w, uint c);
  [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w, out int p);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr w, int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr p);
  [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr p);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(150); mouse_event(2,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4,0,0,0,IntPtr.Zero); }
  public static void WinD() { keybd_event(0x5B,0,0,IntPtr.Zero); keybd_event(0x44,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(50); keybd_event(0x44,0,2,IntPtr.Zero); keybd_event(0x5B,0,2,IntPtr.Zero); }
  public static string Class(IntPtr w) { var s = new StringBuilder(64); GetClassNameW(w, s, 64); return s.ToString(); }
  public static IntPtr At(int x, int y) { return WindowFromPoint(new Point { X = x, Y = y }); }
  static string Line(IntPtr w) { Rect r; GetWindowRect(w, out r); int e = GetWindowLongW(w, -20); return string.Format("{0} {1},{2} {3}x{4}{5}{6}{7}", Class(w), r.L, r.T, r.R - r.L, r.B - r.T, (e & 8) != 0 ? " TOPMOST" : "", (e & 0x80000) != 0 ? " layered" : "", (e & 0x200000) != 0 ? " noredirect" : ""); }
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, Each e, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint m, IntPtr a, IntPtr b);
  public static bool WidgetAt(int x, int y) { bool found = false;
    Each look = (w, l) => { Rect r; GetWindowRect(w, out r); if (Class(w) == "LayerTest.Widget" && r.L == x && r.T == y) found = true; return true; };
    EnumWindows((w, l) => { look(w, l); EnumChildWindows(w, look, l); return true; }, IntPtr.Zero); return found; }
  /// Front to back, with what is inside the desktop windows.
  public static List<string> Order() {
    var all = new List<string>();
    EnumWindows((w, l) => { var c = Class(w); if (IsWindowVisible(w) || c == "WorkerW" || c == "Progman") { all.Add(Line(w) + (IsWindowVisible(w) ? "" : " hidden"));
      if (c == "WorkerW" || c == "Progman") for (var k = GetWindow(w, 5); k != IntPtr.Zero; k = GetWindow(k, 2)) all.Add("    " + Line(k)); } return true; }, IntPtr.Zero);
    return all; }
}
"@
[Ui]::SetProcessDPIAware() | Out-Null
$logs = Join-Path ([IO.Path]::GetTempPath()) "cd-layer-$PID"
New-Item -ItemType Directory -Force $logs | Out-Null
$build = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion"
Write-Host "Windows build $($build.CurrentBuild).$($build.UBR) $($build.DisplayVersion) $($build.ProductName)"
$x = 400; $y = 300; $script:failed = @(); $script:report = @()

function Soon([scriptblock]$Check, [int]$Tries = 20) {
    foreach ($i in 1..$Tries) { if (& $Check) { return $true }; Start-Sleep -Milliseconds 250 }
    $false
}
function Check([string]$What, [scriptblock]$Test, [int]$Tries = 20) {
    $good = Soon $Test $Tries
    Write-Host "$(if ($good) { 'ok ' } else { 'NO ' }) [$approach] $What"
    $script:report += [pscustomobject]@{ Approach = $approach; What = $What; Good = $good }
    if (-not $good) { Show-Order; if ($approach -eq "layer") { Picture "$approach-failed-$($script:report.Count)"; $script:failed += $What } }
}
function Show-Order { [Ui]::Order() | ForEach-Object { Write-Host "    | $_" } }
function Picture([string]$Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object Drawing.Bitmap $b.Width, $b.Height
    try {
        [Drawing.Graphics]::FromImage($image).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size)
        $small = New-Object Drawing.Bitmap $image, ([int]($b.Width / 2)), ([int]($b.Height / 2))
        $m = New-Object IO.MemoryStream; $small.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "PNG $([Environment]::OSVersion.Version.Build)-$Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no screenshot: $_" }
}
function Color([int]$X, [int]$Y) {
    $dot = New-Object Drawing.Bitmap 1, 1
    try { [Drawing.Graphics]::FromImage($dot).CopyFromScreen($X, $Y, 0, 0, $dot.Size) } catch { return "none" }
    $c = $dot.GetPixel(0, 0); "$([Math]::Round($c.R / 127.5)),$([Math]::Round($c.G / 127.5)),$([Math]::Round($c.B / 127.5))"
}
# Each colour is 0, 1 (half) or 2 (full): blue, half green over red, and the red wallpaper.
function Widget-Seen { (Color ($x + 40) ($y + 60)) -eq "0,0,2" -and (Color ($x + 120) ($y + 60)) -eq "1,1,0" -and (Color ($x + 200) ($y + 60)) -eq "2,0,0" }
function Form-Seen { (Color 720 600) -eq "2,2,0" -and (Color ($x + 120) ($y + 100)) -eq "2,2,0" }
function Log-Count([string]$Text) { @(Select-String -Path "$logs/$approach.log" -SimpleMatch $Text -ErrorAction SilentlyContinue).Count }
function Start-Wallpaper {
    $script:wallpaper = Start-Process "$Bin/layer_wallpaper.exe" -PassThru -NoNewWindow -RedirectStandardOutput "$logs/wallpaper.log" -RedirectStandardError "$logs/wallpaper.err"
    if (-not (Soon { (Get-Content "$logs/wallpaper.log") -match "attached" })) { Get-Content "$logs/wallpaper.err"; Show-Order; throw "the pretend wallpaper did not attach" }
    Write-Host "wallpaper: $(Get-Content "$logs/wallpaper.log")"
}
function Stop-Ours($Process) { if ($Process -and -not $Process.HasExited) { Stop-Process -Id $Process.Id -Force; $Process.WaitForExit() } }
# A yellow window over the lower half of the widget.
function Start-Form([string]$Name) {
    $script:form = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.Text = '$Name'; `$f.BackColor = 'Yellow'; `$f.StartPosition = 'Manual'; `$f.Location = '$($x + 20),$($y + 50)'; `$f.Size = '500,400'; `$f.Add_Shown({ `$f.Activate() }); [Windows.Forms.Application]::Run(`$f)"
    if (-not (Soon { [Ui]::FindWindowExW(0, 0, [NullString]::Value, $Name) -ne 0 } 80)) { throw "no test window" }
}
function Clicks([string]$What) {
    $before = Log-Count "clicked"; $front = [Ui]::GetForegroundWindow()
    [Ui]::Click($x + 40, $y + 20)
    Check "$What gets a click" { (Log-Count "clicked") -gt $before } 8
    Check "$What does not take the focus" { [Ui]::GetForegroundWindow() -eq $front -and (Log-Count "ACTIVATED") -eq 0 } 1
}
function Explorer { $id = 0; [Ui]::GetWindowThreadProcessId([Ui]::GetShellWindow(), [ref]$id) | Out-Null; $id }

# GitHub's machines start with a message about their paging file, right where the widget goes.
# Closing it can open a second window, so go on until none has been there for a while.
$quiet = 0
foreach ($i in 1..60) {
    $found = "System Properties", "Performance Options", "Virtual Memory" | ForEach-Object { [Ui]::FindWindowExW(0, 0, "#32770", $_) } | Where-Object { $_ -ne 0 }
    foreach ($message in $found) { [Ui]::PostMessageW($message, 16, 0, 0) | Out-Null }
    $quiet = if ($found) { 0 } else { $quiet + 1 }
    if ($quiet -ge 12) { break }
    Start-Sleep -Milliseconds 250
}
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
Write-Host "--- before"; Show-Order
foreach ($approach in $Approaches) {
    Write-Host "--- $approach"
    Start-Wallpaper
    $widget = Start-Process "$Bin/layer_widget.exe" -ArgumentList $approach, $x, $y -PassThru -NoNewWindow -RedirectStandardOutput "$logs/$approach.log" -RedirectStandardError "$logs/$approach.err"
    Check "the widget starts" { (Log-Count "ready") -eq 1 }
    Get-Content "$logs/$approach.err"
    Check "it is above the wallpaper and see-through" { Widget-Seen }
    Show-Order; Picture "$approach-start"
    Check "one left of and above the screen is where it belongs" { [Ui]::WidgetAt(-180, -60) } 1
    Check "the icons beside it can be clicked" { [Ui]::Class([Ui]::At($x - 10, $y + 20)) -in "SysListView32", "SHELLDLL_DefView" } 1
    Clicks "it"
    Stop-Ours $wallpaper; Start-Wallpaper
    Check "a wallpaper that starts later stays behind it" { Widget-Seen }

    Start-Form "Layer test"
    Check "a normal window covers it" { Form-Seen }
    Clicks "a half covered one"
    Check "and stays covered" { Form-Seen } 1
    [Ui]::Click($x - 60, $y + 20); Start-Sleep 1
    Check "clicking the desktop leaves the window in front" { (Form-Seen) -and (Color ($x + 10) ($y + 20)) -eq "0,0,2" } 1

    [Ui]::WinD(); Start-Sleep 1
    Check "Win+D shows it" { Widget-Seen }
    Show-Order; Picture "$approach-show-desktop"
    Clicks "it, on the shown desktop,"
    Check "it is still there" { Widget-Seen } 1
    [Ui]::WinD()
    Check "Win+D again covers it" { Form-Seen }
    Show-Order
    [Ui]::WinD(); Start-Sleep 1
    $first = $form
    Start-Form "Layer test 2"
    Check "a window opened on the shown desktop covers it" { Form-Seen }
    Stop-Ours $form; Stop-Ours $first
    Check "it is visible again" { Widget-Seen }

    $explorer = Get-Process -Id (Explorer)
    [Ui]::NtSuspendProcess($explorer.Handle) | Out-Null
    $before = Log-Count "clicked"; [Ui]::Click($x + 40, $y + 20)
    Check "it works while Explorer hangs" { (Log-Count "clicked") -gt $before } 8
    [Ui]::NtResumeProcess($explorer.Handle) | Out-Null
    Start-Sleep 1

    Stop-Process -Id $explorer.Id -Force
    if (-not (Soon { (Explorer) -notin 0, $explorer.Id } 40)) { Start-Process explorer }
    if (-not (Soon { (Explorer) -notin 0, $explorer.Id } 80)) { throw "Explorer did not come back" }
    Start-Sleep 5
    Stop-Ours $wallpaper; Start-Wallpaper
    Check "it survives a restart of Explorer" { Widget-Seen }
    Clicks "it, after that,"
    Start-Form "Layer test 3"
    Check "a normal window still covers it" { Form-Seen }
    [Ui]::WinD(); Start-Sleep 1
    Check "Win+D still shows it" { Widget-Seen }
    [Ui]::WinD(); Check "and still covers it" { Form-Seen }
    Stop-Ours $form

    $cpu = if ($widget.HasExited) { 0 } else { $widget.Refresh(); $widget.TotalProcessorTime.TotalMilliseconds }
    Start-Sleep 10
    if (-not $widget.HasExited) { $widget.Refresh(); Write-Host "idle: $($widget.TotalProcessorTime.TotalMilliseconds - $cpu) ms CPU in 10 s" }
    Stop-Ours $widget; Stop-Ours $wallpaper
    Write-Host "--- $approach.log"; Get-Content "$logs/$approach.log" | Group-Object | ForEach-Object { Write-Host "$($_.Count)x $($_.Name)" }
}
Write-Host "--- summary"
foreach ($group in $report | Group-Object Approach) {
    $bad = @($group.Group | Where-Object { -not $_.Good })
    Write-Host "$($group.Name): $($group.Count - $bad.Count) of $($group.Count) good"; $bad | ForEach-Object { Write-Host "    not: $($_.What)" }
}
if ($failed) { throw "the layer failed: $($failed -join '; ')" }
