param(
    [Parameter(Mandatory)][string]$SdkRoot,
    [Parameter(Mandatory)][string]$CoreDirectory
)
$ErrorActionPreference = 'Stop'

$corePath = (Resolve-Path -LiteralPath $CoreDirectory).ProviderPath
if (-not ((Test-Path -LiteralPath (Join-Path $corePath 'darp-core.exe') -PathType Leaf) -or
          (Test-Path -LiteralPath (Join-Path $corePath 'larp.exe') -PathType Leaf))) {
    throw "No Darp core executable in $corePath"
}

$sdkPath = (Resolve-Path -LiteralPath $SdkRoot).ProviderPath
$dll = Join-Path $sdkPath 'bin\libxess.dll'
$license = Join-Path $sdkPath 'LICENSE.txt'
$notices = Join-Path $sdkPath 'third-party-programs.txt'
$expectedHash = '251659DD84A3E84DE67C886A4186E01F3ECA49B00641906FE38BB6B807E5D5B7'
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $dll).Hash -ne $expectedHash) {
    throw 'Expected the D3D12 Super Resolution DLL from Intel XeSS SDK v3.0.2.'
}
foreach ($terms in @($license, $notices)) {
    if (-not (Test-Path -LiteralPath $terms -PathType Leaf)) {
        throw "Missing SDK notice file $terms"
    }
}

$destination = Join-Path $corePath 'xess'
New-Item -ItemType Directory -Path $destination -Force | Out-Null
Copy-Item -LiteralPath $dll, $license, $notices -Destination $destination
if ((Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $destination 'libxess.dll')).Hash -ne $expectedHash) {
    throw 'The staged XeSS DLL failed its checksum.'
}
Write-Output "Staged XeSS Super Resolution v3.0.2 in $destination"
