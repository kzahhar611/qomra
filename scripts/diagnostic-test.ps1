# Tries the build for finding out what an antivirus stops (files/crates/rf-core/src/steps.rs) on the build machine: settings kept from
# before have everything on, and it must still start with everything off; then each switch of the "Defaults" step is turned on alone,
# and the log must say what was done, before and after, with the time between two changes.
param([string]$Setup, [string]$Shots)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'only for the build machine' }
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
$app = "$env:LOCALAPPDATA\Programs\Qomra"; $data = "$env:APPDATA\Qomra"; $settings = "$data\settings.toml"; $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function On($name) { [bool](Select-String -Path $settings -Pattern "^$name = true" -Quiet -ErrorAction SilentlyContinue) }
function Lines { @(Get-Content "$data\rustyfiles.log" -ErrorAction SilentlyContinue | Where-Object { $_ -match 'qomra::step' }) }
function Said($what) { [bool](Lines | Where-Object { $_.Contains($what) }) }
function At($what) { $l = Lines | Where-Object { $_.Contains($what) } | Select-Object -First 1; if ($l -match '(\d{4}-\d\d-\d\dT[\d:.]+Z)') { [datetime]$Matches[1] } else { [datetime]::MinValue } }
function Starts { [bool](Get-ItemProperty $run -ErrorAction SilentlyContinue).Qomra }
function Task { [bool](schtasks /Query /FO CSV 2>$null | Select-String 'Qomra start') }
function Mine { @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$app\", 'OrdinalIgnoreCase') }) }
function Stop-Qomra { Mine | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2 }
function Press($process, $names) {
  $root = [System.Windows.Automation.AutomationElement]::RootElement
  $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $process.Id
  foreach ($name in $names) {
    $named = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    foreach ($w in $root.FindAll('Children', $mine)) { $e = $w.FindFirst('Descendants', $named)
      if ($e) { $r = $e.Current.BoundingRectangle; [U]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2)); return $true } }
  }
  $false
}
# the setup window at its "Defaults" step
function To-Defaults($log) {
  $env:QAMRA_SETUP = '1'; $script:p = Start-Process "$app\rustyfiles.exe" -ArgumentList "`"$env:TEMP`"" -PassThru; Start-Sleep 10
  for ($i = 1; $i -le 4; $i++) { Press $script:p @('Continue') | Out-Null; Start-Sleep 5 }; Shot $log
}
$folders = 'Open folders in Qomra instead of File Explorer'; $keys = "Open Qomra's task manager instead of Windows'"; $start = 'Start Qomra with Windows'
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.ProcessName -ne 'explorer' } | ForEach-Object { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
try {
  Remove-Item Env:RUST_LOG -ErrorAction SilentlyContinue
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { "  the screen stays as it is: $_" }
  New-Item -ItemType Directory -Force $data | Out-Null
  'catch_explorer_windows = true', 'dock_enabled = true', 'language = "en"', 'qomra_task_key = true', 'theme = "light"' | Set-Content $settings
  Check 'install ends well' ((Run $Setup '/S /LANG=1033') -eq 0)

  To-Defaults 'diagnostic-off'
  Check 'the program says it is the diagnostic build' (Said 'diagnostic build 1.0.0-beta.4.diagnostic started')
  Check 'kept settings: folders, keys and the Dock are off' (-not (On 'catch_explorer_windows') -and -not (On 'qomra_task_key') -and -not (On 'dock_enabled'))
  Check 'the settings before are kept' ((Get-Content "$data\settings.before-1.0.0-beta.4.diagnostic.toml" -Raw) -match 'dock_enabled = true')
  Check 'nothing was changed in Windows by starting' (-not (Said 'about to be') -and -not (Said 'about to listen') -and -not (Starts) -and -not (Task))
  Check 'the log keeps the time' (Until 10 { Said 'running for 2 s' })

  # each alone; the program is started anew for the next one, and nobody turns the one before off
  Check 'folders: its row is there' (Press $p @($folders)); Start-Sleep 1; Shot 'diagnostic-folders'; Press $p @('Continue') | Out-Null
  Check 'folders: turned on' (Until 20 { On 'catch_explorer_windows' })
  Check 'folders: said before and after' ((Until 10 { Said "folders: listening for Explorer's windows" }) -and (Said "folders: about to listen for Explorer's windows"))
  Check 'folders: alone' (-not (On 'qomra_task_key') -and -not (Starts) -and -not (Task))
  Start-Process explorer.exe -ArgumentList "$env:WINDIR\Web"; Check 'folders: a window taken over is said' (Until 20 { Said 'folders: about to close that Explorer window' })
  Stop-Qomra

  To-Defaults 'diagnostic-start-off'
  Check 'a second start leaves what was chosen' (On 'catch_explorer_windows')
  Check 'start: its row is there' (Press $p @($start)); Start-Sleep 1; Shot 'diagnostic-start'; Press $p @('Continue') | Out-Null
  Check 'start: the Run value and then the task' ((Until 60 { Said 'the sign-in task is dealt with' }) -and (Starts) -and (Task))
  $apart = ((At 'the sign-in task is about to be written') - (At 'the Run value was written')).TotalSeconds
  Check "start: 15 seconds between the two ($apart)" ($apart -ge 14 -and $apart -le 25)
  Check 'start: alone' (-not (On 'qomra_task_key'))
  Stop-Qomra

  To-Defaults 'diagnostic-keys-off'
  Check 'keys: its row is there' (Press $p @($keys)); Start-Sleep 1; Shot 'diagnostic-keys'; Press $p @('Continue') | Out-Null
  Check 'keys: turned on' (Until 20 { On 'qomra_task_key' })
  Check 'keys: said before and after' (Until 20 { (Said 'keys: about to listen to the keyboard') -and (Said 'keys: listening to the keyboard (done)') })
  Stop-Qomra

  Run "$app\uninstall.exe" '/S' | Out-Null
  Check 'uninstall: the folder is gone' (Until 90 { -not (Test-Path $app) }); Check 'uninstall: it no longer starts with Windows' (-not (Starts) -and -not (Task))
  $done = $true
} catch { "stopped: $_"; $_.ScriptStackTrace; Shot 'diagnostic-stopped' }
Copy-Item "$data\*.log" $Shots -ErrorAction SilentlyContinue; Lines | Where-Object { $_ -notmatch 'running for' }
if (-not $done) { 'FAIL  the test itself broke'; exit 1 }
if ($bad.Count) { "`n$($bad.Count) FAILED"; exit 1 }; "`nall passed"
