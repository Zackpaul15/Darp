# Darp launcher housekeeping: GPU VRAM preset detection, log/dump retention,
# and automatic rotating save backups on clean exit.
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('DetectPreset', 'PruneLogs', 'BackupSave')]
    [string]$Action,
    [string]$LarpRoot = $PSScriptRoot,
    [int]$KeepLogs = 20,
    [int]$KeepDumps = 5,
    [int]$KeepSnapshots = 10
)

$ErrorActionPreference = 'Stop'

function Remove-OldItems {
    param([string]$Dir, [string]$Filter, [int]$Keep, [switch]$Directories)
    if (-not (Test-Path -LiteralPath $Dir)) { return }
    $items = if ($Directories) {
        Get-ChildItem -LiteralPath $Dir -Directory -Filter $Filter | Sort-Object LastWriteTime -Descending
    } else {
        Get-ChildItem -LiteralPath $Dir -File -Filter $Filter | Sort-Object LastWriteTime -Descending
    }
    if ($items.Count -gt $Keep) {
        $items | Select-Object -Skip $Keep | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if ($Action -eq 'DetectPreset') {
    # Pick series-x for >= 14 GiB dedicated VRAM (16 GB+ cards), else series-s.
    [uint64]$vramBytes = 0
    foreach ($regPath in @(
        'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*',
        'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*'
    )) {
        try {
            Get-ItemProperty $regPath -ErrorAction SilentlyContinue | ForEach-Object {
                $q = $_.'HardwareInformation.qwMemorySize'
                [uint64]$val = 0
                if ($q -is [uint64] -or $q -is [int64]) {
                    $val = [uint64]$q
                } elseif ($q -is [byte[]] -and $q.Length -ge 8) {
                    $val = [System.BitConverter]::ToUInt64($q, 0)
                }
                if ($val -gt $vramBytes) { $vramBytes = $val }
            }
        } catch {}
        if ($vramBytes -gt 0) { break }
    }
    if ($vramBytes -eq 0) {
        try {
            $m = (Get-CimInstance Win32_VideoController -ErrorAction Stop | Measure-Object -Property AdapterRAM -Maximum).Maximum
            if ($m) { $vramBytes = [uint64]$m }
        } catch {}
    }
    if ($vramBytes -ge [uint64](14GB)) {
        Write-Output 'series-x'
    } else {
        Write-Output 'series-s'
    }
    exit 0
}

if ($Action -eq 'PruneLogs') {
    $logsDir = Join-Path $LarpRoot 'logs'
    Remove-OldItems -Dir $logsDir -Filter 'play-*.log' -Keep $KeepLogs
    Remove-OldItems -Dir $logsDir -Filter '*.dmp' -Keep $KeepDumps
    exit 0
}

if ($Action -eq 'BackupSave') {
    $src = Join-Path $LarpRoot 'data\7952987A'
    if (-not (Test-Path -LiteralPath (Join-Path $src 'saves'))) {
        exit 0
    }
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $snapName = "play-$stamp"
    $backupRoot = Join-Path $LarpRoot 'backups\saves'
    try {
        New-Item -ItemType Directory -Force -Path $backupRoot | Out-Null
        $dest = Join-Path $backupRoot "$snapName\7952987A"
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item -Recurse -Force (Join-Path $src '*') $dest
        Remove-OldItems -Dir $backupRoot -Filter 'play-*' -Keep $KeepSnapshots -Directories
        Write-Host "  Darp Backup: saved $snapName -> $backupRoot"
    } catch {
        Write-Warning "Darp Backup failed: $($_.Exception.Message)"
    }
    exit 0
}
