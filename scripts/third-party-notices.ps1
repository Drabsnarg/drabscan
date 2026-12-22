# Writes the licence notices of every library and font built into the Windows programs.
# Works in Windows PowerShell 5.1 and PowerShell 7.
param([Parameter(Mandatory)][string]$OutFile)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$ErrorActionPreference = 'Continue'
$tree = & cargo tree --workspace --locked --target x86_64-pc-windows-msvc --edges normal --prefix none --format '{p}|{l}'
$code = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($code -ne 0) { throw "cargo tree failed with code $code" }

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$sources = @(Get-ChildItem -LiteralPath (Join-Path $cargoHome 'registry\src') -Directory)
$libraries = $tree | ForEach-Object {
    if ($_ -match '^(\S+) v([^ |]+)[^|]*\|(.*?)( \(\*\))?$' -and $Matches[1] -notlike 'drabscan*') {
        [pscustomobject]@{ Name = $Matches[1]; Version = $Matches[2]; Licence = $Matches[3] }
    }
} | Sort-Object Name, Version -Unique

$text = New-Object System.Collections.Generic.List[string]
$text.Add('drabscan includes the libraries and fonts below. Each keeps its own licence.')
$apache = $null
foreach ($l in $libraries) {
    $dir = $sources | ForEach-Object { Join-Path $_.FullName "$($l.Name)-$($l.Version)" } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $dir) { throw "no source folder for $($l.Name) $($l.Version)" }
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)')
    if (Test-Path -LiteralPath (Join-Path $dir 'fonts')) {
        $files += @(Get-ChildItem -LiteralPath (Join-Path $dir 'fonts') -Filter '*.txt')
    }
    $text.Add(''); $text.Add('=' * 72); $text.Add("$($l.Name) $($l.Version) - $($l.Licence)")
    if (-not ($files | Where-Object Directory -match 'fonts$') -and $l.Name -eq 'epaint_default_fonts') { throw 'the font licences were not found' }
    if (-not @($files | Where-Object { $_.Directory.Name -ne 'fonts' }).Count) {
        # Some libraries publish no licence file. Every one of those offers Apache-2.0,
        # given once at the end, or the Boost licence, which asks for no notice with a program.
        if ($l.Licence -notmatch 'Apache-2\.0|^BSL-1\.0$') { throw "no licence text for $($l.Name): $($l.Licence)" }
        $text.Add('Published without a licence file. See https://crates.io/crates/' + $l.Name)
    }
    foreach ($f in $files) {
        $body = Get-Content -Raw -Encoding UTF8 -LiteralPath $f.FullName
        if (-not $apache -and $body -match 'Apache License\s+Version 2\.0, January 2004' -and $body -match 'END OF TERMS') { $apache = $body }
        $text.Add(''); $text.Add("--- $($f.Name)"); $text.Add($body)
    }
}
if (-not $apache) { throw 'no copy of the Apache licence was found' }

# The window's own typefaces, each under the SIL Open Font License.
foreach ($f in Get-ChildItem -LiteralPath 'window\assets\fonts' -Filter '*-OFL.txt' | Sort-Object Name) {
    $text.Add(''); $text.Add('=' * 72); $text.Add("$($f.BaseName -replace '-OFL$','') font - OFL-1.1")
    $text.Add((Get-Content -Raw -Encoding UTF8 -LiteralPath $f.FullName))
}
$text.Add(''); $text.Add('=' * 72); $text.Add('Apache License 2.0, for the libraries above that publish no licence file'); $text.Add($apache)
Set-Content -LiteralPath $OutFile -Value $text -Encoding UTF8
