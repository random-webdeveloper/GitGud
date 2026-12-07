# Build an optimised GitGud release on Windows and package it.
# Mirrors build-release.sh.
#
#   .\build-release.ps1            build + package into dist\
#   .\build-release.ps1 -Install   ... and install for the current user
#                                  (%LOCALAPPDATA%\Programs\GitGud + Start menu entry)
#
# Output: dist\gitgud-<version>-windows-<arch>\ and a .zip next to it.
# Needs the Rust toolchain (MSVC) and, at runtime, an installed git.
# If script execution is blocked: powershell -ExecutionPolicy Bypass -File .\build-release.ps1

[CmdletBinding()]
param(
    [switch]$Install
)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

$AppId = 'dev.gitgud.GitGud'
$Version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$Arch = switch ($env:PROCESSOR_ARCHITECTURE) {
    'AMD64' { 'x86_64' }
    'ARM64' { 'aarch64' }
    default { $env:PROCESSOR_ARCHITECTURE.ToLower() }
}
$Name = "gitgud-$Version-windows-$Arch"
$Out = Join-Path 'dist' $Name

Write-Host "> Building GitGud $Version (windows/$Arch, release) ..."
$sw = [System.Diagnostics.Stopwatch]::StartNew()
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit code $LASTEXITCODE)" }
Write-Host ("  done in {0:N0} s" -f $sw.Elapsed.TotalSeconds)

Write-Host "> Packaging $Out"
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force -Path (Join-Path $Out 'licenses') | Out-Null
Copy-Item 'target\release\gitgud.exe' $Out
Copy-Item 'assets\logo\gitgud.svg' (Join-Path $Out "$AppId.svg")
Copy-Item 'assets\logo\gitgud-256.png' (Join-Path $Out "$AppId.png")
Copy-Item 'assets\logo\gitgud.ico' (Join-Path $Out 'gitgud.ico')
Copy-Item 'assets\fonts\*-OFL.txt', 'assets\fonts\*-TRADEMARKS.md' (Join-Path $Out 'licenses')

$Zip = Join-Path 'dist' "$Name.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path $Out -DestinationPath $Zip
$size = '{0:N1} MB' -f ((Get-Item (Join-Path $Out 'gitgud.exe')).Length / 1MB)
Write-Host "  binary: $size, archive: $Zip"

if ($Install) {
    Write-Host "> Installing for $env:USERNAME"
    $Prefix = Join-Path $env:LOCALAPPDATA 'Programs\GitGud'
    New-Item -ItemType Directory -Force -Path $Prefix | Out-Null
    # a running GitGud keeps gitgud.exe locked
    if (Get-Process -Name 'gitgud' -ErrorAction SilentlyContinue) {
        throw 'GitGud is running - close it and run the script again.'
    }
    Copy-Item -Recurse -Force (Join-Path $Out '*') $Prefix

    # Start menu shortcut
    $Programs = [Environment]::GetFolderPath('Programs')
    $Lnk = Join-Path $Programs 'GitGud.lnk'
    $Shell = New-Object -ComObject WScript.Shell
    $Shortcut = $Shell.CreateShortcut($Lnk)
    $Shortcut.TargetPath = Join-Path $Prefix 'gitgud.exe'
    $Shortcut.WorkingDirectory = $env:USERPROFILE
    $Shortcut.Description = 'Git client'
    $Shortcut.IconLocation = (Join-Path $Prefix 'gitgud.ico') + ',0'
    $Shortcut.Save()
    Write-Host "  installed: $Prefix\gitgud.exe + Start menu entry `"GitGud`""
}

Write-Host 'Finished'
