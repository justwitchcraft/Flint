; The installer for Windows. It is for one user and needs no administrator.
; build.ps1 says which version, which processor and where the files are.

#if Arch == "arm64"
  #define Allowed "arm64"
#else
  #define Allowed "x64compatible"
#endif

[Setup]
AppId={{B0A4C5B5-6C0B-4C53-9E0E-3C0F3E1C7F11}
AppName=Flint
AppVersion={#Version}
AppVerName=Flint {#Version}
AppPublisher=Flint
AppPublisherURL=https://github.com/justwitchcraft/Flint
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Flint
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
MinVersion=10.0
OutputBaseFilename=Flint-{#Version}-windows-{#Arch}-setup
SetupIconFile=..\..\assets\flint.ico
UninstallDisplayIcon={app}\flint.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ChangesAssociations=yes
ChangesEnvironment=yes
CloseApplications=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
Name: "path"; Description: "Use the command ""flint"" in terminals"

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Flint"; Filename: "{app}\flint.exe"
Name: "{autodesktop}\Flint"; Filename: "{app}\flint.exe"; Tasks: desktopicon

[Registry]
; Flint is offered for Markdown files, but does not take them from another program.
Root: HKA; Subkey: "Software\Classes\Flint.Note"; ValueType: string; ValueData: "Markdown note"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Flint.Note\DefaultIcon"; ValueType: string; ValueData: "{app}\flint.exe,0"
Root: HKA; Subkey: "Software\Classes\Flint.Note\shell\open\command"; ValueType: string; ValueData: """{app}\flint.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "Flint.Note"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: path; Check: NotInPath

[Run]
Filename: "{app}\flint.exe"; Description: "{cm:LaunchProgram,Flint}"; Flags: nowait postinstall skipifsilent

[Code]
function NotInPath: Boolean;
var
  Path: String;
begin
  Result := not RegQueryStringValue(HKCU, 'Environment', 'Path', Path)
    or (Pos(';' + Lowercase(ExpandConstant('{app}')) + ';', ';' + Lowercase(Path) + ';') = 0);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Path, Own: String;
  At: Integer;
begin
  if (Step <> usPostUninstall) or not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then
    exit;
  Own := ';' + ExpandConstant('{app}');
  At := Pos(Lowercase(Own) + ';', Lowercase(Path) + ';');
  if At > 0 then
  begin
    Delete(Path, At, Length(Own));
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path);
  end;
end;
