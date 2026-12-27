# Runs the GPUI selection scenario against gpui-kit's unreleased main branch, at
# the commit the report used. Everything goes under .ref/ (not committed).
# The highlighter stays on fancy-regex there: main does not compile with
# Oniguruma.
#
#   pwsh prototypes/native-eval/gpui-main.ps1
#
param([string]$Commit = '205a0ad')

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$ref = "$here\.ref"
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"

if (-not (Test-Path "$ref\gpui-kit")) {
    git clone https://github.com/longbridge/gpui-kit.git "$ref\gpui-kit"
}
git -C "$ref\gpui-kit" checkout --quiet $Commit

$check = "$ref\gpui-main-check"
New-Item -ItemType Directory -Force "$check\src" | Out-Null
Copy-Item "$here\gpui\src\*" "$check\src" -Force
$manifest = Get-Content "$here\gpui\Cargo.toml" -Raw
$manifest = $manifest.Replace('path = "../common"', 'path = "../../common"')
$manifest = $manifest -replace '(?m)^# The same Oniguruma.*\r?\n# default here.*\r?\nsyntect = .*\r?\n', ''
$manifest += "`n[patch.crates-io]`n"
foreach ($pair in @('gpui-kit kit', 'gpui-component component', 'gpui-base base', 'gpui-kit-assets assets')) {
    $name, $folder = $pair -split ' '
    $manifest += "$name = { path = `"../gpui-kit/crates/$folder`" }`n"
}
Set-Content "$check\Cargo.toml" $manifest -NoNewline

& $cargo build --release --manifest-path "$check\Cargo.toml" --target-dir "$ref\gpui-main-target"
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

$exe = "$ref\gpui-main-target\release\verre-eval-gpui.exe"
foreach ($range in @(@(900, 1150), @(1150, 1390), @(150, 350), @(1151, 1154))) {
    $log = New-TemporaryFile
    $app = Start-Process $exe -ArgumentList "--scenario select --from $($range[0]) --to $($range[1]) --hold 1" `
        -PassThru -RedirectStandardOutput $log
    if (-not $app.WaitForExit(600000)) { Stop-Process $app -Force }
    Get-Content $log -Encoding utf8 | Select-String '^EVENT select'
    Remove-Item $log
}
