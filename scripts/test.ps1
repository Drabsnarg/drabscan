# Runs every check on Windows. Works in Windows PowerShell 5.1 and PowerShell 7.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
Write-Host "PowerShell $($PSVersionTable.PSVersion)"

function Invoke-Checked {
    param([string]$Program, [string[]]$Arguments)
    # Cargo reports progress on the error stream, which 5.1 would treat as a failure.
    $before = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & $Program @Arguments
    $code = $LASTEXITCODE
    $ErrorActionPreference = $before
    if ($code -ne 0) { throw "$Program $($Arguments -join ' ') failed with code $code" }
}

Invoke-Checked cargo @('test', '--workspace', '--locked')
Invoke-Checked cargo @('build', '--workspace', '--release', '--locked')

# The totals have to match what Windows itself counts, and the output has to
# survive being captured by either PowerShell.
$program = Get-ChildItem -Path 'target/release' | Where-Object { $_.BaseName -eq 'drabscan' -and $_.Extension -in '.exe', '' } | Select-Object -First 1
$samples = (Resolve-Path 'tests/fixtures').Path
$data = Join-Path ([IO.Path]::GetTempPath()) ("drabscan-test-" + [guid]::NewGuid())
try {
    $output = & $program.FullName --data $data scan $samples
    if ($LASTEXITCODE -ne 0) { throw "scan failed with code $LASTEXITCODE" }
    $files = Get-ChildItem -LiteralPath $samples -Recurse -Force -File
    $sum = ($files | Measure-Object -Property Length -Sum).Sum
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $expected = '{0} files, * ({1} bytes) in *' -f @($files).Count, ([long]$sum).ToString('N0', $invariant)
    if (-not (@($output) -like $expected)) { throw "expected '$expected' but got:`n$($output -join "`n")" }
    Write-Host "Totals match the system: $($output[0])"
}
finally {
    if (Test-Path -LiteralPath $data) { Remove-Item -LiteralPath $data -Recurse }
}
& (Join-Path $PSScriptRoot 'test-apps.ps1')
if (-not $?) { throw 'app check tests failed' }
Write-Host 'All checks passed.'
