<#
.SYNOPSIS
Validates, hashes, Ed25519-signs, and optionally publishes a Dreamsborne Launcher release
to GitHub Releases (with SHA256SUMS.txt, changelog notes, and signed Git tag) and/or mirrors
it to a local CDN directory. Compatible with Windows PowerShell 5.1 and PowerShell 7+.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Key,
    [Parameter(Mandatory)] [string] $BinaryPath,
    [string] $Repo = 'AttlerCrow/dreamsborne-launcher',
    [string] $BaseDownloadUrl,
    [string] $OutDir,
    [string] $MirrorCdnDir,
    [string] $TagCommit = 'HEAD',
    [switch] $RunChecks,
    [switch] $CreateSignedTag,
    [switch] $PublishGitHub
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Version must match X.Y.Z, got '$Version'."
}
if ($Repo -notmatch '^[a-zA-Z0-9_-]+/[a-zA-Z0-9_.-]+$') {
    throw "Repo must match owner/name, got '$Repo'."
}

$project = Split-Path -Parent $PSScriptRoot
$keyPath = (Resolve-Path -LiteralPath $Key).Path
$binSource = (Resolve-Path -LiteralPath $BinaryPath).Path
$tag = "v$Version"

# 1. Verify version consistency across Cargo.toml, Cargo.lock, app.rc, and CHANGELOG.md.
$cargoToml = [IO.File]::ReadAllText((Join-Path $project 'Cargo.toml'))
if ($cargoToml -notmatch "(?m)^version\s*=\s*`"$([regex]::Escape($Version))`"") {
    throw "Cargo.toml version does not match $Version."
}
$cargoLock = [IO.File]::ReadAllText((Join-Path $project 'Cargo.lock'))
if ($cargoLock -notmatch "(?s)name\s*=\s*`"dreamsborne-launcher`"\r?\nversion\s*=\s*`"$([regex]::Escape($Version))`"") {
    throw "Cargo.lock dreamsborne-launcher version does not match $Version."
}
$appRc = [IO.File]::ReadAllText((Join-Path $project 'assets/windows/app.rc'))
$rcQuad = ($Version -replace '\.', ',') + ',0'
if ($appRc -notmatch "FILEVERSION\s+$([regex]::Escape($rcQuad))" -or $appRc -notmatch "`"FileVersion`",\s*`"$([regex]::Escape($Version))`"") {
    throw "assets/windows/app.rc version does not match $Version ($rcQuad)."
}
$changelogPath = Join-Path $project 'CHANGELOG.md'
if (-not (Test-Path -LiteralPath $changelogPath -PathType Leaf)) {
    throw 'CHANGELOG.md is missing.'
}
$changelogText = [IO.File]::ReadAllText($changelogPath)
$sectionPattern = "(?ms)^## \[$([regex]::Escape($Version))\][^\r\n]*\r?\n(.*?)(?=^## \[|^\[[^\]]+\]:|\z)"
$sectionMatch = [regex]::Match($changelogText, $sectionPattern)
if (-not $sectionMatch.Success) {
    throw "CHANGELOG.md is missing a section for [$Version]."
}
$releaseNotes = $sectionMatch.Groups[1].Value.Trim()

# 2. Optional test + clippy gate.
if ($RunChecks) {
    Push-Location $project
    try {
        cargo test --locked
        if ($LASTEXITCODE -ne 0) { throw 'cargo test --locked failed.' }
        cargo clippy --all-targets --locked -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed.' }
    } finally {
        Pop-Location
    }
}

# 3. Locate OpenSSL for Ed25519 signing.
$opensslCmd = Get-Command openssl.exe -ErrorAction SilentlyContinue
$openssl = if ($opensslCmd) { $opensslCmd.Source } else { Join-Path $env:ProgramFiles 'Git/usr/bin/openssl.exe' }
if (-not (Test-Path -LiteralPath $openssl -PathType Leaf)) {
    throw 'OpenSSL not found. Install OpenSSL or Git for Windows.'
}

function Write-SignedLauncherManifest([string] $ManifestPath, [string] $ArtifactUrl, [string] $Ver, [long] $Size, [string] $Sha256) {
    $tmp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ('db-rel-' + [Guid]::NewGuid()))
    try {
        $payloadFile = Join-Path $tmp.FullName 'payload.json'
        $sigFile = Join-Path $tmp.FullName 'sig.bin'
        $pubFile = Join-Path $tmp.FullName 'pub.der'

        $payloadObj = [ordered]@{
            kind = 'dreamsborne-launcher'
            version = $Ver
            artifacts = @(
                [ordered]@{
                    platform = 'windows'
                    arch = 'x86_64'
                    url = $ArtifactUrl
                    size = $Size
                    sha256 = $Sha256
                }
            )
        }
        $utf8NoBom = [Text.UTF8Encoding]::new($false)
        [IO.File]::WriteAllText($payloadFile, ($payloadObj | ConvertTo-Json -Depth 10 -Compress), $utf8NoBom)

        & $openssl pkey -in $keyPath -pubout -outform DER -out $pubFile
        if ($LASTEXITCODE -ne 0) { throw 'Failed to derive Ed25519 public key.' }
        & $openssl pkeyutl -sign -inkey $keyPath -rawin -in $payloadFile -out $sigFile
        if ($LASTEXITCODE -ne 0) { throw 'Ed25519 signing failed.' }
        & $openssl pkeyutl -verify -pubin -keyform DER -inkey $pubFile -rawin -in $payloadFile -sigfile $sigFile | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Ed25519 verification failed.' }

        $envelope = [ordered]@{
            payload = [Convert]::ToBase64String([IO.File]::ReadAllBytes($payloadFile))
            signature = [Convert]::ToBase64String([IO.File]::ReadAllBytes($sigFile))
        } | ConvertTo-Json -Compress
        [IO.File]::WriteAllText($ManifestPath, $envelope, $utf8NoBom)
    } finally {
        Remove-Item -LiteralPath $tmp.FullName -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# 4. Stage versioned binary, SHA256SUMS.txt, notes, and signed launcher.json.
if (-not $OutDir) {
    $OutDir = Join-Path $project "dist/releases/$tag"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$assetName = "Dreamsborne-Launcher-$Version-windows-x86_64.exe"
$stagedExe = Join-Path $OutDir $assetName
Copy-Item -LiteralPath $binSource -Destination $stagedExe -Force
$exeItem = Get-Item -LiteralPath $stagedExe
$exeSha256 = (Get-FileHash -LiteralPath $stagedExe -Algorithm SHA256).Hash.ToLowerInvariant()

$utf8NoBom = [Text.UTF8Encoding]::new($false)
$sumsPath = Join-Path $OutDir 'SHA256SUMS.txt'
[IO.File]::WriteAllText($sumsPath, "$exeSha256  $assetName`n", $utf8NoBom)

$ghBaseUrl = if ($BaseDownloadUrl) { $BaseDownloadUrl.TrimEnd('/') } else { "https://github.com/$Repo/releases/download/$tag" }
$manifestPath = Join-Path $OutDir 'launcher.json'
Write-SignedLauncherManifest -ManifestPath $manifestPath -ArtifactUrl "$ghBaseUrl/$assetName" -Ver $Version -Size $exeItem.Length -Sha256 $exeSha256

$notesBody = @"
## Dreamsborne Launcher $tag

$releaseNotes

---

### Verification (SHA-256)
``````text
$exeSha256  $assetName
``````

- Manifest ``launcher.json`` is signed with the project's offline **Ed25519** release key.
- Tag ``$tag`` is **cryptographically signed** (SSH Ed25519, see ``SECURITY.md``).
- > **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**
"@
$notesPath = Join-Path $OutDir 'RELEASE_NOTES.md'
[IO.File]::WriteAllText($notesPath, $notesBody, $utf8NoBom)

# 5. Optional signed Git tag.
if ($CreateSignedTag) {
    Push-Location $project
    try {
        $existing = git tag -l $tag
        if (-not $existing) {
            git tag -s $tag $TagCommit -m "Release $tag"
            if ($LASTEXITCODE -ne 0) { throw "Failed to create GPG-signed tag $tag." }
        }
        git tag -v $tag
        if ($LASTEXITCODE -ne 0) { throw "GPG verification failed for tag $tag." }
        git push origin $tag
        if ($LASTEXITCODE -ne 0) { throw "Failed to push tag $tag." }
    } finally {
        Pop-Location
    }
}

# 6. Optional GitHub Release publish via gh CLI.
if ($PublishGitHub) {
    $gh = (Get-Command gh.exe -ErrorAction Stop).Source
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & $gh release view $tag --repo $Repo *> $null
    $releaseExists = ($LASTEXITCODE -eq 0)
    $ErrorActionPreference = $prevEap
    if ($releaseExists) {
        & $gh release upload $tag $stagedExe $sumsPath $manifestPath --repo $Repo --clobber
        if ($LASTEXITCODE -ne 0) { throw 'gh release upload failed.' }
        & $gh release edit $tag --repo $Repo --title "Dreamsborne Launcher $tag" --notes-file $notesPath
        if ($LASTEXITCODE -ne 0) { throw 'gh release edit failed.' }
    } else {
        & $gh release create $tag $stagedExe $sumsPath $manifestPath --repo $Repo --title "Dreamsborne Launcher $tag" --notes-file $notesPath
        if ($LASTEXITCODE -ne 0) { throw 'gh release create failed.' }
    }
}

# 7. Optional mirror into local CDN directory (keeping immutable versioned filename + launcher.json).
if ($MirrorCdnDir) {
    $cdnLauncherDir = Join-Path $MirrorCdnDir 'launcher'
    New-Item -ItemType Directory -Force -Path $cdnLauncherDir | Out-Null
    Copy-Item -LiteralPath $stagedExe -Destination (Join-Path $cdnLauncherDir $assetName) -Force
    Copy-Item -LiteralPath $stagedExe -Destination (Join-Path $cdnLauncherDir 'Dreamsborne-Launcher.exe') -Force
    $cdnManifest = Join-Path $MirrorCdnDir 'launcher.json'
    Write-SignedLauncherManifest -ManifestPath $cdnManifest -ArtifactUrl "https://cdn.dreamsborne.com/launcher/$assetName" -Ver $Version -Size $exeItem.Length -Sha256 $exeSha256
    Write-Host "Mirrored to CDN: $cdnManifest"
}

Write-Host "Staged release $tag in $OutDir"
Write-Host "SHA-256 ($assetName): $exeSha256"
