; The Windows installer, and the updater: Jirst runs it with /SILENT /UPDATE=1.
; ISCC /DVersion=0.2.0 /DProgram=C:\path\jirst.exe packaging\jirst.iss
[Setup]
; Never change it: Windows knows by this that it is the same program.
AppId={{6B0B0A6E-6C0E-4E0F-9C55-3D3D7C2F6A11}
AppName=Jirst
AppVersion={#Version}
AppPublisher=Jirst
AppPublisherURL=https://github.com/JorrinKievit/jirst
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\Jirst
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\crates\app\assets\logo.ico
UninstallDisplayIcon={app}\jirst.exe
OutputDir=..\dist
OutputBaseFilename=Jirst-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; It waits for Jirst below. Closing it would cut off an edit that is on its way.
CloseApplications=no

[Tasks]
Name: desktop; Description: "Put Jirst on the desktop"; Flags: unchecked

[Files]
Source: "{#Program}"; DestDir: "{app}"; DestName: "jirst.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Jirst"; Filename: "{app}\jirst.exe"
Name: "{autodesktop}\Jirst"; Filename: "{app}\jirst.exe"; Tasks: desktop

[Run]
Filename: "{app}\jirst.exe"; Description: "Start Jirst"; Flags: nowait postinstall skipifsilent
Filename: "{app}\jirst.exe"; Flags: nowait; Check: IsUpdate

[Code]
var
  IsIn: Boolean;

function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    IsIn := True;
end;

{ An update that didn't go in says nothing here. The old Jirst comes back and says it. }
procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if IsUpdate and not IsIn then
  try
    Exec(ExpandConstant('{app}\jirst.exe'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
  except
    Log('There is no Jirst to start');
  end;
end;

{ Windows doesn't let anyone write to a program that runs. }
function IsFree(const Path: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := True;
  if FileExists(Path) then
  try
    Stream := TFileStream.Create(Path, fmOpenReadWrite or fmShareExclusive);
    Stream.Free;
  except
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Tries: Integer;
begin
  Tries := 0;
  while (not IsFree(ExpandConstant('{app}\jirst.exe'))) and (Tries < 300) do
  begin
    Sleep(200);
    Tries := Tries + 1;
  end;
  if Tries = 300 then
    Result := 'Jirst is still open. Close it and try again.'
  else
    Result := '';
end;
