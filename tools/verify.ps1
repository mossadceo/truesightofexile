[CmdletBinding()]
param(
    [switch]$Desktop
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$common = @('--locked', '--target', $target, '--target-dir', 'target')
$oldTemp = $env:TEMP
$oldTmp = $env:TMP

function Invoke-TsoeCargo {
    param([string[]]$Arguments)
    Write-Host "cargo +stable-$target $Arguments"
    cargo "+stable-$target" @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo $($Arguments[0]) failed with exit code $LASTEXITCODE."
    }
}

Push-Location -LiteralPath $root
try {
    $qa = Join-Path $root 'target/diagnostics'
    New-Item -ItemType Directory -Force -Path $qa | Out-Null
    $env:TEMP = $qa
    $env:TMP = $qa
    Invoke-TsoeCargo @('fmt', '--check')
    foreach ($variant in 'default', 'diagnostics') {
        $features = @()
        if ($variant -eq 'diagnostics') {
            $features = @('--features', 'diagnostics')
        }
        Invoke-TsoeCargo (@('clippy') + $common + $features + @('--all-targets', '--', '-D', 'warnings'))
        Invoke-TsoeCargo (@('test') + $common + $features)
    }
    Invoke-TsoeCargo (@('test') + $common + @('--release'))

    if ($Desktop) {
        # GPUI and Windows OCR need separate native test processes.
        foreach ($test in 'settings_window::view::smoke::desktop_and_overlay_pages', 'expedition::native_reward_rows') {
            Invoke-TsoeCargo (@('test') + $common + @('--release', '--', '--ignored', '--exact', $test, '--nocapture', '--test-threads=1'))
        }
    }

    & .\build.ps1 -Configuration Dev
    & .\build.ps1

    $manifest = Invoke-TsoeCargo @('metadata', '--locked', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    $version = $manifest.packages[0].version
    foreach ($path in '.\dist\dev\tsoe.exe', '.\dist\tsoe.exe') {
        $file = Get-Item -LiteralPath $path
        if ($file.VersionInfo.ProductVersion -ne $version -or $file.VersionInfo.FileVersion -ne $version) {
            throw "$path is missing Windows version $version."
        }
        Write-Host "Verified $path $version ($($file.Length) bytes)"
    }
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    Pop-Location
}
