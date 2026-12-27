<#
.SYNOPSIS
Builds a signed Ed25519 Dreamsborne Pack Manifest v2 (pack.json) and content-addressed
blobs folder for hosting on your private HTTPS server (never published to GitHub).
Optionally generates a manual ZIP bundle for external players.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Spec,
    [Parameter(Mandatory)] [string] $Key,
    [Parameter(Mandatory)] [long] $Revision,
    [Parameter(Mandatory)] [string] $BaseUrl,
    [ValidateSet('release', 'dev')] [string] $Channel = 'release',
    [string] $OutDir,
    [string] $Changelog = '',
    [switch] $BuildManualZip,
    [switch] $SkipManualZipHook
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($Revision -lt 1) { throw 'Revision must be >= 1.' }
$BaseUrl = $BaseUrl.TrimEnd('/')
if ($BaseUrl -notmatch '^https://[^\s]+$') { throw 'BaseUrl must be an HTTPS URL.' }

$opensslCommand = Get-Command openssl.exe -ErrorAction SilentlyContinue
$openssl = if ($opensslCommand) { $opensslCommand.Source } else {
    Join-Path $env:ProgramFiles 'Git/usr/bin/openssl.exe'
}
if (-not (Test-Path -LiteralPath $openssl -PathType Leaf)) {
    throw 'OpenSSL not found. Install OpenSSL or Git for Windows.'
}

$specPath = (Resolve-Path -LiteralPath $Spec).Path
$specDir = Split-Path -Parent $specPath
$specObj = Get-Content -LiteralPath $specPath -Raw | ConvertFrom-Json
$keyPath = (Resolve-Path -LiteralPath $Key).Path

$manifestFileName = if ($Channel -eq 'dev') { 'pack-dev.json' } else { 'pack.json' }
if (-not $OutDir) {
    $folderName = if ($Channel -eq 'dev') { "dist/pack-dev-r$Revision" } else { "dist/pack-r$Revision" }
    $OutDir = Join-Path (Split-Path -Parent $PSScriptRoot) $folderName
}
$blobsDir = Join-Path $OutDir 'blobs'
New-Item -ItemType Directory -Force -Path $blobsDir | Out-Null

$temp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ('dreamsborne-pack-' + [Guid]::NewGuid()))
$payloadPath = Join-Path $temp.FullName 'payload.json'
$signaturePath = Join-Path $temp.FullName 'signature.bin'
$publicPath = Join-Path $temp.FullName 'public.der'

function Resolve-SourcePath([string] $Raw) {
    if ([IO.Path]::IsPathRooted($Raw)) { return (Resolve-Path -LiteralPath $Raw).Path }
    return (Resolve-Path -LiteralPath (Join-Path $specDir $Raw)).Path
}

function Stage-Blob([string] $SourceFile, [string] $ExternalUrl) {
    $item = Get-Item -LiteralPath $SourceFile
    $sha256 = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $url = if ($ExternalUrl) {
        if ($ExternalUrl -notmatch '^https://[^\s]+$') { throw "External URL must be HTTPS: $ExternalUrl" }
        $ExternalUrl
    } else {
        $dest = Join-Path $blobsDir $sha256
        if (-not (Test-Path -LiteralPath $dest)) {
            Copy-Item -LiteralPath $item.FullName -Destination $dest
        }
        "$BaseUrl/$sha256"
    }
    return [ordered]@{ size = $item.Length; sha256 = $sha256; url = $url; file = $item.FullName }
}

try {
    & $openssl pkey -in $keyPath -pubout -outform DER -out $publicPath
    if ($LASTEXITCODE -ne 0) { throw 'Failed to derive Ed25519 public key.' }

    $mods = @()
    foreach ($m in $specObj.mods) {
        $src = Resolve-SourcePath $m.source
        $extUrl = if ($m.PSObject.Properties['url']) { [string]$m.url } else { '' }
        $staged = Stage-Blob $src $extUrl
        $entry = [ordered]@{
            name = [IO.Path]::GetFileName($src)
            size = $staged.size
            sha256 = $staged.sha256
            url = $staged.url
        }
        if ($m.PSObject.Properties['optional'] -and $m.optional) {
            $entry['optional'] = [ordered]@{
                id = [string]$m.optional.id
                label = [string]$m.optional.label
                default = [bool]$m.optional.default
            }
        }
        $mods += $entry
    }

    $rpEntry = $null
    $rpSourceFile = $null
    if ($specObj.PSObject.Properties['resource_pack'] -and $specObj.resource_pack) {
        $rp = $specObj.resource_pack
        $rpSourceFile = Resolve-SourcePath $rp.source
        $extUrl = if ($rp.PSObject.Properties['url']) { [string]$rp.url } else { '' }
        $staged = Stage-Blob $rpSourceFile $extUrl
        $sha1 = (Get-FileHash -LiteralPath $rpSourceFile -Algorithm SHA1).Hash.ToLowerInvariant()
        $target = if ($rp.PSObject.Properties['target'] -and $rp.target) { [string]$rp.target } else { 'dreamsborne-pack/server-pack.zip' }
        $rpEntry = [ordered]@{
            target = $target
            size = $staged.size
            sha256 = $staged.sha256
            sha1 = $sha1
            url = $staged.url
        }
    }

    $backgroundEntry = $null
    if ($specObj.PSObject.Properties['background'] -and $specObj.background) {
        $bg = $specObj.background
        $extUrl = if ($bg.PSObject.Properties['url']) { [string]$bg.url } else { '' }
        $staged = Stage-Blob (Resolve-SourcePath $bg.source) $extUrl
        $backgroundEntry = [ordered]@{ size = $staged.size; sha256 = $staged.sha256; url = $staged.url }
    }

    $files = @()
    if ($specObj.PSObject.Properties['files'] -and $specObj.files) {
        foreach ($f in $specObj.files) {
            $src = Resolve-SourcePath $f.source
            $extUrl = if ($f.PSObject.Properties['url']) { [string]$f.url } else { '' }
            $staged = Stage-Blob $src $extUrl
            $policy = if ($f.PSObject.Properties['policy'] -and $f.policy) { [string]$f.policy } else { 'managed' }
            $files += [ordered]@{
                path = ([string]$f.path).Replace('\', '/')
                policy = $policy
                size = $staged.size
                sha256 = $staged.sha256
                url = $staged.url
            }
        }
    }

    $manifest = [ordered]@{
        kind = 'dreamsborne-pack'
        schema = 2
        revision = $Revision
        minecraft = [string]$specObj.minecraft
        fabric = [string]$specObj.fabric
        mods = $mods
        files = $files
    }
    if ($Changelog) { $manifest['changelog'] = $Changelog }
    elseif ($specObj.PSObject.Properties['changelog'] -and $specObj.changelog) { $manifest['changelog'] = [string]$specObj.changelog }
    if ($specObj.PSObject.Properties['server'] -and $specObj.server) { $manifest['server'] = [string]$specObj.server }
    if ($rpEntry) { $manifest['resource_pack'] = $rpEntry }
    if ($backgroundEntry) { $manifest['background'] = $backgroundEntry }

    $json = $manifest | ConvertTo-Json -Depth 10 -Compress
    [IO.File]::WriteAllText($payloadPath, $json, [Text.UTF8Encoding]::new($false))
    & $openssl pkeyutl -sign -inkey $keyPath -rawin -in $payloadPath -out $signaturePath
    if ($LASTEXITCODE -ne 0) { throw 'Ed25519 signing failed.' }
    & $openssl pkeyutl -verify -pubin -keyform DER -inkey $publicPath -rawin -in $payloadPath -sigfile $signaturePath | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Ed25519 verification failed.' }

    $packOut = Join-Path $OutDir $manifestFileName
    [IO.File]::WriteAllText($packOut, ([ordered]@{
        payload = [Convert]::ToBase64String([IO.File]::ReadAllBytes($payloadPath))
        signature = [Convert]::ToBase64String([IO.File]::ReadAllBytes($signaturePath))
    } | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))

    if ($BuildManualZip) {
        $manualStage = Join-Path $temp.FullName 'manual-pack'
        New-Item -ItemType Directory -Force -Path (Join-Path $manualStage 'mods') | Out-Null
        foreach ($m in $specObj.mods) {
            if ($m.PSObject.Properties['optional'] -and $m.optional -and -not [bool]$m.optional.default) { continue }
            $src = Resolve-SourcePath $m.source
            Copy-Item -LiteralPath $src -Destination (Join-Path $manualStage "mods/$([IO.Path]::GetFileName($src))")
        }
        if ($rpEntry -and $rpSourceFile) {
            $rpDest = Join-Path $manualStage $rpEntry.target
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $rpDest) | Out-Null
            Copy-Item -LiteralPath $rpSourceFile -Destination $rpDest
        }
        if ($specObj.PSObject.Properties['files'] -and $specObj.files) {
            foreach ($f in $specObj.files) {
                $src = Resolve-SourcePath $f.source
                $dest = Join-Path $manualStage ([string]$f.path)
                New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest) | Out-Null
                Copy-Item -LiteralPath $src -Destination $dest
            }
        }
        $zipPrefix = if ($Channel -eq 'dev') { 'Dreamsborne-Dev-Pack-Manual' } else { 'Dreamsborne-SMP-Pack-Manual' }
        $zipPath = Join-Path $OutDir "$zipPrefix-r$Revision.zip"
        if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
        Compress-Archive -Path (Join-Path $manualStage '*') -DestinationPath $zipPath -CompressionLevel Optimal
        Write-Host "Manual pack ZIP: $zipPath"
    }

    Write-Host "Signed pack manifest ($Channel) ready: $packOut"
    Write-Host "Content-addressed blobs folder (shared across dev/release): $blobsDir"

    $manualZipHook = Join-Path $OutDir 'Build-ManualZip.ps1'
    if (-not $SkipManualZipHook -and (Test-Path -LiteralPath $manualZipHook -PathType Leaf)) {
        & $manualZipHook -Channel $Channel
        if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) {
            throw "Manual ZIP hook failed with exit code $LASTEXITCODE."
        }
    }
} finally {
    Remove-Item -LiteralPath $temp.FullName -Recurse -Force -ErrorAction SilentlyContinue
}
