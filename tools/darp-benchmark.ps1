# Community Benchmark & Sanitized Scorecard Capture for Darp
# Usage:
#   .\tools\darp-benchmark.ps1 -DarpDir C:\Darp -Label rx9070xt-1440p
#   .\tools\darp-benchmark.ps1 -DarpDir C:\Darp -Label test -PresentMon C:\Tools\PresentMon-2.5.1-x64.exe
#
# Produces a username-sanitized BENCHMARK.md + raw logs in <DarpDir>\benchmarks\<timestamp>-<label>\
param(
    [Parameter(Mandatory = $true)]
    [string]$DarpDir,
    [string]$Label = 'run',
    [string]$Preset = '',
    [string]$PresentMon = ''
)

$ErrorActionPreference = 'Stop'
$DarpRoot = (Resolve-Path -LiteralPath $DarpDir).Path
$LarpExe = Join-Path $DarpRoot 'bin\larp.exe'
$GameDirFile = Join-Path $DarpRoot 'game-dir.txt'

if (-not (Test-Path -LiteralPath $LarpExe)) { throw "larp.exe not found at $LarpExe" }
if (-not (Test-Path -LiteralPath $GameDirFile)) { throw "game-dir.txt not found at $GameDirFile. Run 1-Select-Game-Folder.bat first." }

$GameDir = (Get-Content -LiteralPath $GameDirFile -Raw -Encoding UTF8).Trim().Trim('"').TrimEnd('\')
$GameExe = Join-Path $GameDir 'game_scarlett_master.exe'
if (-not (Test-Path -LiteralPath $GameExe)) { throw "game_scarlett_master.exe not found at $GameExe" }

if (-not $Preset) {
    $hk = Join-Path $DarpRoot 'darp-housekeeping.ps1'
    if (Test-Path -LiteralPath $hk) {
        $Preset = (& powershell -NoProfile -ExecutionPolicy Bypass -File $hk -Action DetectPreset -LarpRoot $DarpRoot).Trim()
    } else {
        $Preset = 'series-s'
    }
}

# Auto-detect PresentMon if not specified
if (-not $PresentMon) {
    $candidates = @(
        (Get-ChildItem -Path (Join-Path $DarpRoot 'tools') -Filter 'PresentMon*.exe' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName),
        (Get-Command 'PresentMon*.exe' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source)
    ) | Where-Object { $_ }
    if ($candidates) { $PresentMon = $candidates[0] }
}

$ts = Get-Date -Format 'yyyyMMdd-HHmmss'
$safeLabel = ($Label -replace '[^a-zA-Z0-9._-]', '-')
$OutDir = Join-Path $DarpRoot "benchmarks\darp-$ts-$safeLabel"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$LarpLog = Join-Path $OutDir 'larp.log'
$MemCsv = Join-Path $OutDir 'memory.csv'
$PmCsv = Join-Path $OutDir 'presentmon.csv'
$ReportMd = Join-Path $OutDir 'BENCHMARK.md'

# Collect anonymized hardware summary
$cpuName = (Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name).Trim()
$gpuName = (Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic Display|Virtual|Remote' } | Select-Object -First 1 -ExpandProperty Name)
$ramGb = [math]::Round(((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB), 0)

# Configure environment
$env:LARP_CACHE_DIR = Join-Path $DarpRoot 'cache'
$env:LARP_DATA_DIR = Join-Path $DarpRoot 'data'
$env:LARP_DLSS_PATH = Join-Path $DarpRoot 'bin\dlss'
$env:LARP_FSR_PATH = Join-Path $DarpRoot 'bin\fsr'
$env:LARP_SHADER_REPLACE = Join-Path $DarpRoot 'bin\shader-replace'
$env:LARP_NO_MODS = '1'
$env:LARP_DISPLAY_MODE = 'borderless'
$env:LARP_PIPELINE_WAIT_MS = '8'
$env:LARP_LOG = 'info'

Write-Host "Darp Benchmark -> $OutDir"
Write-Host "  Hardware: $cpuName | $gpuName | ${ramGb} GB RAM | preset=$Preset"
if ($PresentMon) {
    Write-Host "  PresentMon: $PresentMon"
} else {
    Write-Host "  PresentMon: not found (place PresentMon*.exe in $DarpRoot\tools\ for full display-pacing metrics)"
}

$startTime = Get-Date
$proc = Start-Process -FilePath $LarpExe `
    -ArgumentList @('run', $GameExe, '--execute', '--console', $Preset) `
    -WorkingDirectory $DarpRoot `
    -RedirectStandardOutput $LarpLog `
    -RedirectStandardError (Join-Path $OutDir 'larp.err.log') `
    -PassThru

$pmProc = $null
if ($PresentMon -and (Test-Path -LiteralPath $PresentMon)) {
    try {
        $pmProc = Start-Process -FilePath $PresentMon `
            -ArgumentList @('--process_id', $proc.Id, '--output_file', $PmCsv, '--stop_existing_session', '--no_console_stats') `
            -WindowStyle Hidden -PassThru
    } catch {
        Write-Warning "Could not start PresentMon (may require elevation for ETW): $($_.Exception.Message)"
    }
}

# Sample process RAM every 2 seconds while running
"elapsed_s,working_set_mib,private_mib" | Set-Content -LiteralPath $MemCsv
$peakWs = 0.0
$peakPriv = 0.0
while (-not $proc.HasExited) {
    Start-Sleep -Seconds 2
    try {
        $p = Get-Process -Id $proc.Id -ErrorAction Stop
        $ws = [math]::Round($p.WorkingSet64 / 1MB, 1)
        $priv = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
        if ($ws -gt $peakWs) { $peakWs = $ws }
        if ($priv -gt $peakPriv) { $peakPriv = $priv }
        $el = [math]::Round(((Get-Date) - $startTime).TotalSeconds, 1)
        "$el,$ws,$priv" | Add-Content -LiteralPath $MemCsv
    } catch { break }
}

if ($pmProc -and -not $pmProc.HasExited) {
    Stop-Process -Id $pmProc.Id -Force -ErrorAction SilentlyContinue
}

$durMin = [math]::Round(((Get-Date) - $startTime).TotalMinutes, 2)
$exitCode = $proc.ExitCode

# Parse larp.log telemetry
$logLines = if (Test-Path -LiteralPath $LarpLog) { Get-Content -LiteralPath $LarpLog } else { @() }
$fpsVals = @()
$vramMaxMb = 0
$droppedMax = 0
$errCount = 0
$fsrLine = ''
$fgLine = ''
foreach ($line in $logLines) {
    if ($line -match '(\d+\.\d+) fps, (\d+\.\d+) ms/frame') { $fpsVals += [double]$Matches[1] }
    if ($line -match "card's own in use (\d+) MB") { $v = [int]$Matches[1]; if ($v -gt $vramMaxMb) { $vramMaxMb = $v } }
    if ($line -match 'dropped per frame: (\d+) without a host pipeline') { $d = [int]$Matches[1]; if ($d -gt $droppedMax) { $droppedMax = $d } }
    if ($line -match '\bERROR\b') { $errCount++ }
    if (-not $fsrLine -and $line -match 'FSR: the title''s upscaler context made') { $fsrLine = $line.Trim() }
    if (-not $fgLine -and $line -match 'FSR frame generation: context made') { $fgLine = $line.Trim() }
}

$avgHostFps = if ($fpsVals.Count -gt 0) { [math]::Round(($fpsVals | Measure-Object -Average).Average, 2) } else { 0 }
$peakWsGib = [math]::Round($peakWs / 1024.0, 2)
$peakPrivGib = [math]::Round($peakPriv / 1024.0, 2)
$peakVramGib = [math]::Round($vramMaxMb / 1024.0, 2)

# Parse PresentMon CSV if captured
$pmSection = "- PresentMon not captured (place ``PresentMon*.exe`` in ``$DarpRoot\tools\`` for display-pacing stats)."
if (Test-Path -LiteralPath $PmCsv) {
    $rows = Import-Csv -LiteralPath $PmCsv
    if ($rows.Count -gt 100) {
        $skip = [math]::Min(3000, [int]($rows.Count * 0.15))
        $steady = $rows | Select-Object -Skip $skip
        $mbp = @($steady | ForEach-Object { if ($_.MsBetweenPresents -ne 'NA' -and $_.MsBetweenPresents) { [double]$_.MsBetweenPresents } })
        $mbdc = @($steady | ForEach-Object { if ($_.MsBetweenDisplayChange -ne 'NA' -and $_.MsBetweenDisplayChange) { [double]$_.MsBetweenDisplayChange } })
        if ($mbp.Count -gt 10) {
            $mbpSorted = $mbp | Sort-Object
            $pmFps = [math]::Round(1000.0 / (($mbp | Measure-Object -Average).Average), 2)
            $p50 = [math]::Round($mbpSorted[[int]($mbpSorted.Count * 0.5)], 2)
            $p99 = [math]::Round($mbpSorted[[int]($mbpSorted.Count * 0.99)], 2)
            $over50 = [math]::Round((($mbp | Where-Object { $_ -gt 50.0 }).Count * 100.0 / $mbp.Count), 3)
            $swingMbdc = 0.0
            if ($mbdc.Count -gt 2) {
                $sw = 0
                for ($i = 1; $i -lt $mbdc.Count; $i++) {
                    if ([math]::Abs($mbdc[$i] - $mbdc[$i - 1]) -gt 10.0) { $sw++ }
                }
                $swingMbdc = [math]::Round($sw * 100.0 / ($mbdc.Count - 1), 1)
            }
            $pmSection = "- **Steady-State ($($mbp.Count) frames):** **$pmFps FPS** | p50 $p50 ms | p99 $p99 ms | **>50 ms: $over50%** | **On-screen `MBDC_swing10`: $swingMbdc%**"
        }
    }
}

# Sanitize any username from optional log excerpts
$user = [regex]::Escape($env:USERNAME)
$fsrClean = if ($fsrLine) { $fsrLine -replace $user, '<user>' } else { 'none' }
$fgClean = if ($fgLine) { $fgLine -replace $user, '<user>' } else { 'off' }

@"
# Darp Benchmark Scorecard — $safeLabel

- **System:** $cpuName | $gpuName | ${ramGb} GB RAM
- **Preset / Duration / Exit:** ``$Preset`` | $durMin min | exit ``$exitCode``
- **Upscaler:** ``$fsrClean``
- **Frame Gen:** ``$fgClean``

## Frame Pacing
$pmSection
- **Title Base FPS (larp.log avg):** $avgHostFps FPS | **Max Dropped Pipelines/f:** $droppedMax | **ERROR lines:** $errCount

## Memory & VRAM
- **Peak Working Set:** $peakWsGib GiB | **Peak Private Commit:** $peakPrivGib GiB | **Peak Dedicated VRAM:** $peakVramGib GiB
"@ | Set-Content -LiteralPath $ReportMd -Encoding UTF8

Write-Host "`nScorecard written to: $ReportMd"
Get-Content -LiteralPath $ReportMd
