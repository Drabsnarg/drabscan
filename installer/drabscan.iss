; The Windows installer. Build it with scripts\build-installer.ps1, which passes
; AppVersion, Notices and IconFile.
#ifdef TestBuild
  #define Name "drabscan test"
  #define Id "{{6B0E2C1D-7A5F-4F0B-9C3E-0D9A51C7B402}"
#else
  #define Name "drabscan"
  #define Id "{{B4A1F7E2-3C88-4E6A-9D21-5F0C8E7A1B36}"
#endif

[Setup]
AppId={#Id}
AppName={#Name}
AppVersion={#AppVersion}
AppPublisher=Drabsnarg
AppSupportURL=https://github.com/Drabsnarg/drabscan
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
; Installs for the person running it, with no administrator prompt. "All users" can be chosen.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\drabscan-window.exe
; Running a newer setup upgrades in place: same folder, same entry, saved scans kept.
; An open drabscan is closed for it.
UsePreviousAppDir=yes
CloseApplications=force
RestartApplications=no
WizardStyle=modern
OutputBaseFilename=drabscan-setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Put a shortcut on the desktop"; Flags: unchecked

[Files]
Source: "..\target\release\drabscan-window.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\drabscan.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Notices}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\drabscan-window.exe"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\drabscan-window.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\drabscan-window.exe"; Description: "Open {#Name}"; Flags: nowait postinstall skipifsilent

[Code]
// Nobody needs to agree to the licence again to update.
function ShouldSkipPage(PageID: Integer): Boolean;
var
  Key: String;
begin
  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\' + ExpandConstant('{#Id}') + '_is1';
  Result := (PageID = wpLicense) and (RegKeyExists(HKCU, Key) or RegKeyExists(HKLM, Key));
end;

// The saved scans and the log stay unless the person says to delete them.
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  Data := ExpandConstant('{localappdata}\drabscan');
  if (Step = usPostUninstall) and DirExists(Data) then
    if SuppressibleMsgBox('Also delete the saved scans and the log in ' + Data + '?' + #13#10 +
        'Your own files are not affected either way.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
      DelTree(Data, True, True, True);
end;
