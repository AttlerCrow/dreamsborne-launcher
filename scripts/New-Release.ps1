[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateSet('PublicKey', 'Launcher')] [string] $Mode,
    [Parameter(Mandatory)] [string] $Key,
    [string] $Repo = $env:DREAMSBORNE_RELEASE_REPO,
    [string] $Version,
    [string] $ArtifactsDir
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$opensslCommand = Get-Command openssl.exe -ErrorAction SilentlyContinue
$openssl = if ($opensslCommand) { $opensslCommand.Source } else {
    Join-Path $env:ProgramFiles 'Git/usr/bin/openssl.exe'
}
if (-not (Test-Path -LiteralPath $openssl -PathType Leaf)) {
    throw 'OpenSSL not found. Install OpenSSL or Git for Windows.'
}

$keyPath = (Resolve-Path -LiteralPath $Key).Path
$project = Split-Path -Parent $PSScriptRoot
$temp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ('dreamsborne-release-' + [Guid]::NewGuid()))
$payloadPath = Join-Path $temp.FullName 'payload.json'
$signaturePath = Join-Path $temp.FullName 'signature.bin'
$publicPath = Join-Path $temp.FullName 'public.der'

function Invoke-OpenSsl {
    & $openssl @args
    if ($LASTEXITCODE -ne 0) { throw "OpenSSL exited with code $LASTEXITCODE." }
}

function Write-SignedManifest($Content, [string] $Path) {
    $json = $Content | ConvertTo-Json -Depth 10 -Compress
    [IO.File]::WriteAllText($payloadPath, $json, [Text.UTF8Encoding]::new($false))
    Invoke-OpenSsl pkeyutl -sign -inkey $keyPath -rawin -in $payloadPath -out $signaturePath
    Invoke-OpenSsl pkeyutl -verify -pubin -keyform DER -inkey $publicPath -rawin -in $payloadPath -sigfile $signaturePath | Out-Null
    [IO.File]::WriteAllText($Path, ([ordered]@{
        payload = [Convert]::ToBase64String([IO.File]::ReadAllBytes($payloadPath))
        signature = [Convert]::ToBase64String([IO.File]::ReadAllBytes($signaturePath))
    } | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
}

try {
    Invoke-OpenSsl pkey -in $keyPath -pubout -outform DER -out $publicPath
    $der = [IO.File]::ReadAllBytes($publicPath)
    if ($der.Length -ne 44 -or ([BitConverter]::ToString($der[0..11]).Replace('-', '')) -ne '302A300506032B6570032100') {
        throw 'Key must be an Ed25519 private key.'
    }
    if ($Mode -eq 'PublicKey') {
        [Convert]::ToBase64String($der[12..43])
        return
    }

    if ($Repo -notmatch '^[a-zA-Z0-9_-]+/[a-zA-Z0-9_.-]+$') {
        throw 'Specify GitHub repo as owner/repository.'
    }
    if (-not $Version) {
        $metadata = cargo metadata --manifest-path (Join-Path $project 'Cargo.toml') --offline --no-deps --format-version 1 | ConvertFrom-Json
        $Version = ($metadata.packages | Where-Object name -eq 'dreamsborne-launcher').version
    }
    if ($Version -notmatch '^\d+\.\d+\.\d+$') {
        throw "Version must be X.Y.Z, got '$Version'."
    }
    if (-not $ArtifactsDir) {
        $ArtifactsDir = Join-Path $project "dist/releases/launcher-$Version"
        New-Item -ItemType Directory -Force -Path $ArtifactsDir | Out-Null
        $defaultExe = Join-Path $project 'target/release/dreamsborne-launcher.exe'
        if (Test-Path -LiteralPath $defaultExe) {
            Copy-Item -LiteralPath $defaultExe -Destination (Join-Path $ArtifactsDir 'Dreamsborne-Launcher-windows-x86_64.exe') -Force
        }
    }

    $known = @(
        @{ File = 'Dreamsborne-Launcher-windows-x86_64.exe'; Platform = 'windows'; Arch = 'x86_64' }
        @{ File = 'Dreamsborne-Launcher-macos-aarch64';      Platform = 'macos';   Arch = 'aarch64' }
        @{ File = 'Dreamsborne-Launcher-macos-x86_64';       Platform = 'macos';   Arch = 'x86_64' }
        @{ File = 'Dreamsborne-Launcher-linux-x86_64';       Platform = 'linux';   Arch = 'x86_64' }
    )
    $releases = "https://github.com/$Repo/releases/download/v$Version"
    $artifacts = @()
    foreach ($spec in $known) {
        $full = Join-Path $ArtifactsDir $spec.File
        if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { continue }
        $item = Get-Item -LiteralPath $full
        $artifacts += [ordered]@{
            platform = $spec.Platform
            arch = $spec.Arch
            url = "$releases/$($spec.File)"
            size = $item.Length
            sha256 = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    }
    if ($artifacts.Count -eq 0) {
        throw "No launcher binaries found in $ArtifactsDir."
    }

    $manifestOut = Join-Path $ArtifactsDir 'launcher.json'
    Write-SignedManifest ([ordered]@{
        kind = 'dreamsborne-launcher'
        version = $Version
        artifacts = $artifacts
    }) $manifestOut
    $manifestOut
} finally {
    foreach ($file in @($payloadPath, $signaturePath, $publicPath)) {
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
    }
    Remove-Item -LiteralPath $temp.FullName -ErrorAction SilentlyContinue
}
