# Builds Espalier for Windows and packages it: a folder that runs as it is,
# a zip of it, and, with Inno Setup 6 installed, a setup program.
#
#   windows/scripts/package.ps1 [-OutputDir <folder>]
#
# The version is the workspace's (windows/Cargo.toml). Nothing is signed or
# published here: sign espalier.exe between the build and the packaging with
# -SignCommand, a script block given the path of each file to sign.

param(
    [string]$OutputDir,
    [scriptblock]$SignCommand
)

$ErrorActionPreference = 'Stop'
$windows = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$root = (Resolve-Path (Join-Path $windows '..')).Path
$build = if ($env:ESPALIER_BUILD_CACHE) { $env:ESPALIER_BUILD_CACHE } else { Join-Path $env:LOCALAPPDATA 'espalier-build' }
if (-not $OutputDir) { $OutputDir = Join-Path $build 'package' }

& (Join-Path $PSScriptRoot 'fetch-git.ps1')

# A short path: Microsoft's linker fails on long ones.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $build 'target' }
# The C runtime goes in the program, so nothing has to be installed first.
$flags = $env:RUSTFLAGS
$env:RUSTFLAGS = "$flags -C target-feature=+crt-static".Trim()
$triple = 'x86_64-pc-windows-msvc'
Push-Location $windows
try {
    cargo build --release --locked --package espalier-app --package espalier-cli --package espalier-git --target $triple
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    $metadata = cargo metadata --format-version 1 --locked --filter-platform $triple | ConvertFrom-Json
} finally {
    Pop-Location
    $env:RUSTFLAGS = $flags
}
$version = ($metadata.packages | Where-Object { $_.name -eq 'espalier-app' }).version

# The folder, made afresh.
$folder = Join-Path $OutputDir "Espalier-$version-x64"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
New-Item -ItemType Directory -Force $folder | Out-Null
$program = Join-Path $folder 'espalier.exe'
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$triple\release\espalier.exe") $program
# The command line tool, in a folder of its own that can go in the Path.
$tool = Join-Path $folder 'bin\espalier.exe'
New-Item -ItemType Directory -Force (Split-Path $tool) | Out-Null
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$triple\release\espalier-cli.exe") $tool
# What git and ssh ask for credentials through.
$askpass = Join-Path $folder 'espalier-askpass.exe'
Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$triple\release\espalier-askpass.exe") $askpass
if ($SignCommand) { & $SignCommand $program; & $SignCommand $tool; & $SignCommand $askpass }
Copy-Item -Recurse (Join-Path $root 'Vendor\git-windows') (Join-Path $folder 'git')
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $folder 'LICENSE.txt')
Copy-Item (Join-Path $root 'LICENSE-THIRD-PARTY') (Join-Path $folder 'LICENSE-THIRD-PARTY.txt')
Copy-Item (Join-Path $windows 'crates\espalier-app\assets\icons\LICENSE') (Join-Path $folder 'LICENSE-LUCIDE.txt')

# The licenses of the crates built into the program.
$text = New-Object System.Text.StringBuilder
[void]$text.AppendLine("The Rust packages Espalier is built with, and their licenses.")
foreach ($package in $metadata.packages | Where-Object { $_.source } | Sort-Object name, version) {
    [void]$text.AppendLine("`n$('=' * 72)`n$($package.name) $($package.version) ($($package.license))")
    if ($package.repository) { [void]$text.AppendLine($package.repository) }
    $files = Get-ChildItem -File (Split-Path $package.manifest_path) | Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE)' }
    foreach ($file in $files) {
        [void]$text.AppendLine("`n--- $($file.Name)`n")
        [void]$text.AppendLine([IO.File]::ReadAllText($file.FullName))
    }
}
[IO.File]::WriteAllText((Join-Path $folder 'LICENSE-RUST-PACKAGES.txt'), $text.ToString())

$zip = "$folder.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
# Windows' own bsdtar, which is quicker than Compress-Archive.
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C $OutputDir (Split-Path -Leaf $folder)
if ($LASTEXITCODE -ne 0) { throw "tar failed with exit code $LASTEXITCODE" }
Write-Output "Zip: $zip"

$command = Get-Command iscc.exe -ErrorAction SilentlyContinue
$places = @($env:LOCALAPPDATA + '\Programs', ${env:ProgramFiles(x86)}, $env:ProgramFiles) | ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' }
$inno = if ($command) { $command.Source } else { $places | Where-Object { Test-Path $_ } | Select-Object -First 1 }
if ($inno) {
    & $inno /Qp "/DVersion=$version" "/DSource=$folder" "/DOutputDir=$OutputDir" (Join-Path $windows 'installer\espalier.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE" }
    $setup = Join-Path $OutputDir "Espalier-$version-setup-x64.exe"
    if ($SignCommand) { & $SignCommand $setup }
    Write-Output "Setup: $setup"
} else {
    Write-Output 'No setup program: Inno Setup 6 is not installed (https://jrsoftware.org/isinfo.php).'
}
