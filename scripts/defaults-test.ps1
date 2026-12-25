# Applies the "Defaults" step of the setup on the build machine as a person does it, then undoes a part of it as an antivirus did on
# 2026-12-25, and removes Qomra: nothing may be written again by itself, and nothing may be left.
# What it does not cover: an antivirus itself, Windows' administrator question (the build machine has none), and the sensor driver.
param([string]$Setup, [string]$Shots)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'only for the build machine: it replaces the task manager and the file manager' }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
New-Item -ItemType Directory -Force $Shots | Out-Null; $Shots = (Resolve-Path $Shots).Path; $Setup = (Resolve-Path $Setup).Path
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class U {
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(300); mouse_event(2,0,0,0,UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4,0,0,0,UIntPtr.Zero); }
}
"@
$bad = [System.Collections.Generic.List[string]]::new()
function Check($what, $ok) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $bad.Add($what) } }
function Until($seconds, $test) { for ($i = 0; $i -lt $seconds * 2; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 500 }; return [bool](& $test) }
function Shot($name) { $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $i.Save("$Shots\$name.png"); $g.Dispose(); $i.Dispose() }
function Run($file, $arguments) { $p = Start-Process $file -ArgumentList $arguments -PassThru; if (-not $p.WaitForExit(180000)) { $p.Kill(); $bad.Add("$file did not end") }; $p.ExitCode }
$app = "$env:LOCALAPPDATA\Programs\Qomra"; $c = 'HKCU:\Software\Classes'; $us = "`"$app\rustyfiles.exe`""
$open = "$c\Folder\shell\open\command"
$others = "$c\Folder\shell\explore\command", "$c\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command", "$c\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\open\command", "$c\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\open\command"
$ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
function Mine { @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$app\", 'OrdinalIgnoreCase') }) }
function Command($key) { [string](Get-ItemProperty $key -ErrorAction SilentlyContinue).'(default)' }
function Ours($key) { (Command $key).StartsWith($us, 'OrdinalIgnoreCase') }
function Whole { foreach ($k in @($open) + $others) { if (-not (Ours $k)) { return $false } }; $true }
function Service { [bool](Get-Service QomraPrivileged -ErrorAction SilentlyContinue) }
function Files { foreach ($f in 'rustyfiles.exe', 'rustyfiles-shellguard.exe', 'argus.exe') { if (-not (Test-Path "$app\$f")) { return $false } }; $true }
# every key and value of the user's classes and of Windows' lists that still names Qomra
function Left {
  foreach ($root in 'HKCU\Software\Classes', 'HKCU\Software\RegisteredApplications', 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run', 'HKCU\Software\Qomra', 'HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options') {
    reg query $root /s /f Qomra 2>$null | Where-Object { $_ -match 'qomra' } | ForEach-Object { "$root : $_" }
  }
  schtasks /Query /FO CSV 2>$null | Select-String 'Qomra' | ForEach-Object { "task : $_" }
  if (Service) { 'service : QomraPrivileged' }
}
function Clean($how) { $left = @(Left); $left | ForEach-Object { "  left: $_" }; Check "$how`: nothing of Qomra is left in Windows" ($left.Count -eq 0)
  Check "$how`: Windows' own folder command is not covered" (-not (Test-Path "$c\Folder\shell\open")) }
function Start-Qomra($log) { Start-Process "$app\rustyfiles.exe" -ArgumentList "`"$env:TEMP`"" -PassThru -RedirectStandardError "$Shots\$log.log" }
function Stop-Qomra { Mine | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2 }
# what the antivirus left: Explorer's command in the first verb, the others as we wrote them
function Undo-Part {
  New-Item -Force $open | Out-Null
  New-ItemProperty $open -Name '(default)' -Value '%SystemRoot%\Explorer.exe' -PropertyType ExpandString -Force | Out-Null
  New-ItemProperty $open -Name 'DelegateExecute' -Value '' -Force | Out-Null
  foreach ($k in $others) { New-Item -Force $k | Out-Null; Set-ItemProperty $k '(default)' "$us `"%1`"" }
}
# the way on, in either language, in Qomra's windows
function Next($process) {
  $root = [System.Windows.Automation.AutomationElement]::RootElement
  $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $process.Id
  foreach ($name in 'Continue', 'كمّل') {
    $named = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    foreach ($w in $root.FindAll('Children', $mine)) { $e = $w.FindFirst('Descendants', $named)
      if ($e) { $r = $e.Current.BoundingRectangle; [U]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2)); return } }
  }
}
$env:RUST_LOG = 'info'
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.ProcessName -ne 'explorer' } | ForEach-Object { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
try {
  Check 'install ends well' ((Run $Setup '/S /LANG=1033') -eq 0)
  Check 'installing alone makes Qomra the default for nothing' (@(Left | Where-Object { $_ -notmatch '^task' }).Count -eq 0)

  # the setup window, with "Continue" on every step
  $env:QAMRA_SETUP = '1'; $p = Start-Qomra 'defaults-setup'; Start-Sleep 10; Shot 'defaults-0'
  for ($i = 1; $i -le 8 -and -not (Ours $open); $i++) { Next $p; Start-Sleep 6; Shot "defaults-$i" }
  $env:QAMRA_SETUP = '0'
  Check 'the step registers every folder verb' (Until 30 { Whole })
  Check 'the step puts the task manager in place of Windows''' (Until 90 { (Service) -and (Get-ItemProperty $ifeo -ErrorAction SilentlyContinue).Debugger }); Shot 'defaults-applied'
  # (its last act is to close every task manager that is open, which would end the next command here)
  Check 'the step comes to its end' (Until 60 { -not @(Mine | Where-Object Name -eq 'argus').Count }); Start-Sleep 2; Shot 'defaults-finished'
  Check 'the program that applied it still runs' (-not $p.HasExited)
  $code = Run "$app\argus.exe" '--qomra-setup +admin +autostart'
  Check "administrator and start with Windows are on too (answer $code)" ($code -eq (256 + 1 + 4 + 8))

  # it opens again, and what was chosen is still so
  Stop-Qomra; $p = Start-Qomra 'defaults-reopen'; Start-Sleep 40; Shot 'defaults-reopen'
  Check 'Qomra opens again after the step' (-not $p.HasExited)
  Check 'its programs are all there' (Files)
  Check 'a start keeps a whole registration' (Whole)

  # a part of it undone from outside: the next start may not write it again
  Stop-Qomra; Undo-Part; $p = Start-Qomra 'defaults-undone'
  Check 'undone from outside: the rest is taken away' (Until 60 { -not (@($others | Where-Object { Ours $_ }).Count) })
  Start-Sleep 30
  Check 'undone from outside: not written again' (-not (Ours $open) -and -not (Test-Path "$c\Folder\shell\open"))
  Check 'undone from outside: Qomra runs on' (-not $p.HasExited)
  Stop-Qomra; $p = Start-Qomra 'defaults-undone-2'; Start-Sleep 40
  Check 'undone from outside: nor at the start after that' (-not (Ours $open) -and -not (@($others | Where-Object { Ours $_ }).Count)); Stop-Qomra

  # without the task manager's program its service cannot be removed: the uninstall says so and changes nothing
  Undo-Part; Rename-Item "$app\argus.exe" 'argus.kept'
  Check 'uninstall without argus.exe stops while its service is there' ((Run "$app\uninstall.exe" "/S _?=$app") -eq 2)
  Check 'and removed nothing' ((Test-Path "$app\rustyfiles.exe") -and (Service)); Rename-Item "$app\argus.kept" 'argus.exe'
  Run "$app\uninstall.exe" '/S' | Out-Null
  Check 'uninstall: the folder is gone' (Until 90 { -not (Test-Path $app) }); Clean 'uninstall of a partly undone registration'

  # the program itself taken away: the uninstaller cleans the registration alone
  Run $Setup '/S /LANG=1033' | Out-Null; Undo-Part; Remove-Item "$app\rustyfiles.exe" -Force
  Run "$app\uninstall.exe" '/S' | Out-Null
  Check 'uninstall without rustyfiles.exe: the folder is gone' (Until 90 { -not (Test-Path $app) }); Clean 'uninstall without rustyfiles.exe'
  Shot 'defaults-removed'; $done = $true
} catch { "stopped: $_"; $_.ScriptStackTrace; Shot 'defaults-stopped' }
Copy-Item "$env:APPDATA\Qomra\*.log" $Shots -ErrorAction SilentlyContinue
if (-not $done) { 'FAIL  the test itself broke'; exit 1 }
if ($bad.Count) { "`n$($bad.Count) FAILED"; exit 1 }; "`nall passed"
