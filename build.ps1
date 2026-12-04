[CmdletBinding()]
param(
    [ValidateSet('Dev', 'Release')]
    [string]$Configuration = 'Release'
)

$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$targetDir = Join-Path $PSScriptRoot 'target'
$distDir = Join-Path $PSScriptRoot 'dist'
$profile = 'release'
$profileArgs = @('--release')
if ($Configuration -eq 'Dev') {
    $distDir = Join-Path $distDir 'dev'
    $profile = 'debug'
    $profileArgs = @('--features', 'diagnostics')
}
$binary = Join-Path $distDir 'tsoe.exe'

Push-Location -LiteralPath $PSScriptRoot
try {
    cargo +stable-x86_64-pc-windows-msvc build --locked --bin tsoe --target $target --target-dir $targetDir @profileArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo build failed with exit code $LASTEXITCODE."
    }

    New-Item -ItemType Directory -Path $distDir -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $targetDir "$target/$profile/tsoe.exe") -Destination $binary -Force
    Write-Output $binary
} finally {
    Pop-Location
}
