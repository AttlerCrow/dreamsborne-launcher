<#
.SYNOPSIS
Builds the isolated development launcher executable (Dreamsborne-Launcher-Dev.exe) using
Cargo feature `dev`. Keeps its own data folder, lock file, Prism/Official instance
(`Dreamsborne-Dev`), `pack-dev.json` channel, visible DEV badge, and disables release self-updates
by default so public releases never overwrite the developer binary.

Compatible with both Windows PowerShell 5.1 and PowerShell 7+.
#>
[CmdletBinding()]
param(
    [string] $PackUrl = $env:DREAMSBORNE_DEV_PACK_MANIFEST_URL,
    [string] $UpdateKey = $env:DREAMSBORNE_UPDATE_KEY,
    [string] $PackToken = $env:DREAMSBORNE_DEV_PACK_TOKEN,
    [string] $Server = $env:DREAMSBORNE_DEV_SERVER,
    [string] $DevUpdateUrl = $env:DREAMSBORNE_DEV_UPDATE_URL,
    [string] $OutPath
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$project = Split-Path -Parent $PSScriptRoot
if (-not $OutPath) {
    $OutPath = Join-Path $project 'dist/Dreamsborne-Launcher-Dev.exe'
}

if ($PackUrl -and $PackUrl -notmatch '^https://[^\s]+$') {
    throw "PackUrl must be an HTTPS URL, got '$PackUrl'."
}
if ($DevUpdateUrl -and $DevUpdateUrl -notmatch '^https://[^\s]+$') {
    throw "DevUpdateUrl must be an HTTPS URL, got '$DevUpdateUrl'."
}

$savedEnv = @{}
$keys = @(
    'DREAMSBORNE_PACK_MANIFEST_URL',
    'DREAMSBORNE_UPDATE_KEY',
    'DREAMSBORNE_PACK_TOKEN',
    'DREAMSBORNE_SERVER',
    'DREAMSBORNE_DEV_UPDATE_URL',
    'DREAMSBORNE_UPDATE_URL'
)
foreach ($k in $keys) {
    $savedEnv[$k] = [Environment]::GetEnvironmentVariable($k, 'Process')
}

try {
    if ($PackUrl) { $env:DREAMSBORNE_PACK_MANIFEST_URL = $PackUrl }
    if ($UpdateKey) { $env:DREAMSBORNE_UPDATE_KEY = $UpdateKey }
    if ($PackToken) { $env:DREAMSBORNE_PACK_TOKEN = $PackToken }
    if ($Server) { $env:DREAMSBORNE_SERVER = $Server }
    if ($DevUpdateUrl) { $env:DREAMSBORNE_DEV_UPDATE_URL = $DevUpdateUrl }
    # Never inherit a public release self-update URL into the dev build.
    Remove-Item Env:DREAMSBORNE_UPDATE_URL -ErrorAction SilentlyContinue

    Push-Location $project
    try {
        cargo build --release --locked --features dev
        if ($LASTEXITCODE -ne 0) {
            throw 'cargo build --release --locked --features dev failed.'
        }
    } finally {
        Pop-Location
    }

    $builtExe = Join-Path $project 'target/release/dreamsborne-launcher.exe'
    if (-not (Test-Path -LiteralPath $builtExe -PathType Leaf)) {
        throw "Built binary not found at $builtExe."
    }
    $outDir = Split-Path -Parent $OutPath
    if ($outDir) {
        New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    }
    Copy-Item -LiteralPath $builtExe -Destination $OutPath -Force
    Write-Host "Dev launcher ready: $OutPath"
    Write-Host "  Data dir : %LOCALAPPDATA%\Dreamsborne SMP Launcher Dev"
    Write-Host "  Instance : Dreamsborne-Dev"
    if ($PackUrl) {
        Write-Host "  Pack URL : $PackUrl"
    } else {
        Write-Host "  Pack URL : override at runtime via DREAMSBORNE_PACK_MANIFEST_URL or dev-pack.json"
    }
} finally {
    foreach ($k in $keys) {
        [Environment]::SetEnvironmentVariable($k, $savedEnv[$k], 'Process')
    }
}
