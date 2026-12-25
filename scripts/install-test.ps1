# Installs, updates and removes Qomra on the build machine, and kills the Dock in every way: Windows' taskbar must always come back,
# and an installed rustyfiles or Argus beside it must stay as it was.
param([string]$Setup, [string]$Shots)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Shots | Out-Null; $Shots = (Resolve-Path $Shots).Path; $Setup = (Resolve-Path $Setup).Path
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class T {
  [StructLayout(LayoutKind.Sequential)] public struct D { public int cb; public IntPtr h; public uint m, e; public int l, t, r, b; public IntPtr p; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("shell32.dll")] static extern UIntPtr SHAppBarMessage(uint m, ref D d);
  public static string Bar() { IntPtr h = IntPtr.Zero;
    while ((h = FindWindowEx(IntPtr.Zero, h, "Shell_TrayWnd", null)) != IntPtr.Zero) { uint p; GetWindowThreadProcessId(h, out p);
      // (a window of a process that is just ending is passed over)
      try { if (System.Diagnostics.Process.GetProcessById((int)p).ProcessName == "explorer") return IsWindowVisible(h) ? "visible" : "hidden"; } catch (System.Exception) { } }
    return "none"; }
  public static bool AutoHide() { var d = new D(); d.cb = Marshal.SizeOf(d); return ((ulong)SHAppBarMessage(4, ref d) & 1) != 0; }
}
"@
$env:QAMRA_SETUP = '0'; $env:RUST_LOG = 'info'
$app = "$env:LOCALAPPDATA\Programs\Qomra"; $data = "$env:APPDATA\Qomra"; $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Qomra'
$bad = [System.Collections.Generic.List[string]]::new()
function Check($what, $ok) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $bad.Add($what) } }
function Until($seconds, $test) { for ($i = 0; $i -lt $seconds * 2; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 500 }; return [bool](& $test) }
function Mine { @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$app\", 'OrdinalIgnoreCase') }) }
function Shot($name) { $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $i.Save("$Shots\$name.png"); $g.Dispose(); $i.Dispose() }
function Back($how) { Check "$how`: Windows' taskbar is back" (Until 20 { [T]::Bar() -eq 'visible' }); Check "$how`: its auto-hide is off again" (Until 10 { -not [T]::AutoHide() }) }
function Dock($how) { Start-Process "$app\rustyfiles.exe" -ArgumentList $env:TEMP -RedirectStandardError "$Shots\install-$how.log"
  Check "$how`: the Dock hides the taskbar" (Until 40 { [T]::Bar() -eq 'hidden' }); Start-Sleep 3 }
function Run($file, $arguments) { $p = Start-Process $file -ArgumentList $arguments -PassThru; if (-not $p.WaitForExit(120000)) { $p.Kill(); $bad.Add("$file did not end") }; $p.ExitCode }
# an installed rustyfiles and Argus beside Qomra
$old = "$env:LOCALAPPDATA\rustyfiles\current\rustyfiles.exe"
New-Item -ItemType Directory -Force (Split-Path $old), "$env:APPDATA\rustyfiles", "$env:APPDATA\dev.argus.taskmanager" | Out-Null
Copy-Item "$env:WINDIR\System32\ping.exe" $old; Copy-Item $old "$env:LOCALAPPDATA\rustyfiles\rustyfiles_dialog.dll"
'theirs' | Set-Content "$env:APPDATA\rustyfiles\settings.toml"; 'theirs' | Set-Content "$env:APPDATA\dev.argus.taskmanager\settings.json"
$c = 'HKCU:\Software\Classes'
$theirs = [ordered]@{ "$c\Folder\shell\open\command" = "`"$old`" `"%1`""; "$c\CLSID\{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}\InprocServer32" = "$env:LOCALAPPDATA\rustyfiles\rustyfiles_dialog.dll"; "$c\rustyfiles.Archive" = 'theirs' }
foreach ($k in $theirs.Keys) { New-Item -Force $k | Out-Null; Set-ItemProperty $k '(default)' $theirs[$k] }
if (-not (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run')) { New-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' | Out-Null }
Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' 'rustyfiles' "`"$old`" --background"
# the helper with administrator rights that the original leaves behind, also after it is removed: a task that says when it runs
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value; $ran = "$env:PUBLIC\helper-ran.txt"
New-Item -ItemType Directory -Force "$env:ProgramFiles\rustyfiles-helper" | Out-Null; Copy-Item $old "$env:ProgramFiles\rustyfiles-helper\rustyfiles-elevated.exe"
Register-ScheduledTask -TaskName "rustyfiles helper $sid" -Action (New-ScheduledTaskAction -Execute 'cmd.exe' -Argument "/c echo ran > `"$ran`"") -RunLevel Highest -Force | Out-Null
$other = Start-Process $old -ArgumentList '-t', '127.0.0.1' -PassThru -WindowStyle Hidden
function Theirs($how) { $same = -not $other.HasExited -and (Get-Content "$env:APPDATA\rustyfiles\settings.toml") -eq 'theirs' -and (Get-Content "$env:APPDATA\dev.argus.taskmanager\settings.json") -eq 'theirs' -and (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').rustyfiles
  foreach ($k in $theirs.Keys) { if ((Get-ItemProperty $k -ErrorAction SilentlyContinue).'(default)' -ne $theirs[$k]) { "  changed: $k"; $same = $false } }
  Check "$how`: rustyfiles and Argus beside it are untouched" $same }
"taskbar at first: $([T]::Bar()), auto-hide $([T]::AutoHide())"

# what a person sees: the language question, then the first page in both languages; closed without installing
$p = Start-Process $Setup -PassThru; Start-Sleep 4; Shot 'setup-language'; $p.Kill()
foreach ($l in 1025, 1033) { $p = Start-Process $Setup -ArgumentList "/LANG=$l" -PassThru; Start-Sleep 4; Shot "setup-$l"; $p.Kill() }
Check 'the closed setup installed nothing' (-not (Test-Path $app))
Check 'install ends well' ((Run $Setup '/S') -eq 0)
foreach ($f in 'rustyfiles.exe', 'rustyfiles-shellguard.exe', 'argus.exe', 'uninstall.exe') { Check "installed: $f" (Test-Path "$app\$f") }
Check 'it is in Windows'' list of apps' ((Get-ItemProperty $key).DisplayName -eq 'Qomra')
Check 'Start menu: two shortcuts' (@(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Filter '*.lnk' | Where-Object Name -match 'Qomra|قمرة').Count -eq 2)
Check 'first settings are there' (Test-Path "$data\settings.toml")
Theirs 'install'
$s = "$data\settings.toml"; "dock_enabled = true`ndock_one_switch = true`n" + (Get-Content $s -Raw) | Set-Content $s

Dock 'on'; Shot 'install-dock'
Check 'settings and state are in Qomra''s folder' (Test-Path "$data\shell-state.json")
Mine | Where-Object Name -eq 'rustyfiles' | Stop-Process -Force; Back 'the Dock killed'; Shot 'install-killed'
Get-Process | Where-Object { $_.Path -like "$app\*" } | Stop-Process -Force
Dock 'again'; Mine | Stop-Process -Force; Start-Sleep 2
"the Dock and its guard killed together: $([T]::Bar()), auto-hide $([T]::AutoHide())"
Check 'the shortcut that brings the taskbar back ends well' ((Run "$app\rustyfiles-shellguard.exe" '--restore-taskbar') -eq 0); Back 'the shortcut'
# both ended together, then the Dock is off at the next start: Qomra itself brings the taskbar back
Dock 'both'; Mine | Stop-Process -Force; Start-Sleep 2; (Get-Content $s) -replace '^dock_enabled = true', 'dock_enabled = false' | Set-Content $s
Start-Process "$app\rustyfiles.exe" -ArgumentList $env:TEMP -RedirectStandardError "$Shots\install-both-next.log"; Back 'the Dock and its guard killed, next start without a Dock'
Mine | Stop-Process -Force; Start-Sleep 2; (Get-Content $s) -replace '^dock_enabled = false', 'dock_enabled = true' | Set-Content $s
Dock 'explorer'; Stop-Process -Name explorer -Force; Start-Sleep 12; if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 8 }
Mine | Where-Object Name -eq 'rustyfiles' | Stop-Process -Force; Back 'Explorer restarted, then the Dock killed'
Mine | Stop-Process -Force
Dock 'update'; Check 'update over a running Qomra ends well' ((Run $Setup '/S') -eq 0); Back 'update'; Check 'update: the old programs ended' ((Mine).Count -eq 0)
Check 'update: the settings stay' ((Get-Content $s -Raw) -match 'dock_enabled = true'); Theirs 'update'
# a file held for a moment (an antivirus reading it) only delays an update; one held for good stops it before anything is replaced
function Hold($seconds) { Start-Job { param($f, $s) $h = [IO.File]::Open($f, 'Open', 'Read', 'Read'); 'held'; Start-Sleep $s; $h.Close() } -ArgumentList "$app\argus.exe", $seconds }
$guard = "$app\rustyfiles-shellguard.exe"; $size = (Get-Item $guard).Length
function Mark { [IO.File]::AppendAllText($guard, 'old') }
Mark; $j = Hold 8; Until 20 { Receive-Job $j -Keep } | Out-Null
Check 'update: a file held for a moment only delays it' ((Run $Setup '/S') -eq 0 -and (Get-Item $guard).Length -eq $size); $j | Remove-Job -Force
Mark; $j = Hold 300; Until 20 { Receive-Job $j -Keep } | Out-Null
Check 'update: a file that stays held stops it, and says so' ((Run $Setup '/S') -eq 2)
Check 'update: a stopped update replaced nothing' ((Get-Item $guard).Length -eq $size + 3); $j | Remove-Job -Force
Check 'update: the next try ends well' ((Run $Setup '/S') -eq 0 -and (Get-Item $guard).Length -eq $size)
# started through the Start menu, with nothing set in the environment: the task manager beside it is found
Dock 'uninstall'; Start-Process "$app\argus.exe"; Start-Sleep 8; Check 'the task manager runs from the installed folder' (@(Mine | Where-Object Name -eq 'argus').Count -ge 1); Shot 'install-tasks'
Run "$app\uninstall.exe" '/S' | Out-Null
Check 'uninstall: the folder is gone' (Until 60 { -not (Test-Path $app) }); Back 'uninstall'
Check 'uninstall: nothing of it runs' ((Mine).Count -eq 0); Check 'uninstall: gone from the list of apps' (-not (Test-Path $key))
Check 'uninstall: no shortcuts left' (@(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Filter '*.lnk' | Where-Object Name -match 'Qomra|قمرة').Count -eq 0)
Check 'uninstall: nothing in Run, classes or tasks' (-not (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run').Qomra -and -not (Test-Path "$c\Qomra.Archive") -and -not (schtasks /Query /FO CSV 2>$null | Select-String 'Qomra start'))
Check 'uninstall: the settings stay unless asked' (Test-Path $s); Theirs 'uninstall'; Shot 'install-removed'
# settings that were kept: the welcome comes again with the next install, and stays away after an update
foreach ($m in 'qamra-setup-seen', 'qamra-setup-defaults') { '' | Set-Content "$data\$m" }
Run $Setup '/S' | Out-Null; Check 'installed again: the welcome and setup come again' (-not (Test-Path "$data\qamra-setup-seen") -and -not (Test-Path "$data\qamra-setup-defaults"))
'' | Set-Content "$data\qamra-setup-seen"; Run $Setup '/S' | Out-Null; Check 'an update does not bring them again' (Test-Path "$data\qamra-setup-seen")
# a program that cannot be closed, as one that runs as administrator: the uninstall stops, and can be tried again
$j = Hold 300; Until 20 { Receive-Job $j -Keep } | Out-Null
Check 'uninstall: a program that stays open stops it, and says so' ((Run "$app\uninstall.exe" "/S _?=$app") -eq 2)
Check 'uninstall: a stopped one can be tried again' ((Test-Path "$app\uninstall.exe") -and (Test-Path $key) -and (Test-Path "$app\rustyfiles.exe")); $j | Remove-Job -Force
# an antivirus ends and takes away the Dock and its guard: the uninstaller alone brings the taskbar back
"dock_enabled = true`n" + ((Get-Content $s | Where-Object { $_ -notmatch '^dock_enabled' }) -join "`n") | Set-Content $s
Dock 'taken'; Mine | Stop-Process -Force; Start-Sleep 2; Remove-Item "$app\rustyfiles.exe", $guard -Force
Run "$app\uninstall.exe" '/S' | Out-Null; Check 'uninstall without its programs: the folder is gone' (Until 60 { -not (Test-Path $app) }); Back 'uninstall without its programs'
Run $Setup '/S' | Out-Null; Run "$app\uninstall.exe" '/S /DELETESETTINGS' | Out-Null
Check 'uninstall with settings: nothing left' (Until 60 { -not (Test-Path $app) -and -not (Test-Path $data) -and -not (Test-Path "$env:APPDATA\app.qomra.taskmanager") })
Check 'the original''s administrator helper was never started, and is still there' (-not (Test-Path $ran) -and (Get-ScheduledTask "rustyfiles helper $sid" -ErrorAction SilentlyContinue))
Check 'Qomra set up no administrator helper of its own' (-not (Get-ScheduledTask 'Qomra helper*' -ErrorAction SilentlyContinue) -and -not (Test-Path "$env:ProgramFiles\Qomra-helper"))
# (the trap itself works: started by hand, it leaves its mark)
Start-ScheduledTask "rustyfiles helper $sid"; Check 'the trap works' (Until 20 { Test-Path $ran })
$other.Kill(); Copy-Item "$env:APPDATA\Qomra\*.log" $Shots -ErrorAction SilentlyContinue
if ($bad.Count) { "`n$($bad.Count) FAILED"; exit 1 }; "`nall passed"
