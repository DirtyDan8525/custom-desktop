# One screen that counts as two, side by side, because this machine has only one. Run by smoke.ps1,
# and uses its functions.
$half = [int]($wide / 2)
function Side([IntPtr]$Window) {
    if (-not [Ui]::IsWindowVisible($Window)) { return "hidden" }
    $r = New-Object Ui+Rect; [Ui]::GetWindowRect($Window, [ref]$r) | Out-Null
    if ($r.R -le $half + 1) { "left" } elseif ($r.L -ge $half - 1) { "right" } else { "both ($($r.L) to $($r.R))" }
}
function Are([string]$Dock, [string]$Notch) { (Side (Dock)) -eq $Dock -and (Side (Notch)) -eq $Notch }
function Game([int]$Left) {
    Start-Process powershell -PassThru -ArgumentList '-NoProfile','-WindowStyle','Hidden','-Command',"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.FormBorderStyle = 'None'; `$f.StartPosition = 'Manual'; `$f.Location = '$Left,0'; `$f.Size = '$half,$tall'; `$f.BackColor = 'DarkGreen'; `$f.Add_Shown({ `$f.Activate() }); [Windows.Forms.Application]::Run(`$f)"
}

Set-Content "$data/settings.toml" ""
$env:CUSTOM_DESKTOP_SPLIT = "1"
[Ui]::SetCursorPos(200, 400) | Out-Null
Start-Process $app
Wait-Until "dock on the main monitor, notch on the one beside it" { Are "left" "right" }
foreach ($moving in $false, $true) {
    [Ui]::Animate($moving)
    Write-Host "with animations: $moving"
    $game = Game 0
    Wait-Until "a game on the left sends the dock to the right" { Are "right" "right" }
    Start-Sleep 1
    if (-not (Are "right" "right")) { throw "it did not stay there: $(Side (Dock)) $(Side (Notch))" }
    Screenshot "monitors-game-left-$moving"
    Stop-Process -Id $game.Id -Force
    Start-Sleep -Milliseconds 500
    if ((Side (Dock)) -ne "right") { throw "the dock did not wait before it went back" }
    Wait-Until "it comes back after the game" { Are "left" "right" }
    $game = Game $half
    Wait-Until "a game on the right sends the notch to the left" { Are "left" "left" }
    Start-Sleep 1
    Screenshot "monitors-game-right-$moving"
    $second = Game 0
    Wait-Until "both hide when both are busy" { Are "hidden" "hidden" }
    Stop-Process -Id $second.Id -Force
    Wait-Until "the free one is used again" { Are "left" "left" }
    Stop-Process -Id $game.Id -Force
    Wait-Until "and everything is back" { Are "left" "right" }
}
Set-Content "$data/settings.toml" "[monitors]`ndock = ['right']`nnotch = ['left']"
Wait-Until "another order counts at once" { Are "right" "left" }
Start-Sleep 1
Screenshot "monitors-order"
$now = Desktop; $cpu = $now.TotalProcessorTime.TotalMilliseconds; Start-Sleep 10; $now.Refresh()
Write-Host ("idle: on two monitors {0:n0} ms CPU in 10 s" -f ($now.TotalProcessorTime.TotalMilliseconds - $cpu))
Start-Process $app -ArgumentList "--quit" -Wait
Wait-Until "it quits" { -not (Desktop) }
Remove-Item env:CUSTOM_DESKTOP_SPLIT
