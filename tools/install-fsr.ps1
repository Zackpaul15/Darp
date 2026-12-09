<#
.SYNOPSIS
    1-click installer for official AMD FidelityFX SDK v2.4.0 signed DX12 DLLs
    (FSR 4.1.2 ML Upscaling + FSR 4.0.2 Frame Generation + FSR 3.1.6 fallback).
    Downloads directly from AMD GPUOpen's official GitHub tag v2.4.0 and verifies
    every file's SHA-256 hash before moving it into bin\fsr\.
#>
[CmdletBinding()]
param(
    [string]$FsrDir = ''
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

if (-not $FsrDir) {
    $darpRoot = Split-Path -Parent $PSScriptRoot
    $FsrDir = Join-Path $darpRoot 'bin\fsr'
}

New-Item -ItemType Directory -Force -Path $FsrDir | Out-Null

$baseUrl = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin'
$files = @(
    @{
        Name   = 'amd_fidelityfx_loader_dx12.dll'
        Sha256 = 'E2191D3C0828BE45EB8AFFD4E3EC0378F2293ADC345B772A7170EDCF3B021ECB'
    },
    @{
        Name   = 'amd_fidelityfx_upscaler_dx12.dll'
        Sha256 = 'AAD4FCCCCB29084A655F9A4F9F613BD22C8C03FB4A0F8840148CC6543B4CCACE'
    },
    @{
        Name   = 'amd_fidelityfx_framegeneration_dx12.dll'
        Sha256 = 'E6843252F58B0341A0D80F6A20BC0D840643EE95BC48C22CAC08745344577BB6'
    }
)

$ProgressPreference = 'SilentlyContinue'
$installed = 0

foreach ($f in $files) {
    $dst = Join-Path $FsrDir $f.Name
    if (Test-Path -LiteralPath $dst) {
        $existingHash = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash.ToUpperInvariant()
        if ($existingHash -eq $f.Sha256) {
            Write-Host "OK (already verified): $($f.Name)"
            continue
        }
    }

    $url = "$baseUrl/$($f.Name)"
    $tmp = "$dst.part"
    Write-Host "Downloading $($f.Name) from AMD GPUOpen (FidelityFX SDK v2.4.0)..."
    try {
        Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing
        $gotHash = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToUpperInvariant()
        if ($gotHash -ne $f.Sha256) {
            Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
            throw "SHA-256 mismatch for $($f.Name): expected $($f.Sha256), got $gotHash"
        }
        Move-Item -LiteralPath $tmp -Destination $dst -Force
        $installed++
        Write-Host "Verified & installed: $($f.Name)"
    } catch {
        Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
        throw
    }
}

Write-Host "AMD FSR 4.0 / 3.1 ready in $FsrDir ($installed downloaded)."
exit 0
