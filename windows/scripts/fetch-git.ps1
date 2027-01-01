# Installs the bundled git for the Windows build at Vendor/git-windows.
#
# Downloads desktop's prebuilt git (dugite-native, which includes Git LFS and
# Git Credential Manager) for the release pinned in scripts/git-version,
# verifies the tarball against scripts/git-checksums, and unpacks it.
# Idempotent: exits early when Vendor/git-windows already holds the pinned
# build. Tarballs are cached in %LOCALAPPDATA%\espalier-build (override with
# ESPALIER_BUILD_CACHE), so other checkouts install without the network.

$ErrorActionPreference = 'Stop'

$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$tag = (Get-Content (Join-Path $root 'scripts\git-version') -Raw).Trim()
$checksums = Join-Path $root 'scripts\git-checksums'
$dest = Join-Path $root 'Vendor\git-windows'
$stamp = "$tag windows-x64"
$stampFile = Join-Path $dest '.espalier-git'

if ((Test-Path $stampFile) -and ((Get-Content $stampFile -Raw).Trim() -eq $stamp)) {
    Write-Output "Vendor/git-windows is up to date ($stamp)"
    exit 0
}

$entry = Get-Content $checksums | Where-Object { $_ -match '-windows-x64\.tar\.gz$' } | Select-Object -First 1
if (-not $entry) { throw 'scripts/git-checksums has no windows-x64 entry' }
$expected, $asset = $entry -split '\s+', 2

$cacheRoot = if ($env:ESPALIER_BUILD_CACHE) { $env:ESPALIER_BUILD_CACHE } else { Join-Path $env:LOCALAPPDATA 'espalier-build' }
$cache = Join-Path $cacheRoot "dugite-native\$tag"
New-Item -ItemType Directory -Force $cache | Out-Null
$tarball = Join-Path $cache $asset

if (-not (Test-Path $tarball)) {
    Write-Output "Downloading $asset"
    $url = "https://github.com/desktop/dugite-native/releases/download/$tag/$asset"
    Invoke-WebRequest -Uri $url -OutFile "$tarball.partial" -UseBasicParsing
    Move-Item -Force "$tarball.partial" $tarball
}

$actual = (Get-FileHash -Algorithm SHA256 $tarball).Hash.ToLowerInvariant()
if ($actual -ne $expected) {
    Remove-Item -Force $tarball
    throw "Checksum mismatch for ${asset}: expected $expected, got $actual"
}

if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
New-Item -ItemType Directory -Force $dest | Out-Null
# Windows' own bsdtar.
& "$env:SystemRoot\System32\tar.exe" -xzf $tarball -C $dest
if ($LASTEXITCODE -ne 0) { throw "tar failed with exit code $LASTEXITCODE" }
Set-Content -NoNewline -Encoding ascii $stampFile $stamp
Write-Output "Installed git $tag at Vendor/git-windows"
