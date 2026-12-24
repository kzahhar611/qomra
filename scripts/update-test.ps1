# Updates an installed Qomra from inside the program, as a person does it, on the build machine only. GitHub is played by this machine:
# its two names lead here, with a certificate made for the test, so the program under test is the released one, unchanged.
param([string]$Setup, [string]$Shots, [string]$Offer = '9.0.0')
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'only for the build machine: it changes the hosts file and the trusted certificates' }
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
function Check($what, $ok) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $bad.Add($what); Shot 'update-failed'; throw "failed: $what" } }
function Until($seconds, $test) { for ($i = 0; $i -lt $seconds * 2; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 500 }; return [bool](& $test) }
function Shot($name) { $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $i.Save("$Shots\$name.png"); $g.Dispose(); $i.Dispose() }
# the button with this name in Qomra's window, as soon as it is there (a download of the whole setup may come before it)
function Button($name) {
  $e = $null
  for ($i = 0; $i -lt 120 -and -not $e; $i++) {
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $mine = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty), $first.Id
    $named = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    foreach ($w in $root.FindAll('Children', $mine)) { $e = $w.FindFirst('Descendants', $named); if ($e) { break } }
    if (-not $e) { Start-Sleep 1 }
  }
  $e
}
function Press($name) {
  $e = Button $name; Check "the button is there: $name" ($null -ne $e)
  $r = $e.Current.BoundingRectangle; [U]::Click([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
}
$app = "$env:LOCALAPPDATA\Programs\Qomra"; $updates = "$env:LOCALAPPDATA\Qomra\updates"; $file = "Qomra-$Offer-setup.exe"; $repo = 'kzahhar611/qomra'
$env:QAMRA_SETUP = '0'; $env:RUST_LOG = 'info'
# the console of the build stays out of the way of the clicks
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.ProcessName -ne 'explorer' } | ForEach-Object { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }

$ca = New-SelfSignedCertificate -Subject 'CN=Qomra update test' -CertStoreLocation Cert:\LocalMachine\My -KeyUsage CertSign, DigitalSignature -TextExtension '2.5.29.19={critical}{text}ca=1'
$leaf = New-SelfSignedCertificate -DnsName 'github.com', 'api.github.com' -Signer $ca -CertStoreLocation Cert:\LocalMachine\My
Export-Certificate -Cert $ca -FilePath "$env:RUNNER_TEMP\ca.cer" | Out-Null; Import-Certificate "$env:RUNNER_TEMP\ca.cer" -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
netsh http add sslcert ipport=0.0.0.0:443 certhash=$($leaf.Thumbprint) appid='{7d3a1f0e-54c1-4c7e-9a53-0f6a5d1e9b11}' | Out-Null
$hosts = "$env:WINDIR\System32\drivers\etc\hosts"; $kept = Get-Content $hosts -Raw
$state = "$env:RUNNER_TEMP\fingerprint.txt"; $asked = "$env:RUNNER_TEMP\asked.txt"
$true256 = (Get-FileHash $Setup -Algorithm SHA256).Hash.ToLower(); ('0' * 64) | Set-Content $state
$server = Start-ThreadJob -ArgumentList $Setup, $file, $repo, $Offer, $state, $asked -ScriptBlock {
  param($Setup, $file, $repo, $Offer, $state, $asked)
  $program = [IO.File]::ReadAllBytes($Setup)
  $l = [System.Net.HttpListener]::new(); $l.Prefixes.Add('https://+:443/'); $l.Start()
  $base = "https://github.com/$repo/releases/download/v$Offer"
  $body = "## العربية`n- تجربة التحديث من جوه البرنامج`n- الإصدار ده للاختبار بس`n## English`n- A try of the update inside the app`n- This release is only for the test"
  $list = ConvertTo-Json -Depth 6 -InputObject @(@{ tag_name = "v$Offer"; draft = $false; prerelease = $Offer.Contains('-'); body = $body; assets = @(
    @{ name = $file; size = (Get-Item $Setup).Length; browser_download_url = "$base/$file" }, @{ name = "$file.sha256"; size = 100; browser_download_url = "$base/$file.sha256" }) })
  while (-not (Test-Path "$state.end")) {
    $next = $l.GetContextAsync(); while (-not $next.Wait(300)) { if (Test-Path "$state.end") { $l.Abort(); return } }
    $c = $next.Result; $u = $c.Request.Url; "$($u.Host)$($u.AbsolutePath)" | Add-Content $asked
    $bytes = if ($u.Host -eq 'api.github.com') { [Text.Encoding]::UTF8.GetBytes($list) }
      elseif ($u.AbsolutePath.EndsWith("/$file.sha256")) { [Text.Encoding]::ASCII.GetBytes("$((Get-Content $state -Raw).Trim())  $file`n") }
      elseif ($u.AbsolutePath.EndsWith("/$file")) { , $program } else { $c.Response.StatusCode = 404; [byte[]]@() }
    try { $c.Response.ContentLength64 = $bytes.Length; $c.Response.OutputStream.Write($bytes, 0, $bytes.Length); $c.Response.Close() } catch { }
  }
}
try {
  Add-Content $hosts "`r`n127.0.0.1 github.com`r`n127.0.0.1 api.github.com"; ipconfig /flushdns | Out-Null; Start-Sleep 2
  $p = Start-Process $Setup -ArgumentList '/S', '/LANG=1033' -PassThru; $p.WaitForExit(120000) | Out-Null
  Check 'the version before is installed' (Test-Path "$app\rustyfiles.exe")
  # a file that only an install brings back
  $mark = Get-ChildItem "$app\licenses" -File | Select-Object -First 1; Remove-Item $mark.FullName
  $first = Start-Process "$app\rustyfiles.exe" -ArgumentList '--settings=general' -PassThru -RedirectStandardError "$Shots\update-app.log"
  Check 'it asks GitHub by itself' (Until 60 { (Test-Path $asked) -and (Select-String -Quiet 'api.github.com' $asked) }); Start-Sleep 3; Shot 'update-1-offer'
  Check 'nothing is downloaded before a click' (-not (Select-String -Quiet 'releases/download' $asked))
  # a file whose fingerprint is not the published one
  Press 'Download update'; Check 'the click downloads' (Until 30 { Select-String -Quiet "$file`$" $asked })
  Check 'a file that is not the published one is refused' ($null -ne (Button 'Download again')); Shot 'update-2-mismatch'
  Check 'a wrong file is deleted' (-not (Get-ChildItem $updates -File -ErrorAction SilentlyContinue)); Check 'and nothing was installed' (-not (Test-Path $mark.FullName) -and -not $first.HasExited)
  # the published one
  $true256 | Set-Content $state
  Press 'Download again'; Check 'the right file is kept' (Until 120 { Test-Path "$updates\$file" }); Start-Sleep 4; Shot 'update-3-ready'
  Press 'Install and reopen'; Check 'Qomra closes for its setup' (Until 40 { $first.HasExited }); Start-Sleep 5; Shot 'update-4-setup'
  foreach ($i in 1, 2) { [System.Windows.Forms.SendKeys]::SendWait('{ENTER}'); Start-Sleep 3 }
  Check 'the setup replaced the program' (Until 90 { Test-Path $mark.FullName }); Start-Sleep 8; Shot 'update-5-done'
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  Check 'Qomra opens again' (Until 30 { @(Get-Process rustyfiles -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $first.Id }).Count -gt 0 }); Start-Sleep 8; Shot 'update-6-open'
  $done = $true
} catch { "stopped: $_" } finally {
  'end' | Set-Content "$state.end"
  Set-Content $hosts $kept; ipconfig /flushdns | Out-Null
  netsh http delete sslcert ipport=0.0.0.0:443 | Out-Null
  Remove-Item "Cert:\LocalMachine\Root\$($ca.Thumbprint)", "Cert:\LocalMachine\My\$($ca.Thumbprint)", "Cert:\LocalMachine\My\$($leaf.Thumbprint)"
}
if ($bad.Count) { "asked:"; Get-Content $asked -ErrorAction SilentlyContinue; Receive-Job $server -ErrorAction Continue; [Environment]::Exit(1) }
if (-not $done) { 'FAIL  the test itself broke'; [Environment]::Exit(1) }
'all passed'
[Environment]::Exit(0)
