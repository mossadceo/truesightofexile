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

function Test-TsoeDefaultConfig {
    param([string]$Path, [switch]$Dev)
    # Keep the check isolated even if a future build stops recognizing the flag.
    $profilePath = "target/diagnostics/verify-$([guid]::NewGuid()).json"
    Set-Content -LiteralPath $profilePath -Value '{"auto_connect":false}' -Encoding Ascii
    $info = [System.Diagnostics.ProcessStartInfo]::new((Resolve-Path -LiteralPath $Path).Path)
    $info.Arguments = "--default-config --config $profilePath"
    $info.WorkingDirectory = $root
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        [void]$process.Start()
        $output = $process.StandardOutput.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill()
            throw "$Path did not exit after --default-config."
        }
        $json = $output.GetAwaiter().GetResult()
        if ($Dev) {
            if ($process.ExitCode -ne 0 -or -not ($json | ConvertFrom-Json).styles.waypoint) {
                throw 'DEV did not return a valid default profile.'
            }
        } elseif ($process.ExitCode -ne 2 -or $json) {
            throw 'Release must reject DEV commands without printing a profile.'
        }
    } finally {
        $process.Dispose()
        Remove-Item -LiteralPath $profilePath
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
            $result = @(Invoke-TsoeCargo (@('test') + $common + @('--release', '--', '--ignored', '--exact', $test, '--nocapture', '--test-threads=1')))
            Write-Output $result
            if (-not ($result -match '^test result: ok\. 1 passed;')) {
                throw "Expected one passing desktop test for $test."
            }
        }
    }

    & .\build.ps1 -Configuration Dev
    & .\build.ps1

    $manifest = Invoke-TsoeCargo @('metadata', '--locked', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    $version = $manifest.packages[0].version
    $dev = '.\dist\dev\tsoe.exe'
    foreach ($path in $dev, '.\dist\tsoe.exe') {
        $file = Get-Item -LiteralPath $path
        if ($file.VersionInfo.ProductVersion -ne $version -or $file.VersionInfo.FileVersion -ne $version) {
            throw "$path is missing Windows version $version."
        }
        Test-TsoeDefaultConfig -Path $path -Dev:($path -eq $dev)
        Write-Host "Verified $path $version ($($file.Length) bytes)"
    }
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    Pop-Location
}
