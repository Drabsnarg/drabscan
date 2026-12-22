# Fails if a built program names a folder of the computer that built it, such as
# the user folder. Works in Windows PowerShell 5.1 and PowerShell 7.
param([Parameter(Mandatory = $true)][string[]]$Path)
$ErrorActionPreference = 'Stop'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$private = @($env:USERPROFILE, $repo, $env:CARGO_HOME, $env:RUSTUP_HOME) |
    Where-Object { $_ } |
    ForEach-Object { $_; $_.Replace('\', '/') } |
    Sort-Object -Unique

$latin = [Text.Encoding]::GetEncoding(28591)
$found = @()
foreach ($file in $Path) {
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $file).Path)
    # One character for each byte, so plain and two-byte text can both be searched.
    $text = $latin.GetString($bytes)
    foreach ($folder in $private) {
        $plain = $latin.GetString([Text.Encoding]::UTF8.GetBytes($folder))
        $wide = $latin.GetString([Text.Encoding]::Unicode.GetBytes($folder))
        foreach ($wanted in $plain, $wide) {
            if ($text.IndexOf($wanted, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                $found += "$file names $folder"
            }
        }
    }
}
if ($found) { throw "private paths in built programs:`n$(($found | Sort-Object -Unique) -join "`n")" }
Write-Host "No private paths in: $($Path -join ', ')"
