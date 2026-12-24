# Puts what the setup installs into one folder: the programs, the theme, the first settings of each language and the licences.
param([string]$Bin, [string]$Out)
New-Item -ItemType Directory -Force "$Out/data/rusty/themes/qamra/fonts", "$Out/licenses" | Out-Null
foreach ($f in 'rustyfiles.exe', 'rustyfiles-shellguard.exe', 'argus.exe') { if (-not (Test-Path "$Bin/$f")) { throw "$f is missing" }; Copy-Item "$Bin/$f" $Out }
foreach ($l in @('ar', 'ar-SA'), @('en', 'en-US')) {
  New-Item -ItemType Directory -Force "$Out/first/$($l[0])" | Out-Null
  (Get-Content theme/settings.toml -Raw).Replace('language = "ar"', "language = `"$($l[0])`"") | Set-Content -NoNewline "$Out/first/$($l[0])/settings.toml"
  (Get-Content theme/argus-settings.json -Raw).Replace('"ar-SA"', "`"$($l[1])`"") | Set-Content -NoNewline "$Out/first/$($l[0])/settings.json"
}
Copy-Item theme/theme.toml "$Out/data/rusty/themes/qamra"
Copy-Item theme/fonts/* "$Out/data/rusty/themes/qamra/fonts"
Copy-Item licenses/* "$Out/licenses"
Copy-Item LICENSE "$Out/licenses/AGPL-3.0.txt"
