; The Windows installer, for Inno Setup 6. scripts/package.ps1 compiles it
; and passes Version, Source (the assembled folder), and OutputDir.
;
; It installs for the current user, so it asks for no administrator rights.

#ifndef Version
  #error Run scripts/package.ps1
#endif

[Setup]
; Names this app to Windows for updates and removal: never change it.
AppId={{8D0E5F0B-6A4E-4C57-9B1E-2F6D1B7A93C4}
AppName=Espalier
AppVersion={#Version}
AppPublisher=Abdeen Labs
AppPublisherURL=https://github.com/abdeen-labs/espalier
DefaultDirName={autopf}\Espalier
DefaultGroupName=Espalier
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile={#Source}\LICENSE.txt
SetupIconFile=..\crates\espalier-app\assets\app\espalier.ico
UninstallDisplayIcon={app}\espalier.exe
OutputDir={#OutputDir}
OutputBaseFilename=Espalier-{#Version}-setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[InstallDelete]
; The bundled git is replaced whole, so no file of an older one stays.
Type: filesandordirs; Name: "{app}\git"

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Registry]
Root: HKA; Subkey: "Software\Classes\espalier"; ValueType: string; ValueData: "URL:espalier"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\espalier"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\espalier\shell\open\command"; ValueType: string; ValueData: """{app}\espalier.exe"" ""%1"""

[Icons]
Name: "{autoprograms}\Espalier"; Filename: "{app}\espalier.exe"
Name: "{autodesktop}\Espalier"; Filename: "{app}\espalier.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\espalier.exe"; Description: "{cm:LaunchProgram,Espalier}"; Flags: nowait postinstall skipifsilent
