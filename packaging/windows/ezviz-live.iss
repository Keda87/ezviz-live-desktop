; Compiled by build-installer.ps1, which passes AppVersion and StageDir.
[Setup]
; Never change AppId: upgrades and the uninstaller find the app by it.
AppId={{5B98D1B8-FA8B-4F6E-A021-EF44DF3C37CF}
AppName=EZVIZ Live
AppVersion={#AppVersion}
AppPublisher=Keda87
AppPublisherURL=https://github.com/Keda87/ezviz-live-desktop
DefaultDirName={autopf}\EZVIZ Live
DisableProgramGroupPage=yes
; Installs for the current user, so no administrator rights are needed.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=ezviz-live.ico
UninstallDisplayIcon={app}\ezviz-live.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename=EZVIZ-Live-{#AppVersion}-x64-setup

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
Source: "icon.png"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
; The sender of notifications, see src/notify.rs.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Keda87.EzvizLive"; ValueType: string; ValueName: "DisplayName"; ValueData: "EZVIZ Live"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Keda87.EzvizLive"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\icon.png"

[Icons]
Name: "{autoprograms}\EZVIZ Live"; Filename: "{app}\ezviz-live.exe"
Name: "{autodesktop}\EZVIZ Live"; Filename: "{app}\ezviz-live.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ezviz-live.exe"; Description: "{cm:LaunchProgram,EZVIZ Live}"; Flags: nowait postinstall skipifsilent
