<#
.SYNOPSIS
Lists installed apps, startup entries and desktop items. It only reads; you pick what to uninstall.
.DESCRIPTION
Writes apps.md, apps.csv, startup.csv and desktop.csv to -OutDir. Nothing else is changed.
It never runs an uninstaller. Works in Windows PowerShell 5.1 and PowerShell 7.
.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\check-apps.ps1
#>
param(
    [string]$OutDir = (Join-Path $env:USERPROFILE 'drabscan-apps'),
    [string[]]$UninstallKey = @('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'),
    [string[]]$RunKey = @('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run',
        'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'),
    [string[]]$StartupFolder = @([Environment]::GetFolderPath('Startup'), [Environment]::GetFolderPath('CommonStartup')),
    [string[]]$DesktopFolder = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('CommonDesktopDirectory')),
    [string]$UserAssistKey = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\UserAssist',
    [switch]$NoStoreApps
)
$ErrorActionPreference = 'Stop'
$notRead = New-Object System.Collections.Generic.List[string]
$shell = New-Object -ComObject WScript.Shell

# $true or $false when it can be told, blank when it cannot. Network paths are not touched.
function Test-Missing([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:\\') { return '' }
    try {
        $drive = New-Object IO.DriveInfo $Path.Substring(0, 1)
        if ($drive.DriveType -eq 'Network' -or -not $drive.IsReady) { return '' }
        return -not (Test-Path -LiteralPath $Path)
    } catch { return '' }
}

function Get-ProgramPath([string]$Command) {
    $c = [Environment]::ExpandEnvironmentVariables($Command).Trim()
    if ($c -match '^"([^"]+)"') { return $Matches[1] }
    if ($c -match '^(.+?\.(exe|com|bat|cmd))(\s|$)') { return $Matches[1] }
    return ''
}

# Windows keeps the last launch of programs started from Explorer, for this user only.
function Get-LaunchRecord {
    $folders = @{ '{6D809377-6AF0-444B-8957-A3773F02200E}' = $env:ProgramW6432
                  '{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}' = ${env:ProgramFiles(x86)}
                  '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}' = (Join-Path $env:SystemRoot 'System32') }
    if (-not (Test-Path $UserAssistKey)) { return }
    foreach ($group in Get-ChildItem $UserAssistKey) {
        $count = Get-Item -LiteralPath (Join-Path $group.PSPath 'Count') -ErrorAction SilentlyContinue
        if (-not $count) { continue }
        foreach ($name in $count.GetValueNames()) {
            $data = $count.GetValue($name)
            if ($data -isnot [byte[]] -or $data.Length -lt 68) { continue }
            $time = [BitConverter]::ToInt64($data, 60)
            if ($time -le 0) { continue }
            $plain = -join ($name.ToCharArray() | ForEach-Object {
                $n = [int]$_
                if ($n -ge 65 -and $n -le 90) { [char](($n - 65 + 13) % 26 + 65) }
                elseif ($n -ge 97 -and $n -le 122) { [char](($n - 97 + 13) % 26 + 97) }
                else { [char]$n }
            })
            foreach ($g in $folders.Keys) { if ($plain.StartsWith($g) -and $folders[$g]) { $plain = $folders[$g] + $plain.Substring($g.Length) } }
            [pscustomobject]@{ Path = $plain; When = [datetime]::FromFileTimeUtc($time) }
        }
    }
}
$launches = @(try { Get-LaunchRecord } catch { $notRead.Add("Launch records: $($_.Exception.Message)") })

function Get-LastLaunch([string]$Prefix) {
    $hit = @($launches | Where-Object { $_.Path.StartsWith($Prefix, [StringComparison]::OrdinalIgnoreCase) } | Sort-Object When -Descending)
    if ($hit) { $hit[0].When.ToString('yyyy-MM-dd') } else { '' }
}

$apps = @(foreach ($root in $UninstallKey) {
    if (-not (Test-Path $root)) { continue }
    try { $keys = @(Get-ChildItem $root) } catch { $notRead.Add("$root : $($_.Exception.Message)"); continue }
    foreach ($k in $keys) {
        $name = [string]$k.GetValue('DisplayName')
        if (-not $name -or $k.GetValue('SystemComponent') -eq 1 -or $k.GetValue('ParentKeyName')) { continue }
        $date = [string]$k.GetValue('InstallDate')
        if ($date -match '^(\d{4})(\d{2})(\d{2})$') { $date = "$($Matches[1])-$($Matches[2])-$($Matches[3])" } else { $date = '' }
        $kb = $k.GetValue('EstimatedSize')
        $where = ([string]$k.GetValue('InstallLocation')).Trim('"').TrimEnd('\')
        [pscustomobject]@{ Name = $name; Version = [string]$k.GetValue('DisplayVersion'); Publisher = [string]$k.GetValue('Publisher')
            SizeMB = $(if ($kb) { [math]::Round([double]$kb / 1024, 1) } else { '' })
            Installed = $date; LastLaunched = ''; Kind = 'Desktop'; Location = $where
            Uninstall = [string]$k.GetValue('UninstallString') }
    }
})
# A launch is credited only when the folder belongs to one app. Vendors often report a shared folder
# (or a drive), which would hand one program's date to all of them.
$places = @($apps | Where-Object Location | ForEach-Object { "$($_.Location)\" })
foreach ($a in $apps) {
    if (-not $a.Location -or $a.Location -match '^[A-Za-z]:(\\Program Files( \(x86\))?|\\Windows)?$') { continue }
    $mine = "$($a.Location)\"
    if (@($places | Where-Object { $_.StartsWith($mine, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 1) { continue }
    $a.LastLaunched = Get-LastLaunch $mine
}
if (-not $NoStoreApps) {
    try {
        $apps += @(Get-AppxPackage | Where-Object { -not $_.IsFramework -and -not $_.IsResourcePackage -and $_.SignatureKind -ne 'System' } | ForEach-Object {
            [pscustomobject]@{ Name = $_.Name; Version = [string]$_.Version; Publisher = ($_.Publisher -replace '^CN=([^,]+).*', '$1')
                SizeMB = ''; Installed = ''; LastLaunched = (Get-LastLaunch "$($_.PackageFamilyName)!"); Kind = 'Store'
                Location = $_.InstallLocation; Uninstall = 'Settings > Apps' }
        })
    } catch { $notRead.Add("Store apps: $($_.Exception.Message)") }
}
$apps = @($apps | Sort-Object Name, Version, Location -Unique)

$startup = @(
    foreach ($key in $RunKey) {
        if (-not (Test-Path $key)) { continue }
        $k = Get-Item $key
        foreach ($name in $k.GetValueNames()) {
            $command = [string]$k.GetValue($name)
            [pscustomobject]@{ Name = $name; From = $key; Command = $command; TargetMissing = (Test-Missing (Get-ProgramPath $command)) }
        }
    }
    foreach ($folder in $StartupFolder) {
        if (-not $folder -or -not (Test-Path -LiteralPath $folder)) { continue }
        foreach ($f in Get-ChildItem -LiteralPath $folder -File | Where-Object Name -ne 'desktop.ini') {
            $target = if ($f.Extension -eq '.lnk') { $shell.CreateShortcut($f.FullName).TargetPath } else { $f.FullName }
            [pscustomobject]@{ Name = $f.Name; From = $folder; Command = $target; TargetMissing = (Test-Missing $target) }
        }
    }
)

$desktop = @(foreach ($folder in $DesktopFolder) {
    if (-not $folder -or -not (Test-Path -LiteralPath $folder)) { continue }
    foreach ($f in Get-ChildItem -LiteralPath $folder | Where-Object Name -ne 'desktop.ini') {
        $target = ''
        if ($f.Extension -eq '.lnk') { $target = $shell.CreateShortcut($f.FullName).TargetPath }
        [pscustomobject]@{ Name = $f.Name; Kind = $(if ($f.PSIsContainer) { 'Folder' } elseif ($f.Extension -in '.lnk', '.url') { 'Shortcut' } else { 'File' })
            Bytes = $(if ($f.PSIsContainer) { '' } else { $f.Length }); Changed = $f.LastWriteTime.ToString('yyyy-MM-dd')
            Target = $target; TargetMissing = $(if ($target) { Test-Missing $target } else { '' }); Folder = $folder }
    }
})

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
function Save-Csv($Rows, [string]$Name, [string[]]$Columns) {
    $path = Join-Path $OutDir $Name
    if ($Rows.Count) { $Rows | Export-Csv -LiteralPath $path -NoTypeInformation -Encoding UTF8 -WarningAction SilentlyContinue }
    else { Set-Content -LiteralPath $path -Value (($Columns | ForEach-Object { "`"$_`"" }) -join ',') -Encoding UTF8 }
}
Save-Csv $apps 'apps.csv' 'Name', 'Version', 'Publisher', 'SizeMB', 'Installed', 'LastLaunched', 'Kind', 'Location', 'Uninstall'
Save-Csv $startup 'startup.csv' 'Name', 'From', 'Command', 'TargetMissing'
Save-Csv $desktop 'desktop.csv' 'Name', 'Kind', 'Bytes', 'Changed', 'Target', 'TargetMissing', 'Folder'

function ConvertTo-Cell($Value) { ([string]$Value) -replace '\|', '/' -replace '\r?\n', ' ' }
$md = @(
    '# Apps on this computer', ''
    "Made $(Get-Date -Format 'yyyy-MM-dd HH:mm'). Nothing was changed or uninstalled."
    'A blank "Last launched" means Windows has no record for this user, not that the app is unused. A blank size means the app did not report one.'
    'Windows does not record every way of starting a program, so a date can be older than the real last use.', ''
    "## Apps ($($apps.Count)), largest first", ''
    '| App | Publisher | Size MB | Installed | Last launched | Kind |', '|---|---|---|---|---|---|'
    $apps | Sort-Object @{ e = { if ($_.SizeMB -eq '') { -1 } else { [double]$_.SizeMB } }; Descending = $true }, Name | ForEach-Object {
        "| $(ConvertTo-Cell $_.Name) | $(ConvertTo-Cell $_.Publisher) | $($_.SizeMB) | $($_.Installed) | $($_.LastLaunched) | $($_.Kind) |" }
    '', "## Starts with Windows ($($startup.Count))", ''
    'Run keys and Startup folders only; services and scheduled tasks are not listed.', ''
    $startup | ForEach-Object { "- $(ConvertTo-Cell $_.Name)$(if ($_.TargetMissing -eq $true) { ' (program is missing)' })" }
    '', "## Desktop ($($desktop.Count) items)", ''
    "Shortcuts that point at nothing: $(@($desktop | Where-Object { $_.TargetMissing -eq $true }).Count)"
    $desktop | Where-Object { $_.TargetMissing -eq $true } | ForEach-Object { "- $(ConvertTo-Cell $_.Name)" }
    if ($notRead.Count) { '', '## Not read', ''; $notRead | ForEach-Object { "- $(ConvertTo-Cell $_)" } }
)
Set-Content -LiteralPath (Join-Path $OutDir 'apps.md') -Value $md -Encoding UTF8
Write-Host "$($apps.Count) apps, $($startup.Count) startup entries, $($desktop.Count) desktop items. Reports are in $OutDir"
