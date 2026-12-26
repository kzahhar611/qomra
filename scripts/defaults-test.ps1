# Applies the "Defaults" step of the setup on the build machine as a person does it: folders, Win+E and Ctrl+Shift+Esc open in Qomra
# with nothing registered in Windows for it. What an older version registered, whole or half undone by an antivirus, is taken back,
# and an uninstall leaves nothing.
# What it does not cover: Ctrl+Shift+Esc pressed on a real keyboard, an antivirus itself, Windows' administrator question (the build machine has none), and the sensor driver.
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
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string n);
  public static void Keys(params byte[] k) { foreach (var b in k) { keybd_event(b, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); }
    for (int i = k.Length - 1; i >= 0; i--) { keybd_event(k[i], 0, 2, UIntPtr.Zero); System.Threading.Thread.Sleep(60); } }
  public static uint Front() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
  public static int Explorers() { int n = 0; IntPtr h = IntPtr.Zero; while ((h = FindWindowEx(IntPtr.Zero, h, "CabinetWClass", null)) != IntPtr.Zero) n++; return n; }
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
function None { foreach ($k in @($open) + $others) { if (Ours $k) { return $false } }; -not (Test-Path "$c\Folder\shell\open") }
$settings = "$env:APPDATA\Qomra\settings.toml"
function On($name) { [bool](Select-String -Path $settings -Pattern "^$name = true" -Quiet) }
function Said($log, $what) { [bool](Select-String -Path "$Shots\$log.log" -SimpleMatch $what -Quiet -ErrorAction SilentlyContinue) }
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
# what beta.3 registered
function Register-Old { foreach ($k in @($open) + $others) { New-Item -Force $k | Out-Null; Set-ItemProperty $k '(default)' "$us `"%1`""; New-ItemProperty $k -Name 'DelegateExecute' -Value '' -Force | Out-Null } }
# and what an antivirus left of it: Explorer's command in the first verb, the others as they were
function Undo-Part { Register-Old; New-ItemProperty $open -Name '(default)' -Value '%SystemRoot%\Explorer.exe' -PropertyType ExpandString -Force | Out-Null }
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
# a switch of the step, as a screen reader finds it
function Switch-Of($process, $names) {
  $root = [System.Windows.Automation.AutomationElement]::RootElement
  $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $process.Id
  foreach ($name in $names) {
    $named = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    foreach ($w in $root.FindAll('Children', $mine)) { foreach ($e in $w.FindAll('Descendants', $named)) {
      $t = $null; if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$t)) { return @{ on = [string]$t.Current.ToggleState; at = $e.Current.BoundingRectangle } } } }
  }
}
function Press($s) { [U]::Click([int]($s.at.X + $s.at.Width / 2), [int]($s.at.Y + $s.at.Height / 2)) }
function Run-Value { ([string](Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue).Qomra).StartsWith($us, 'OrdinalIgnoreCase') }
$withWindows = 'Start Qomra with Windows', 'ابدأ قمرة مع Windows'; $asAdmin = 'Always run the task manager as administrator', 'شغّل مدير المهام دايمًا بصلاحيات المسؤول'
$heat = 'Read processor temperature and power', 'اقرا حرارة المعالج واستهلاكه'; $yes = 'Install and continue', 'ثبّت وكمّل'; $no = 'Continue without it', 'كمّل من غيرها'
$folder = "$env:ProgramFiles\Qomra Privileged"
# a button by its name, where a screen reader finds it
function Button-Of($process, $names) {
  $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $process.Id
  foreach ($name in $names) {
    $named = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    foreach ($w in [System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $mine)) { $e = $w.FindFirst('Descendants', $named); if ($e) { return @{ at = $e.Current.BoundingRectangle } } }
  }
}
# from the first step to "Defaults"
function To-Defaults($process) { for ($n = 0; $n -lt 6; $n++) { if ($s = Switch-Of $process $withWindows) { return $s }; Next $process; Start-Sleep 5 }; Switch-Of $process $withWindows }
$env:RUST_LOG = 'info'
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.ProcessName -ne 'explorer' } | ForEach-Object { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
try {
  Check 'install ends well' ((Run $Setup '/S /LANG=1033') -eq 0)
  Check 'installing alone makes Qomra the default for nothing' (@(Left | Where-Object { $_ -notmatch '^task' }).Count -eq 0)

  # the setup window, with "Continue" on every step
  # (what an older install left on waits for the step)
  New-Item -ItemType Directory -Force (Split-Path $settings) | Out-Null
  $older = @(if (Test-Path $settings) { Get-Content $settings }) | Where-Object { ($_ -split ' = ')[0] -notin 'catch_explorer_windows', 'dock_enabled' }
  @('catch_explorer_windows = true', 'dock_enabled = true') + $older | Set-Content $settings
  $env:QAMRA_SETUP = '1'; $p = Start-Qomra 'defaults-setup'; Start-Sleep 10; Shot 'defaults-0'
  Check 'folders and the Dock an older install left on wait for the step' (-not (On 'catch_explorer_windows') -and -not (On 'dock_enabled') -and (Test-Path "$env:APPDATA\Qomra\settings.before-setup.toml"))
  $s = To-Defaults $p; Check 'a screen reader finds the start with Windows, switched off' ($s -and $s.on -eq 'Off')
  for ($i = 1; $i -le 8 -and -not (On 'catch_explorer_windows'); $i++) { Next $p; Start-Sleep 6; Shot "defaults-$i" }
  $env:QAMRA_SETUP = '0'
  Check 'the step turns on folders in Qomra' (Until 30 { On 'catch_explorer_windows' })
  Check 'the step gives Ctrl+Shift+Esc to Qomra''s task manager' (Until 10 { On 'qomra_task_key' })
  Start-Sleep 10; Shot 'defaults-applied'; Check 'the step does not start Qomra with Windows by itself' (-not (Run-Value))
  Check 'the step registers nothing to open folders' (None)
  Check 'the step replaces nothing of Windows'' and installs no service' (-not (Service) -and -not (Get-ItemProperty $ifeo -ErrorAction SilentlyContinue).Debugger)
  Check 'the program that applied it still runs' (-not $p.HasExited)

  # what was chosen works, also after a new start
  function Works($log) {
    $before = [U]::Explorers(); Start-Process explorer.exe -ArgumentList "$env:WINDIR\Web"
    Check "$log`: a folder opened in Explorer opens in Qomra" (Until 20 { Said $log 'explorer catch: took over' }); Start-Sleep 3; Shot "$log-folder"
    Check "$log`: and Explorer's window is gone" (Until 10 { [U]::Explorers() -le $before })
    [U]::Keys(0x5B, 0x45); Check "$log`: Win+E opens Qomra" (Until 15 { Said $log 'win+e: opened a file window' }); Start-Sleep 2; Shot "$log-win-e"
    Check "$log`: Win+E opens no Explorer window" ([U]::Explorers() -le $before)
    # (the layer leaves a Ctrl+Shift+Esc that a program sent to Windows, on purpose, so the chord itself is tried by hand on a real PC)
    Check "$log`: Ctrl+Shift+Esc is taken for Qomra's task manager" (Said $log 'Ctrl+Shift+Esc opens our task manager')
  }
  Works 'defaults-setup'
  Stop-Qomra; $p = Start-Qomra 'defaults-reopen'; Start-Sleep 20
  Check 'Qomra opens again after the step' (-not $p.HasExited); Check 'its programs are all there' (Files); Works 'defaults-reopen'

  # the step as it looks the first time, in both languages, light and dark, at the size it was drawn in (for the comparison with the design)
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { "  the screen stays as it is: $_" }
  Stop-Qomra; $kept = Get-Content $settings; $env:QAMRA_SETUP = '1'
  foreach ($l in 'en', 'ar') { foreach ($t in 'light', 'dark') {
    Remove-Item "$env:APPDATA\Qomra\qamra-setup-defaults" -ErrorAction SilentlyContinue
    $off = 'language', 'theme', 'catch_explorer_windows', 'qomra_task_key'
    @("language = `"$l`"", "theme = `"$t`"") + ($kept | Where-Object { $o = ($_ -split ' = ')[0]; $o -notin $off }) | Set-Content $settings
    $p = Start-Qomra "look-$l-$t"; Start-Sleep 10; for ($i = 1; $i -le 4; $i++) { Shot "step-$l-$t-$i"; Next $p; Start-Sleep 5 }; Shot "look-$l-$t"
    # the question before the service is installed: Escape goes back to the choices, and "without it" installs nothing
    $h = Switch-Of $p $heat; if ($h) { Press $h; Start-Sleep 1; Next $p; Start-Sleep 2 }; Shot "ask-$l-$t"
    Check "$l $t`: Qomra asks before it installs the service" ([bool](Button-Of $p $yes)); [U]::Keys(0x1B); Start-Sleep 1
    Check "$l $t`: Escape closes the question and stays on the step" (-not (Button-Of $p $yes) -and (Switch-Of $p $heat).on -eq 'On')
    Check "$l $t`: nothing was installed" (-not (Service) -and -not (Test-Path $folder)); if ($h) { Press $h; Start-Sleep 1 }
    # (the task manager's program away: what cannot be done says so)
    $s = Switch-Of $p $asAdmin; Rename-Item "$app\argus.exe" 'argus.kept'
    if ($s) { Press $s; Start-Sleep 1; Next $p; Start-Sleep 6 }; Shot "not-done-$l-$t"; Rename-Item "$app\argus.kept" 'argus.exe'; Stop-Qomra
  } }
  $env:QAMRA_SETUP = '0'; $kept | Set-Content $settings

  # the temperature chosen, and then not installed: the rest of the choices are carried out
  Stop-Qomra; (Get-Content $settings) -replace '^qomra_task_key = true', 'qomra_task_key = false' | Set-Content $settings
  Remove-Item "$env:APPDATA\Qomra\qamra-setup-defaults" -ErrorAction SilentlyContinue
  $env:QAMRA_SETUP = '1'; $p = Start-Qomra 'defaults-without'; Start-Sleep 10; To-Defaults $p | Out-Null
  $h = Switch-Of $p $heat; if ($h) { Press $h; Start-Sleep 1; Next $p; Start-Sleep 2 }; $b = Button-Of $p $no; if ($b) { Press $b }; Start-Sleep 5; Shot 'defaults-without'
  Check 'without the service: the question had its button' ([bool]$b); Check 'without the service: the other choices are on' (Until 15 { On 'qomra_task_key' })
  Check 'without the service: it is not installed' (-not (Service) -and -not (Test-Path $folder) -and -not $p.HasExited); $env:QAMRA_SETUP = '0'

  # the start with Windows, chosen by hand
  Stop-Qomra; $env:QAMRA_SETUP = '1'; $p = Start-Qomra 'defaults-autostart'; Start-Sleep 10
  $s = To-Defaults $p; if ($s) { Press $s; Start-Sleep 2; $s = Switch-Of $p $withWindows }; Shot 'autostart-on'
  Check 'the switch says it is on once pressed' ($s -and $s.on -eq 'On'); Next $p; Start-Sleep -Milliseconds 700; Shot 'autostart-applying'
  Check 'chosen by hand, Qomra starts with Windows' (Until 30 { Run-Value })
  $env:QAMRA_SETUP = '0'

  # what an older version left goes at the next start, and whoever had it keeps folders in Qomra
  foreach ($old in 'whole', 'half undone') {
    Stop-Qomra; if ($old -eq 'whole') { Register-Old } else { Undo-Part }
    (Get-Content $settings) -replace '^catch_explorer_windows = true', 'catch_explorer_windows = false' | Set-Content $settings
    $p = Start-Qomra "defaults-old-$($old -replace ' ', '-')"
    Check "an older registration, $old`: taken back" (Until 40 { None })
    Check "an older registration, $old`: folders still open in Qomra" (Until 20 { On 'catch_explorer_windows' })
    Start-Sleep 20; Check "an older registration, $old`: not written again" ((None) -and -not $p.HasExited)
  }
  Stop-Qomra; Register-Old; Check 'an update takes an older registration back by itself' ((Run $Setup '/S') -eq 0 -and (None))
  # (what Qomra's setup asks the task manager for, and the whole of what older versions set up)
  $code = Run "$app\argus.exe" '--qomra-setup +taskmgr +admin +autostart'
  Check "the service, administrator and the task manager's own start are on (answer $code)" ($code -eq (256 + 1 + 4 + 8))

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

  # an antivirus takes the service away and leaves its files: they are removed with the program, and without the program nothing is
  function Orphan { Run "$app\argus.exe" '--qomra-setup +taskmgr' | Out-Null; Run "$app\argus.exe" '--qomra-setup -taskmgr' | Out-Null
    sc.exe stop QomraPrivileged | Out-Null; Start-Sleep 3; sc.exe delete QomraPrivileged | Out-Null; Get-Process argus-service -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
    Remove-Item "$folder\argus-service.exe" -Force -ErrorAction SilentlyContinue; Get-ChildItem $folder -Force -ErrorAction SilentlyContinue | ForEach-Object { "  left behind: $($_.Name)" } }
  Run $Setup '/S /LANG=1033' | Out-Null; Orphan
  Check 'files without a service: the state to try is there' ((Test-Path "$folder\*") -and -not (Service))
  Rename-Item "$app\argus.exe" 'argus.kept'
  Check 'files without a service: uninstall without argus.exe stops' ((Run "$app\uninstall.exe" "/S _?=$app") -eq 2)
  Check 'files without a service: and removed nothing' ((Test-Path "$app\rustyfiles.exe") -and (Test-Path "$folder\*")); Rename-Item "$app\argus.kept" 'argus.exe'
  Run "$app\uninstall.exe" '/S' | Out-Null
  Check 'files without a service: uninstall removes the program' (Until 90 { -not (Test-Path $app) })
  Check 'files without a service: and those files' (Until 10 { -not (Test-Path $folder) }); Clean 'files without a service'
  Shot 'defaults-removed'; $done = $true
} catch { "stopped: $_"; $_.ScriptStackTrace; Shot 'defaults-stopped' }
Copy-Item "$env:APPDATA\Qomra\*.log" $Shots -ErrorAction SilentlyContinue
if (-not $done) { 'FAIL  the test itself broke'; exit 1 }
if ($bad.Count) { "`n$($bad.Count) FAILED"; exit 1 }; "`nall passed"
