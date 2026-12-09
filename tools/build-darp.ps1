# One-command Windows release build + ready-to-run package staging for Darp
# Usage:
#   .\tools\build-darp.ps1                  (builds & stages to ..\Darp-Build)
#   .\tools\build-darp.ps1 -OutDir C:\Darp  (builds & stages to C:\Darp)
#   .\tools\build-darp.ps1 -RunTests        (also runs workspace unit tests first)
param(
    [string]$OutDir = '',
    [switch]$RunTests
)

$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $OutDir) {
    $OutDir = Join-Path (Split-Path $RepoRoot -Parent) 'Darp-Build'
}
$OutDirFull = [System.IO.Path]::GetFullPath($OutDir)

# Guard: never stage runtime output inside the git repository (policy.rs forbids it)
if ($OutDirFull.StartsWith($RepoRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "OutDir ($OutDirFull) must be outside the repository root ($RepoRoot)."
}

# 1. Check Rust / Cargo
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found on PATH. Install Rust (https://rustup.rs) and restart PowerShell."
}

# 2. Locate Visual Studio 2022 C++ Build Tools (vcvars64.bat) via vswhere if link.exe is not on PATH
$vcvars = $null
if (-not (Get-Command link.exe -ErrorAction SilentlyContinue)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path -LiteralPath $vswhere) {
        $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vsPath) {
            $candidate = Join-Path $vsPath 'VC\Auxiliary\Build\vcvars64.bat'
            if (Test-Path -LiteralPath $candidate) {
                $vcvars = $candidate
            }
        }
    }
    if (-not $vcvars) {
        foreach ($fallback in @(
            'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat',
            'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat',
            'C:\Program Files\Microsoft Visual Studio\2022\Professional\VC\Auxiliary\Build\vcvars64.bat',
            'C:\Program Files\Microsoft Visual Studio\2022\Enterprise\VC\Auxiliary\Build\vcvars64.bat'
        )) {
            if (Test-Path -LiteralPath $fallback) { $vcvars = $fallback; break }
        }
    }
    if (-not $vcvars) {
        throw "Visual Studio 2022 C++ Build Tools (vcvars64.bat) not found. Install VS 2022 Build Tools with 'Desktop development with C++' and Windows 10/11 SDK."
    }
    Write-Host "Using MSVC environment: $vcvars"
}

function Invoke-Cargo {
    param([string]$ArgsLine)
    if ($vcvars) {
        cmd /c "`"$vcvars`" >nul && cd /d `"$RepoRoot`" && cargo $ArgsLine"
    } else {
        Push-Location $RepoRoot
        try {
            & cmd /c "cargo $ArgsLine"
        } finally {
            Pop-Location
        }
    }
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $ArgsLine failed with exit code $LASTEXITCODE"
    }
}

if ($RunTests) {
    Write-Host "`n[1/2] Running unit tests (larp-loader, larp-hle, larp-gpu)..."
    Invoke-Cargo "test -p larp-loader -p larp-hle -p larp-gpu"
}

Write-Host "`nBuilding release binaries (larp.exe, Darp.exe, compiled shader-replace)..."
Invoke-Cargo "build --release -p larp -p darp-launcher"

# 3. Stage ready-to-run package outside the repo
$binDir = Join-Path $OutDirFull 'bin'
foreach ($d in @($OutDirFull, $binDir, (Join-Path $binDir 'fsr'), (Join-Path $binDir 'dlss'), (Join-Path $OutDirFull 'cache'), (Join-Path $OutDirFull 'data'), (Join-Path $OutDirFull 'logs'), (Join-Path $OutDirFull 'mods'))) {
    New-Item -ItemType Directory -Force -Path $d | Out-Null
}

Copy-Item -Force (Join-Path $RepoRoot 'target\release\Darp.exe') (Join-Path $OutDirFull 'Darp.exe')
Copy-Item -Force (Join-Path $RepoRoot 'target\release\larp.exe') (Join-Path $binDir 'larp.exe')
$pdbSrc = Join-Path $RepoRoot 'target\release\larp.pdb'
if (Test-Path -LiteralPath $pdbSrc) {
    Copy-Item -Force $pdbSrc (Join-Path $binDir 'larp.pdb')
}

$srSrc = Join-Path $RepoRoot 'target\shader-replace'
if (Test-Path -LiteralPath $srSrc) {
    $srDst = Join-Path $binDir 'shader-replace'
    if (Test-Path -LiteralPath $srDst) { Remove-Item -Recurse -Force $srDst }
    Copy-Item -Recurse -Force $srSrc $srDst
} else {
    Write-Warning "target\shader-replace not found; ensure dxc.exe (Windows SDK) is installed."
}

$toolsDst = Join-Path $OutDirFull 'tools'
New-Item -ItemType Directory -Force -Path $toolsDst | Out-Null

$launchersSrc = Join-Path $RepoRoot 'docs\launchers'
if (Test-Path -LiteralPath $launchersSrc) {
    foreach ($f in @('Darp-Play.bat', 'darp-housekeeping.ps1', '1-Select-Game-Folder.bat')) {
        $p = Join-Path $launchersSrc $f
        if (Test-Path -LiteralPath $p) { Copy-Item -Force $p (Join-Path $OutDirFull $f) }
    }
    foreach ($f in @('2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat', '2b-Optional-Defender-Exclusion-RunAsAdmin.bat')) {
        $p = Join-Path $launchersSrc $f
        if (Test-Path -LiteralPath $p) { Copy-Item -Force $p (Join-Path $toolsDst $f) }
    }
}
@(
    'Drop AMD FidelityFX SDK 2.4.0 DX12 DLLs into this folder to enable FSR 4.0 / 3.1 upscaling + Frame Generation:'
    '  - amd_fidelityfx_loader_dx12.dll'
    '  - amd_fidelityfx_upscaler_dx12.dll'
    '  - amd_fidelityfx_framegeneration_dx12.dll'
    ''
    'Darp''s first-run Auto-Tuner detects these automatically. Press F10 in-game anytime to adjust.'
) | Set-Content -Path (Join-Path $binDir 'fsr\README-FSR.txt') -Encoding ASCII
@(
    'Drop NVIDIA DLSS / DLSS-G DLLs into this folder to enable DLSS upscaling + Frame Generation:'
    '  - nvngx_dlss.dll'
    '  - nvngx_dlssg.dll (optional, for Frame Generation)'
    ''
    'NVIDIA users: run tools\2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat once as Administrator.'
) | Set-Content -Path (Join-Path $binDir 'dlss\README-DLSS.txt') -Encoding ASCII
$benchSrc = Join-Path $RepoRoot 'tools\darp-benchmark.ps1'
if (Test-Path -LiteralPath $benchSrc) {
    Copy-Item -Force $benchSrc $toolsDst
}
$controlsExample = Join-Path $RepoRoot 'docs\controls.example.ini'
if (Test-Path -LiteralPath $controlsExample) {
    Copy-Item -Force $controlsExample (Join-Path $OutDirFull 'controls.example.ini')
}
foreach ($doc in @('README.md', 'LICENSE')) {
    $p = Join-Path $RepoRoot $doc
    if (Test-Path -LiteralPath $p) { Copy-Item -Force $p (Join-Path $OutDirFull $doc) }
}

Write-Host "`nDone! Ready-to-run Darp folder staged at: $OutDirFull"
Write-Host "Next steps:"
Write-Host "  1. (Optional - AMD FSR 4.0 / 3.1) Copy AMD FidelityFX SDK 2.4.0 DLLs into: $binDir\fsr\"
Write-Host "  2. (Optional - NVIDIA DLSS)       Copy nvngx_dlss.dll / nvngx_dlssg.dll into: $binDir\dlss\"
Write-Host "  3. Double-click $OutDirFull\Darp.exe (native GUI launcher: selects game folder, shows GPU/FSR status, auto-backs up saves on clean exit)."
Write-Host "  4. (Optional) Capture a sanitized benchmark scorecard: .\tools\darp-benchmark.ps1 -DarpDir `"$OutDirFull`" -Label my-run"
