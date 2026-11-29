[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$targetDir = Join-Path $PSScriptRoot 'target'
$distDir = Join-Path $PSScriptRoot 'dist'
$binary = Join-Path $distDir 'truesightofexile.exe'

Push-Location -LiteralPath $PSScriptRoot
try {
    cargo +stable-x86_64-pc-windows-msvc build --locked --release --bin truesightofexile --target $target --target-dir $targetDir
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo build failed with exit code $LASTEXITCODE."
    }

    New-Item -ItemType Directory -Path $distDir -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $targetDir "$target/release/truesightofexile.exe") -Destination $binary -Force
    Write-Output $binary
} finally {
    Pop-Location
}
