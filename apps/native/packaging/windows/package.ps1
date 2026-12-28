# Builds the native app and its Windows installer. It never installs or runs anything.
#
# The updater key comes from VERRE_UPDATER_PUBKEY at build time, as in the Tauri build.
# `-Identity` builds a test copy under another product name, identifier and registry keys, so
# installing it never touches an installed Verre.
[CmdletBinding()]
param(
    [string]$Identity = "",
    # The installer's version; the workspace version when empty.
    [string]$Version = "",
    [string]$Target = "",
    [string]$OutDir = "",
    [string]$Features = "",
    [string]$SignThumbprint = $env:VERRE_WINDOWS_SIGNING_THUMBPRINT,
    [switch]$SkipBuild,
    # Test identities only: a silent uninstall also removes the data folder.
    [switch]$TestDeleteData
)

$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $false
$repo = (Resolve-Path (Join-Path $PSScriptRoot "../../../..")).Path

if ($Identity -ieq "Verre") { $Identity = "" }
if ($Identity -and $Identity -notmatch '^[A-Za-z0-9]+$') { throw "-Identity must be letters and digits" }
if ($TestDeleteData -and -not $Identity) { throw "-TestDeleteData needs a test -Identity" }
$product = if ($Identity) { $Identity } else { "Verre" }
$suffix = if ($Identity) { "." + $Identity.ToLowerInvariant() } else { "" }
$appId = "io.github.eveningstudy.verre$suffix"
$publisher = if ($Identity) { "${Identity}Publisher" } else { "github" }
$binary = if ($Identity) { "$($Identity.ToLowerInvariant())-desktop" } else { "verre-desktop" }

if (-not $Version) {
    $match = Select-String -Path (Join-Path $repo "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw "No workspace version in Cargo.toml" }
    $Version = $match.Matches[0].Groups[1].Value
}
$version4 = ($Version -replace '[-+].*$', '') + ".0"

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo "target" }
if ($Target) { $targetDir = Join-Path $targetDir $Target }
if (-not $OutDir) { $OutDir = Join-Path $targetDir "native/package" }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$stage = Join-Path $OutDir "$binary.exe"

if (-not $SkipBuild) {
    $cargoArgs = @("build", "--locked", "--profile", "native", "-p", "verre-native", "--manifest-path", (Join-Path $repo "Cargo.toml"))
    if ($Target) { $cargoArgs += @("--target", $Target) }
    if ($Features) { $cargoArgs += @("--features", $Features) }
    $previous = $env:VERRE_PACKAGE_IDENTITY
    try {
        $env:VERRE_PACKAGE_IDENTITY = $Identity
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally {
        $env:VERRE_PACKAGE_IDENTITY = $previous
    }
    # The installed app keeps the program name of the WebView shell.
    Copy-Item -LiteralPath (Join-Path $targetDir "native/verre-native.exe") -Destination $stage -Force
}
if (-not (Test-Path -LiteralPath $stage)) { throw "Nothing to package at $stage" }
# The exe carries the identity it was built for; never wrap it in another one's installer.
$built = (Get-Item -LiteralPath $stage).VersionInfo.ProductName
if ($built -cne $product) { throw "$stage was built as '$built', not '$product'" }

$signtool = ""
if ($SignThumbprint) {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
        Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    if (-not $signtool) { throw "signtool.exe was not found" }
    if (-not $SkipBuild) {
        & $signtool sign /fd SHA256 /td SHA256 /tr http://timestamp.digicert.com /sha1 $SignThumbprint $stage
        if ($LASTEXITCODE -ne 0) { throw "signtool failed for $stage" }
    }
}

$makensis = @(
    (Get-Command makensis -ErrorAction SilentlyContinue).Source
    "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
    "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe"
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (-not $makensis) { throw "makensis was not found; install NSIS 3" }

$installer = Join-Path $OutDir "$product-$Version-windows-x64-setup.exe"
$defines = @{
    PRODUCT = $product; APP_ID = $appId; PUBLISHER = $publisher; BINARY = $binary
    VERSION = $Version; VERSION4 = $version4; EXE = $stage; OUTFILE = $installer
    ICON = Join-Path $repo "apps\desktop\src-tauri\icons\icon.ico"
    HOOKS = Join-Path $repo "apps\desktop\src-tauri\windows\hooks.nsh"
}
if ($SignThumbprint) { $defines.SIGNTOOL = $signtool; $defines.SIGN_THUMBPRINT = $SignThumbprint }
if ($TestDeleteData) { $defines.TEST_DELETE_DATA = "1" }
$nsisArgs = @("/V2", "/INPUTCHARSET", "UTF8")
$nsisArgs += $defines.GetEnumerator() | ForEach-Object { "/D$($_.Key)=$($_.Value)" }
$nsisArgs += Join-Path $PSScriptRoot "installer.nsi"
& $makensis @nsisArgs
if ($LASTEXITCODE -ne 0) { throw "makensis failed" }

foreach ($file in $stage, $installer) {
    "{0}  {1:N1} MB" -f $file, ((Get-Item -LiteralPath $file).Length / 1MB)
}
