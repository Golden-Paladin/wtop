; Inno Setup script for wtop. Build it with ..\installer.cmd, which passes AppVersion.
; Installs for the current user only (no admin prompt) into %LOCALAPPDATA%\Programs\wtop.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{8D3A8AE2-51A7-495F-B0E8-82621F02BAB5}
AppName=wtop
AppVersion={#AppVersion}
AppVerName=wtop {#AppVersion}
AppPublisher=wtop
AppComments=A btop-style resource monitor for Windows
VersionInfoVersion={#AppVersion}
VersionInfoDescription=wtop setup
DefaultDirName={autopf}\wtop
DefaultGroupName=wtop
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesEnvironment=yes
CloseApplications=yes
WizardStyle=modern
SetupIconFile=..\..\assets\wtop.ico
UninstallDisplayIcon={app}\wtop.exe
UninstallDisplayName=wtop
OutputDir=..\dist
OutputBaseFilename=wtop-setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: "addtopath"; Description: "Add wtop to PATH, so typing wtop launches the app from anywhere"
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\dist\wtop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\wtop.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\wtop"; Filename: "{app}\wtop.exe"; WorkingDir: "{%USERPROFILE}"; Comment: "Resource monitor"
Name: "{autodesktop}\wtop"; Filename: "{app}\wtop.exe"; WorkingDir: "{%USERPROFILE}"; Comment: "Resource monitor"; Tasks: desktopicon

[Run]
Filename: "{app}\wtop.exe"; Description: "Start wtop now"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\Microsoft\Windows Terminal\Fragments\wtop"

[Code]
const
  EnvKey = 'Environment';

function FragmentDir: string;
begin
  Result := ExpandConstant('{localappdata}\Microsoft\Windows Terminal\Fragments\wtop');
end;

{ Adds Dir to the user PATH unless it is already there. }
procedure AddToPath(const Dir: string);
var
  Paths: string;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Paths) then
    Paths := '';
  if Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';') > 0 then
    exit;
  if Paths = '' then
    Paths := Dir
  else if Paths[Length(Paths)] = ';' then
    Paths := Paths + Dir + ';'
  else
    Paths := Paths + ';' + Dir;
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Paths);
end;

{ Removes Dir from the user PATH if it is there, undoing AddToPath exactly. }
procedure RemoveFromPath(const Dir: string);
var
  Paths: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Paths) then
    exit;
  { P is where the entry starts in Paths (the leading ';' added for matching cancels out). }
  P := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';');
  if P = 0 then
    exit;
  if P + Length(Dir) <= Length(Paths) then
    Delete(Paths, P, Length(Dir) + 1)      { entry and the ';' after it }
  else if P > 1 then
    Delete(Paths, P - 1, Length(Dir) + 1)  { last entry: the ';' before it and the entry }
  else
    Paths := '';
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Paths);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if WizardIsTaskSelected('addtopath') then
      AddToPath(ExpandConstant('{app}'))
    else
      RemoveFromPath(ExpandConstant('{app}'));
    DelTree(FragmentDir, True, True, True);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath(ExpandConstant('{app}'));
end;
