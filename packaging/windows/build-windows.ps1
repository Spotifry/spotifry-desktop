# Usage: build-windows.ps1 -Version 1.2.3 -Exe path\to\spotifry.exe -Out dist
# Makes Spotifry-<v>-windows-x64.msi and Spotifry-<v>-windows-x64-portable.zip.
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$root = (Resolve-Path (Join-Path $here '..\..')).Path

# MSI versions are numbers only: major and minor up to 255, build up to 65535.
$m = [regex]::Match($Version, '^(\d+)\.(\d+)\.(\d+)$')
if (-not $m.Success -or [int]$m.Groups[1].Value -gt 255 -or [int]$m.Groups[2].Value -gt 255 -or [int]$m.Groups[3].Value -gt 65535) {
    throw "Version '$Version' cannot be used for an MSI: it must be major.minor.patch with numbers only, major and minor at most 255, patch at most 65535."
}

$Exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$msi = Join-Path $Out "Spotifry-$Version-windows-x64.msi"
$zip = Join-Path $Out "Spotifry-$Version-windows-x64-portable.zip"

$sign = $env:WINDOWS_CERTIFICATE_PFX_BASE64 -and $env:WINDOWS_CERTIFICATE_PASSWORD
$pfx = Join-Path ([IO.Path]::GetTempPath()) 'spotifry-sign.pfx'
function Sign($file) {
    signtool sign /f $pfx /p $env:WINDOWS_CERTIFICATE_PASSWORD /fd sha256 /tr http://timestamp.digicert.com /td sha256 $file
    if ($LASTEXITCODE -ne 0) { throw "signtool failed on $file" }
}

try {
    if ($sign) {
        [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE_PFX_BASE64))
        Sign $Exe
    }

    dotnet tool install --global wix --version 5.0.2
    wix extension add -g WixToolset.UI.wixext/5.0.2
    wix build (Join-Path $here 'spotifry.wxs') -ext WixToolset.UI.wixext `
        -d "Version=$Version" -d "Exe=$Exe" -d "Root=$root" -o $msi
    if ($LASTEXITCODE -ne 0) { throw 'wix build failed' }
    if ($sign) { Sign $msi }

    # The empty "portable" file tells the updater to open the release page instead of running an installer.
    $stage = Join-Path ([IO.Path]::GetTempPath()) "spotifry-portable-$Version"
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $stage | Out-Null
    Copy-Item $Exe (Join-Path $stage 'spotifry.exe')
    New-Item -ItemType File (Join-Path $stage 'portable') | Out-Null
    Copy-Item (Join-Path $root 'LICENSE') $stage
    Copy-Item (Join-Path $root 'licenses') (Join-Path $stage 'licenses') -Recurse
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
    Remove-Item -Recurse -Force $stage
    Write-Host "Built $msi and $zip"
} finally {
    Remove-Item $pfx -ErrorAction SilentlyContinue
}
