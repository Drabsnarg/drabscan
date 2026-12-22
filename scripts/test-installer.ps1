# Builds a test copy of the Windows installer, installs it to a temporary folder and removes it again.
# Needs Inno Setup. Works in Windows PowerShell 5.1 and PowerShell 7.
$ErrorActionPreference = 'Stop'
$script:failed = 0
function Check([string]$What, $Expected, $Actual) {
    if ("$Expected" -ceq "$Actual") { Write-Host "PASS  $What" }
    else { $script:failed++; Write-Host "FAIL  $What  (expected '$Expected', got '$Actual')" }
}
function Invoke-Setup([string]$Program, [string[]]$Arguments) {
    (Start-Process -FilePath $Program -ArgumentList $Arguments -Wait -PassThru).ExitCode
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("drabscan-installer-test-" + [guid]::NewGuid().ToString('N'))
$app = Join-Path $work 'app'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'drabscan test.lnk'
$data = Join-Path $env:LOCALAPPDATA 'drabscan'
$hadData = Test-Path -LiteralPath $data
$marker = Join-Path $data 'installer-test-marker.txt'
try {
    $setup = @(& (Join-Path $PSScriptRoot 'build-installer.ps1') -TestBuild -OutDir $work)[-1]
    Check 'the installer is built' $true (Test-Path -LiteralPath $setup)

    Check 'silent install succeeds' 0 (Invoke-Setup $setup '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', "/DIR=`"$app`"")
    foreach ($f in 'drabscan.exe', 'drabscan-window.exe', 'LICENSE.txt', 'THIRD-PARTY-NOTICES.txt', 'README.md', 'unins000.exe') {
        Check "installed $f" $true (Test-Path -LiteralPath (Join-Path $app $f))
    }
    Check 'the Start menu has a shortcut' $true (Test-Path -LiteralPath $menu)
    $version = & (Join-Path $app 'drabscan.exe') --version
    Check 'the installed program runs' $true ($version -like 'drabscan *')

    # A newer setup run over an installed one, with the window left open.
    $newer = @(& (Join-Path $PSScriptRoot 'build-installer.ps1') -TestBuild -OutDir (Join-Path $work 'newer') -Version '9.9.9')[-1]
    $open = Start-Process -FilePath (Join-Path $app 'drabscan-window.exe') -ArgumentList '--data', "`"$(Join-Path $work 'data')`"" -PassThru
    Start-Sleep -Seconds 3
    Check 'installing over it succeeds' 0 (Invoke-Setup $newer '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER')
    Check 'the open window was closed for the update' $true ($open.HasExited)
    if (-not $open.HasExited) { $open.Kill() }
    $entries = @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' |
        ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object { $_.DisplayName -like 'drabscan test*' })
    Check 'it is still listed once' 1 $entries.Count
    Check 'as the new version' '9.9.9' $entries[0].DisplayVersion
    Check 'in the same folder' $app.TrimEnd('\') ([string]$entries[0].InstallLocation).TrimEnd('\')

    $notices = Get-Content -Raw -LiteralPath (Join-Path $app 'THIRD-PARTY-NOTICES.txt')
    Check 'notices name the window library' $true ($notices -match '(?m)^eframe ')
    Check 'notices carry the font licences' $true ($notices -match 'SIL OPEN FONT LICENSE' -and $notices -match 'UBUNTU FONT LICENCE')
    Check 'notices carry the Apache licence' $true ($notices -match 'Apache License\s+Version 2\.0')

    New-Item -ItemType Directory -Force -Path $data | Out-Null
    Set-Content -LiteralPath $marker -Value 'made up'
    Check 'silent uninstall succeeds' 0 (Invoke-Setup (Join-Path $app 'unins000.exe') '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    # The uninstaller finishes from a copy of itself, a moment after it returns.
    for ($i = 0; $i -lt 50 -and (Test-Path -LiteralPath $app); $i++) { Start-Sleep -Milliseconds 200 }
    Check 'the program folder is gone' $false (Test-Path -LiteralPath $app)
    Check 'the shortcut is gone' $false (Test-Path -LiteralPath $menu)
    Check 'saved scans are kept unless someone says to delete them' $true (Test-Path -LiteralPath $marker)
}
finally {
    if (Test-Path -LiteralPath (Join-Path $app 'unins000.exe')) { Invoke-Setup (Join-Path $app 'unins000.exe') '/VERYSILENT', '/SUPPRESSMSGBOXES' | Out-Null }
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
    if (-not $hadData -and (Test-Path -LiteralPath $data) -and -not (Get-ChildItem -LiteralPath $data -Force)) { Remove-Item -LiteralPath $data }
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
}
if ($script:failed) { throw "$script:failed installer tests failed" }
Write-Host 'Installer tests passed.'
