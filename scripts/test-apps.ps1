# Tests check-apps.ps1 on made-up apps. Works in Windows PowerShell 5.1 and PowerShell 7.
$ErrorActionPreference = 'Stop'
$script:failed = 0
function Check([string]$What, $Expected, $Actual) {
    if ("$Expected" -ceq "$Actual") { Write-Host "PASS  $What" }
    else { $script:failed++; Write-Host "FAIL  $What  (expected '$Expected', got '$Actual')" }
}
function ConvertTo-Rot13([string]$Text) {
    -join ($Text.ToCharArray() | ForEach-Object {
        $c = [int]$_
        if (($c -ge 65 -and $c -le 90)) { [char](($c - 65 + 13) % 26 + 65) }
        elseif ($c -ge 97 -and $c -le 122) { [char](($c - 97 + 13) % 26 + 97) }
        else { [char]$c }
    })
}

$id = [guid]::NewGuid().ToString('N')
$reg = "HKCU:\Software\drabscan-test-$id"
$work = Join-Path ([IO.Path]::GetTempPath()) "drabscan-apps-test-$id"
$desk = Join-Path $work 'desktop'
$out = Join-Path $work 'out'
try {
    $paint = Join-Path $work 'Paint Demo'
    New-Item -ItemType Directory -Force -Path $paint, $desk | Out-Null
    $exe = Join-Path $paint 'paint.exe'
    Set-Content -LiteralPath $exe -Value 'made up'

    function New-Entry([string]$Key, [hashtable]$Values) {
        New-Item -Path "$reg\$Key" -Force | Out-Null
        foreach ($n in $Values.Keys) { New-ItemProperty -Path "$reg\$Key" -Name $n -Value $Values[$n] | Out-Null }
    }
    New-Entry 'Uninstall\paint' @{ DisplayName = 'Paint Demo'; DisplayVersion = '2.1'; Publisher = 'Example Co'
        InstallDate = '20250314'; EstimatedSize = 2048; InstallLocation = "$paint\" }
    New-Entry 'Uninstall\tiny' @{ DisplayName = 'Tiny Tool' }
    New-Entry 'Uninstall\hidden' @{ DisplayName = 'Hidden Part'; SystemComponent = 1 }
    New-Entry 'Uninstall\patch' @{ DisplayName = 'Paint Patch'; ParentKeyName = 'paint' }
    New-Entry 'Uninstall\noname' @{ Publisher = 'Example Co' }
    $suite = Join-Path $work 'Suite'
    New-Entry 'Uninstall\old' @{ DisplayName = 'Suite Editor'; InstallLocation = $suite }
    New-Entry 'Uninstall\new' @{ DisplayName = 'Suite Mixer'; InstallLocation = $suite }
    # A drive letter nothing uses stands in for a drive that is unplugged.
    $free = [string]([char[]](90..68) | Where-Object { "$_`:\" -notin [IO.Directory]::GetLogicalDrives() } | Select-Object -First 1)
    New-Entry 'Run' @{ Painter = "`"$exe`" /tray"; Ghost = 'C:\no such folder\ghost.exe -x'; Away = "$free`:\tools\away.exe" }

    $data = New-Object byte[] 72
    [BitConverter]::GetBytes([int]3).CopyTo($data, 4)
    $when = [datetime]::SpecifyKind([datetime]'2026-05-06T12:00:00', 'Utc')
    [BitConverter]::GetBytes($when.ToFileTimeUtc()).CopyTo($data, 60)
    New-Entry 'UserAssist\{made-up}\Count' @{ (ConvertTo-Rot13 $exe) = $data
        (ConvertTo-Rot13 (Join-Path $suite 'other\tool.exe')) = $data }

    $shell = New-Object -ComObject WScript.Shell
    foreach ($pair in @(@('Good.lnk', $exe), @('Broken.lnk', 'C:\no such folder\gone.exe'))) {
        $s = $shell.CreateShortcut((Join-Path $desk $pair[0])); $s.TargetPath = $pair[1]; $s.Save()
    }
    Set-Content -LiteralPath (Join-Path $desk 'notes.txt') -Value 'hello'
    $before = Get-ChildItem -LiteralPath $desk | ForEach-Object { "$($_.Name)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" }

    & (Join-Path $PSScriptRoot 'check-apps.ps1') -OutDir $out -UninstallKey "$reg\Uninstall", "$reg\NotThere" `
        -RunKey "$reg\Run" -StartupFolder (Join-Path $work 'none') -DesktopFolder $desk `
        -UserAssistKey "$reg\UserAssist" -NoStoreApps | Out-Null

    $apps = @(Import-Csv (Join-Path $out 'apps.csv'))
    Check 'hidden parts, patches and unnamed entries are left out' 'Paint Demo;Suite Editor;Suite Mixer;Tiny Tool' (($apps.Name | Sort-Object) -join ';')
    $a = $apps | Where-Object Name -eq 'Paint Demo'
    Check 'install date' '2025-03-14' $a.Installed
    Check 'size in MB' '2' $a.SizeMB
    Check 'last launch comes from Windows' '2026-05-06' $a.LastLaunched
    $t = $apps | Where-Object Name -eq 'Tiny Tool'
    Check 'no record means blank, not a guess' '||' "$($t.LastLaunched)|$($t.Installed)|$($t.SizeMB)"

    $shared = @($apps | Where-Object Name -like 'Suite *')
    Check 'a folder shared by apps credits none of them' '|' (($shared.LastLaunched) -join '|')

    $run = @(Import-Csv (Join-Path $out 'startup.csv'))
    Check 'startup entry with its program present' 'False' ($run | Where-Object Name -eq 'Painter').TargetMissing
    Check 'startup entry whose program is gone' 'True' ($run | Where-Object Name -eq 'Ghost').TargetMissing

    Check 'a program on a drive that is not there is not called missing' '' ($run | Where-Object Name -eq 'Away').TargetMissing

    $d = @(Import-Csv (Join-Path $out 'desktop.csv'))
    Check 'every desktop item is listed' 3 $d.Count
    Check 'broken shortcut is flagged' 'True' ($d | Where-Object Name -eq 'Broken.lnk').TargetMissing
    Check 'working shortcut is not flagged' 'False' ($d | Where-Object Name -eq 'Good.lnk').TargetMissing
    $after = Get-ChildItem -LiteralPath $desk | ForEach-Object { "$($_.Name)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" }
    Check 'the desktop is unchanged' ($before -join ';') ($after -join ';')

    $md = Get-Content -Raw (Join-Path $out 'apps.md')
    Check 'summary lists the app' $true ($md -match 'Paint Demo')
    Check 'summary warns that a launch date can be older than the truth' $true ($md -match 'can be older than the real last use')
}
finally {
    if (Test-Path $reg) { Remove-Item -Path $reg -Recurse -Force }
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
}
if ($script:failed) { throw "$script:failed app check tests failed" }
Write-Host 'App check tests passed.'
