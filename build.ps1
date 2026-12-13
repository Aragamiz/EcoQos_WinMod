[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$Run,
    [switch]$Check,
    [switch]$KeepRunning
)

$ErrorActionPreference = 'Stop'

$toolchain = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-gnu'
$rustlibBin = Join-Path $toolchain 'lib\rustlib\x86_64-pc-windows-gnu\bin'

$pathParts = @()
$toolPair = Join-Path $PSScriptRoot 'build\toolchain\assembler'
if (Test-Path (Join-Path $toolPair 'dlltool.exe')) {
    $pathParts += $toolPair
}

$pathParts += @(
    (Join-Path $env:USERPROFILE '.cargo\bin'),
    (Join-Path $rustlibBin 'self-contained'),
    $rustlibBin
)
$env:Path = ($pathParts + $env:Path) -join ';'

$configuration = if ($Release) { 'release' } else { 'debug' }
$outputExe = Join-Path $PSScriptRoot "build\obj\$configuration\ecoqos_winmod.exe"

function Stop-StaleInstance {
    param([Parameter(Mandatory)][string]$Exe)
    if (-not (Test-Path -LiteralPath $Exe)) { return }
    $stale = @(
        Get-Process -Name 'ecoqos_winmod' -ErrorAction SilentlyContinue |
            Where-Object { try { $_.Path -eq $Exe } catch { $false } }
    )
    if ($stale.Count -eq 0) { return }
    Write-Host "Stopping $($stale.Count) running ecoqos_winmod instance(s)..."
    $stale | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
}

if (-not $Check -and -not $KeepRunning) {
    Stop-StaleInstance -Exe $outputExe
}

Push-Location $PSScriptRoot
try {
    $cargoArgs = @()
    if ($Release) { $cargoArgs += '--release' }

    if ($Check) {
        & cargo check @cargoArgs
    } elseif ($Run) {
        & cargo run @cargoArgs
    } else {
        & cargo build @cargoArgs
    }

    $code = $LASTEXITCODE
    if ($code -eq 0 -and -not $Check) {
        Write-Host "Output: $outputExe"
    }
    exit $code
} finally {
    Pop-Location
}
