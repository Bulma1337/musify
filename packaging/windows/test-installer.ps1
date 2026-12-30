# Tries the installer on an empty computer (CI only: it replaces an installed Musify).
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Only for CI: this installs and removes Musify.' }

$setup = (Get-Item "$PSScriptRoot\..\..\dist-native\*-setup.exe").FullName
$folder = "$env:LOCALAPPDATA\Musify"
$exe = "$folder\musify.exe"
$data = "$env:APPDATA\io.github.bulma1337.musify"
$local = "$env:LOCALAPPDATA\io.github.bulma1337.musify"
$startMenu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Musify.lnk"
$desktop = "$([Environment]::GetFolderPath('Desktop'))\Musify.lnk"
$login = 'server:test.io.github.bulma1337.musify'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Musify'

function Test-That([string]$What, [bool]$Ok) {
  if (-not $Ok) { throw "NOT: $What" }
  Write-Host "ok: $What"
}
function Get-ShortcutId([string]$Path) {
  $folder = (New-Object -ComObject Shell.Application).Namespace((Split-Path $Path))
  $folder.ParseName((Split-Path $Path -Leaf)).ExtendedProperty('System.AppUserModel.ID')
}
function Invoke-Setup([string]$Path, [string[]]$Options) {
  $process = Start-Process $Path -ArgumentList $Options -PassThru
  # Without the handle PowerShell forgets the exit code.
  $null = $process.Handle
  if (-not $process.WaitForExit(180000)) { throw "$Path hangs" }
  Test-That "$(Split-Path $Path -Leaf) $Options ends with 0 (was $($process.ExitCode))" ($process.ExitCode -eq 0)
}

# Installs a published version 1 with something of the user's in its folders and updates it. With
# -Start it runs once before: 1.2.3 then copies what only its browser engine knew. It does so when
# somebody is signed in, so there is a server that cannot be reached: Musify opens offline.
function Test-Update([string]$From, [switch]$Start) {
  Write-Host "--- update from $From"
  $old = New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\old-$From"
  gh release download "v$From" --repo Bulma1337/musify --pattern '*x64-setup.exe' --dir $old
  if ($LASTEXITCODE -ne 0) { throw "$From could not be downloaded" }
  Invoke-Setup (Get-Item "$old\*.exe").FullName '/S'
  Test-That "version $From is installed" ((Get-Item $exe).VersionInfo.ProductVersion -like "$From*")
  New-Item -ItemType Directory -Force $data, "$local\EBWebView\Default" | Out-Null
  Set-Content "$data\settings.json" '{"musify.settings":"{\"state\":{\"accent\":\"ocean\",\"discordPresence\":false},\"version\":0}"}'
  Set-Content "$local\EBWebView\Default\old" 'x'
  Remove-Item $desktop -ErrorAction SilentlyContinue
  if ($Start) {
    Set-Content "$data\servers.json" '{"servers":[{"id":"test","kind":"subsonic","name":"Test","url":"http://127.0.0.1:9","username":"test","addedAt":"2026-01-01T00:00:00.000Z"}],"activeServerId":"test"}'
    cmdkey "/generic:$login" '/user:server:test' '/pass:test' | Out-Null
    Start-Process $exe
    for ($i = 0; $i -lt 120 -and -not (Test-Path "$data\webview.json"); $i++) { Start-Sleep -Milliseconds 500 }
    Test-That 'it copied its panel sizes for version 2' (Test-Path "$data\webview.json")
    Get-Content "$data\webview.json"
  }

  # As the updater of version 1 starts it.
  Invoke-Setup $setup '/P', '/UPDATE', '/R'
  $new = (Get-Item $exe).VersionInfo.ProductVersion
  Test-That "the new version is installed ($new)" ($new -like '2.*')
  Test-That 'Windows lists the new version' ((Get-ItemProperty $uninstall).DisplayVersion -eq $new)
  Test-That 'the entry in the start menu is still there' (Test-Path $startMenu)
  Test-That 'it belongs to Musify' ((Get-ShortcutId $startMenu) -eq 'io.github.bulma1337.musify')
  Test-That 'the deleted shortcut on the desktop stays away' (-not (Test-Path $desktop))
  Start-Sleep 8
  Get-Content "$local\logs\Musify.log" -ErrorAction SilentlyContinue | Select-Object -Last 30
  Test-That 'it was started after the update' ($null -ne (Get-Process musify -ErrorAction SilentlyContinue))
  Test-That 'the settings are still there' ((Get-Content "$data\settings.json" -Raw) -match 'ocean')
  Test-That 'the old browser data is gone' (-not (Test-Path "$local\EBWebView\Default\old"))
  if ($Start) {
    Test-That 'with its whole folder' (-not (Test-Path "$local\EBWebView"))
    Test-That 'the copy is still there' (Test-Path "$data\webview.json")
    Test-That 'the server is still there' ((Get-Content "$data\servers.json" -Raw) -match '127\.0\.0\.1:9')
    Test-That 'and its password' ((cmdkey "/list:$login" | Out-String) -match 'User: server:test')
  }
}
function Uninstall-Musify {
  # The uninstaller copies itself elsewhere and goes on from there.
  Start-Process "$folder\uninstall.exe" -ArgumentList '/S' -Wait
  for ($i = 0; $i -lt 40 -and (Test-Path $exe); $i++) { Start-Sleep -Milliseconds 500 }
  Start-Sleep 1
  Test-That 'the program is gone' (-not (Test-Path $folder))
}

Test-Update '1.2.2'
Uninstall-Musify
Remove-Item $data, $local -Recurse -Force
Test-Update '1.2.3' -Start

# The same version again by hand, while Musify runs.
Invoke-Setup $setup '/S'
Test-That 'it was closed for that' ($null -eq (Get-Process musify -ErrorAction SilentlyContinue))
Test-That 'the shortcut on the desktop is made' (Test-Path $desktop)
Test-That 'and belongs to Musify' ((Get-ShortcutId $desktop) -eq 'io.github.bulma1337.musify')

Uninstall-Musify
Test-That 'its shortcuts are gone' (-not (Test-Path $startMenu) -and -not (Test-Path $desktop))
Test-That 'Windows does not list it any more' (-not (Test-Path $uninstall))
Test-That "the user's data stays" (Test-Path "$data\settings.json")
