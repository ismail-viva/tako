; Tako's Windows installer, for your own user (no administrator needed). Built by
; `cargo xtask dist`, which gives Version, Tree (the folder with the programs) and Out.

[Setup]
AppId={{6F0E9D6B-5C0F-4F0B-9B53-0C1B7E3B5A17}
AppName=Tako
AppVersion={#Version}
AppPublisher=Tako
AppPublisherURL=https://github.com/ismail-viva/tako
DefaultDirName={localappdata}\Programs\Tako
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#Out}
OutputBaseFilename=Tako-{#Version}-setup
SetupIconFile=..\icons\tako.ico
UninstallDisplayIcon={app}\tako-app.exe
UninstallDisplayName=Tako
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
CloseApplications=yes

[Files]
Source: "{#Tree}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Tako"; Filename: "{app}\tako-app.exe"; AppUserModelID: "dev.tako.app"

[Registry]
; Tako writes these itself (tako:// links, open at login); removed with it.
Root: HKCU; Subkey: "Software\Classes\tako"; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Tako"; ValueType: none; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\tako-app.exe"; Description: "Open Tako"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\tako.exe"; Parameters: "daemon stop"; Flags: runhidden; RunOnceId: "StopTakod"

[Code]
// takod keeps running when the window is closed, and Windows can't replace a running program.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  if FileExists(ExpandConstant('{app}\tako.exe')) then
    Exec(ExpandConstant('{app}\tako.exe'), 'daemon stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
