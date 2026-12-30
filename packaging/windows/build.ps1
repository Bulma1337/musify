# Packs target\release\musify.exe into dist-native\Musify_<version>_x64-setup.exe.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$version = [regex]::Match((Get-Content "$root\Cargo.toml" -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$makensis = @(
  "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
  "$env:LOCALAPPDATA\tauri\NSIS\Bin\makensis.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $makensis) {
  choco install nsis -y --no-progress | Out-Null
  $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
}
$setup = "$root\dist-native\Musify_${version}_x64-setup.exe"
New-Item -ItemType Directory -Force (Split-Path $setup) | Out-Null
# makensis works in the folder of the script, so every path is absolute.
& $makensis /V2 /WX "/DVERSION=$version" "/DINPUT=$root\target\release\musify.exe" "/DOUTPUT=$setup" "$PSScriptRoot\installer.nsi"
if ($LASTEXITCODE -ne 0) { throw "makensis ended with $LASTEXITCODE" }
Write-Host "$setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
