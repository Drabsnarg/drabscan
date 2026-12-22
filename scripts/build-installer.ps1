<#
.SYNOPSIS
Builds drabscan and its Windows installer. Needs Rust and Inno Setup.
.DESCRIPTION
Writes drabscan-setup-<version>.exe to -OutDir and prints its path last.
-TestBuild makes a copy that installs as "drabscan test", so testing never touches a real install.
Works in Windows PowerShell 5.1 and PowerShell 7.
#>
param(
    [string]$OutDir,
    # For testing an upgrade. Normally the version in Cargo.toml.
    [string]$Version,
    [switch]$TestBuild
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
if (-not $OutDir) { $OutDir = Join-Path (Get-Location) 'dist' }

$compiler = @($env:ISCC
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe')
    (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe')
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')) |
    Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (-not $compiler) { throw 'Inno Setup is not installed. Get it from https://jrsoftware.org/isdl.php, or set ISCC to ISCC.exe.' }

# Keeps the folders of this computer, such as the user folder, out of the programs.
$remap = @(@($env:USERPROFILE, '~'), @($env:CARGO_HOME, 'cargo'), @($env:RUSTUP_HOME, 'rustup'), @((Get-Location).Path, '.')) |
    Where-Object { $_[0] } |
    ForEach-Object { '--remap-path-prefix={0}={1}' -f $_[0], $_[1] }
$flagsBefore = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = $remap -join [string][char]0x1f

# Cargo reports progress on the error stream, which 5.1 would treat as a failure.
$ErrorActionPreference = 'Continue'
& cargo build --workspace --release --locked
$code = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
$env:CARGO_ENCODED_RUSTFLAGS = $flagsBefore
if ($code -ne 0) { throw "cargo build failed with code $code" }
& (Join-Path $PSScriptRoot 'check-built-paths.ps1') -Path 'target\release\drabscan.exe', 'target\release\drabscan-window.exe'

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$notices = Join-Path (Get-Location) 'target\THIRD-PARTY-NOTICES.txt'
& (Join-Path $PSScriptRoot 'third-party-notices.ps1') -OutFile $notices

if (-not $Version) {
    $Version = [regex]::Match((Get-Content -Raw 'Cargo.toml'), '(?m)^version = "([^"]+)"').Groups[1].Value
}
# The window's build writes its own icon; the installer wears the same one.
$icon = Get-ChildItem 'target\release\build\drabscan-window-*\out\drabscan.ico' | Sort-Object LastWriteTime | Select-Object -Last 1
$options = @('/Qp', "/DAppVersion=$version", "/DNotices=$notices", "/DIconFile=$($icon.FullName)", "/O$OutDir")
if ($TestBuild) { $options += '/DTestBuild' }
& $compiler @options 'installer\drabscan.iss' | Write-Host
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with code $LASTEXITCODE" }
Join-Path $OutDir "drabscan-setup-$version.exe"
