# The figures of the site: rustyfiles.exe --speed-test on an installed copy, and what the machine is.
param([string]$Setup, [string]$Out)
New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path
$env:QAMRA_SETUP = '0'
Start-Process $Setup -ArgumentList '/S' -Wait
$app = "$env:LOCALAPPDATA\Programs\Qomra"
# stopped halfway: it ends by itself, leaves no test files and no window behind, and says so
$q = Start-Process "$app\rustyfiles.exe" -ArgumentList '--speed-test', "$Out\stopped.json" -PassThru
Start-Sleep 25; New-Item "$Out\stopped.json.stop" | Out-Null; $w = [Diagnostics.Stopwatch]::StartNew()
if (-not $q.WaitForExit(90000)) { $q.Kill(); throw 'the stopped test did not end' }
"stopped while it made its files: ended after $([math]::Round($w.Elapsed.TotalSeconds)) s"
Start-Sleep 2
if ((Get-Content "$Out\stopped.json" -Raw | ConvertFrom-Json).error -notmatch 'stopped|cancelled') { throw 'the stopped test does not say so' }
if (Test-Path "$env:LOCALAPPDATA\Qomra\bench") { throw 'the stopped test left files' }
if (Get-Process rustyfiles, argus -ErrorAction SilentlyContinue) { throw 'the stopped test left a program' }
'stopped while it made its files: clean'
# and once more while windows are being opened and closed
$q = Start-Process "$app\rustyfiles.exe" -ArgumentList '--speed-test', "$Out\stopped2.json" -PassThru
$t = [Diagnostics.Stopwatch]::StartNew()
while ($t.Elapsed.TotalSeconds -lt 300 -and -not (Get-Process rustyfiles -ErrorAction SilentlyContinue | Where-Object Id -ne $q.Id)) { Start-Sleep -Milliseconds 500 }
Start-Sleep 8; New-Item "$Out\stopped2.json.stop" | Out-Null; $w.Restart()
if (-not $q.WaitForExit(90000)) { $q.Kill(); throw 'the second stopped test did not end' }
"stopped among the windows: ended after $([math]::Round($w.Elapsed.TotalSeconds)) s"
Start-Sleep 2
if ((Get-Content "$Out\stopped2.json" -Raw | ConvertFrom-Json).error -notmatch 'stopped|cancelled') { throw 'the second stopped test does not say so' }
if (Test-Path "$env:LOCALAPPDATA\Qomra\bench") { throw 'the second stopped test left files' }
if (Get-Process rustyfiles, argus -ErrorAction SilentlyContinue) { throw 'the second stopped test left a program' }
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { throw 'Explorer is gone' }
'stopped among the windows: clean'
$p = Start-Process "$app\rustyfiles.exe" -ArgumentList '--speed-test', "$Out\speed.json" -PassThru -RedirectStandardError "$Out\speed.log"
if (-not $p.WaitForExit(2400000)) { $p.Kill(); throw 'the speed test did not end' }
$os = Get-CimInstance Win32_OperatingSystem; $c = Get-CimInstance Win32_ComputerSystem
[ordered]@{ os = $os.Caption; build = $os.BuildNumber; model = "$($c.Manufacturer) $($c.Model)"; ram = [math]::Round($c.TotalPhysicalMemory / 1GB); cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
  threads = $c.NumberOfLogicalProcessors; disks = @(Get-PhysicalDisk | ForEach-Object { "$($_.FriendlyName) $($_.MediaType) $($_.BusType)" }); gpu = @((Get-CimInstance Win32_VideoController).Name)
  defender = "$((Get-MpComputerStatus -ErrorAction SilentlyContinue).RealTimeProtectionEnabled)"; date = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd') } | ConvertTo-Json | Set-Content "$Out\machine.json"
$j = Get-Content "$Out\speed.json" -Raw | ConvertFrom-Json
if ($j.error) { throw $j.error }
if ((Get-Content "$Out\speed.json" -Raw) -match '\\\\Users|\\\\Windows') { throw 'the results name a folder' }
foreach ($o in $j.results.open) { "$($o.test)"; foreach ($a in $o.apps) { "  $($a.app): $(($a.runs | ForEach-Object { "$([math]::Round($_.settled_ms))$(if ($_.shared) {'*'})$(if ($_.timed_out) {'!'})" }) -join ', ') $($a.error)" } }
$j.results.engines | ConvertTo-Json -Depth 5
foreach ($t in $j.task_manager, $j.windows_task_manager) { "$($t.exe): window $(($t.runs | ForEach-Object { [math]::Round($_.window_ms) }) -join ', '); settled $(($t.runs | ForEach-Object { [math]::Round($_.settled_ms) }) -join ', '); memory MB $(($t.runs | ForEach-Object { [math]::Round($_.private_ws / 1MB) }) -join ', ') $($t.error)" }
Get-Content "$Out\machine.json"
