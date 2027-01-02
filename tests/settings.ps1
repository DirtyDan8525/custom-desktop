# The settings window, which smoke.ps1 has just opened from the notch. Uses the real mouse.
param([string]$App, [string]$Data)
$file = "$Data/settings.toml"
function Window { [Ui]::FindWindowW("Window Class", "Custom Desktop settings") }
function Running { @(Get-Process custom-desktop-settings -ErrorAction SilentlyContinue) }
function Window-Rect { $r = New-Object Ui+Rect; [Ui]::GetWindowRect((Window), [ref]$r) | Out-Null; $r }
function Shot([string]$Name) {
    try {
        $r = Window-Rect; $image = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
        [Drawing.Graphics]::FromImage($image).CopyFromScreen($r.L, $r.T, 0, 0, $image.Size)
        $m = New-Object IO.MemoryStream; $image.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "PNG $Name $([Convert]::ToBase64String($m.ToArray()))"
    } catch { Write-Host "no screenshot: $_" }
}
function File-Has([string]$Pattern) { (Get-Content $file -Raw) -match $Pattern }

Wait-Until "the settings window opens" { (Window) -ne [IntPtr]::Zero -and [Ui]::IsWindowVisible((Window)) }
$old = Get-Content $file -Raw
Set-Content $file ""
Start-Sleep 2
Shot "settings-dock"
Start-Process $App -Wait
if ((Running).Count -ne 1) { throw "a second settings window opened" }
Write-Host "ok  there is only one settings window"

Set-Content $file "# mine`nfrom_the_future = 1`n`n[dock]`ngap = 20 # just right"
Start-Sleep 2
# The switch and the sliders are at fixed distances from the right edge of the window.
$origin = New-Object Ui+Point
[Ui]::ClientToScreen((Window), [ref]$origin) | Out-Null
$size = New-Object Ui+Rect
[Ui]::GetClientRect((Window), [ref]$size) | Out-Null
function Press([int]$FromRight, [int]$Down) { [Ui]::Click($origin.X + $size.R - $FromRight, $origin.Y + $Down) }
Press 61 317
Wait-Until "a switch writes the file" { File-Has "enabled = false" }
Wait-Until "and the dock goes away" { -not [Ui]::IsWindowVisible((Dock)) }
Press 206 383
Wait-Until "a slider writes the file" { File-Has "icon_size = \d\d" }
if (-not (File-Has "(?s)# mine.*from_the_future = 1.*gap = 20 # just right")) { throw "the rest of the file changed: $(Get-Content $file -Raw)" }
Write-Host "ok  comments and unknown settings stay"
Press 189 34; Start-Sleep 1; Press 189 34
Wait-Until "undo puts it all back" { -not (File-Has "enabled|icon_size") }
Wait-Until "and the dock returns" { [Ui]::IsWindowVisible((Dock)) }
Set-Content $file "gap = = oops"
Start-Sleep 2
Shot "settings-mistake"
Set-Content $file ""

foreach ($page in "notch", "glass", "start") {
    Running | Stop-Process -Force
    Wait-Until "it closes" { (Window) -eq [IntPtr]::Zero }
    Start-Process $App -ArgumentList $page
    Wait-Until "it opens on $page" { (Window) -ne [IntPtr]::Zero }
    Start-Sleep 3
    Shot "settings-$page"
}
$one = (Running)[0]; $cpu = $one.TotalProcessorTime.TotalMilliseconds
Start-Sleep 10
$one.Refresh()
Write-Host ("settings idle: {0:n1} MB private, {1:n0} ms CPU in 10 s, exe {2:n1} MB" -f ($one.PrivateMemorySize64 / 1MB), ($one.TotalProcessorTime.TotalMilliseconds - $cpu), ((Get-Item $App).Length / 1MB))
Write-Host "--- settings.log"; Get-Content "$Data/settings.log" -ErrorAction SilentlyContinue
if (-not (Log-Has settings "fonts to choose from")) { throw "no list of fonts" }
Running | Stop-Process -Force
Set-Content $file $old
Wait-Until "the settings window is gone" { (Window) -eq [IntPtr]::Zero }
Start-Sleep 1
