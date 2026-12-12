; Windows installer, built with Inno Setup 6:
;
;   ISCC /DVersion=0.5.0 /DPrograms=C:\path\to\target\release installer\pellicula.iss
;
; Installs for the current user only, so it needs no administrator rights,
; and puts the folder on that user's PATH. Uninstalling undoes both.

#ifndef Version
  #error Give the version with /DVersion=...
#endif
#ifndef Programs
  #error Give the folder of the built programs with /DPrograms=...
#endif

[Setup]
AppId={{F0E42ABD-0C36-4592-B6A2-4BF2F9495A44}
AppName=Pellicula
AppVersion={#Version}
AppPublisher=nhaajtt
AppPublisherURL=https://github.com/nhaajtt/pellicula
DefaultDirName={autopf}\Pellicula
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesEnvironment=yes
UninstallDisplayIcon={app}\pellicula-gui.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Messages]
FinishedLabel=Pellicula is installed.%n%nIn a terminal: open a new window and type pellicula.%nAs an app: start Pellicula from the Start menu, or type pellicula -i.
FinishedLabelNoIcons=Pellicula is installed.%n%nOpen a new terminal window and type pellicula, or pellicula -i for the app.

[Files]
Source: "{#Programs}\pellicula.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\pellicula-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Pellicula"; Filename: "{app}\pellicula-gui.exe"

; Offered on the last page, only for what is missing. winget shows what it
; does in its own window and checks the hash of what it downloads.
[Run]
Filename: "{code:Winget}"; Parameters: "install --exact --id Gyan.FFmpeg --source winget"; Description: "Install FFmpeg with winget (Pellicula needs it)"; Flags: postinstall skipifsilent; Check: CanAdd('ffmpeg.exe')
Filename: "{code:Winget}"; Parameters: "install --exact --id yt-dlp.yt-dlp --source winget"; Description: "Install yt-dlp with winget (to download from video hosts)"; Flags: postinstall skipifsilent; Check: CanAdd('yt-dlp.exe')

[Code]
function Winget(Param: string): string;
begin
  Result := ExpandConstant('{localappdata}\Microsoft\WindowsApps\winget.exe');
end;

function CanAdd(Tool: string): Boolean;
begin
  Result := (FileSearch(Tool, GetEnv('PATH')) = '') and FileExists(Winget(''));
end;

function SameFolder(A, B: string): Boolean;
begin
  Result := CompareText(RemoveBackslashUnlessRoot(Trim(A)), RemoveBackslashUnlessRoot(Trim(B))) = 0;
end;

{ List without Folder. The other entries keep their order and spelling. }
function Without(List, Folder: string): string;
var
  Stop: Integer;
  Item: string;
begin
  Result := '';
  while List <> '' do begin
    Stop := Pos(';', List);
    if Stop = 0 then
      Stop := Length(List) + 1;
    Item := Copy(List, 1, Stop - 1);
    Delete(List, 1, Stop);
    if not SameFolder(Item, Folder) then
      Result := Result + Item + ';';
  end;
  if Result <> '' then
    Delete(Result, Length(Result), 1);
end;

{ Put Folder at the end of the user's PATH, or take it out. }
procedure ChangePath(Folder: string; Wanted: Boolean);
var
  Old, New: string;
begin
  Old := '';
  if RegValueExists(HKEY_CURRENT_USER, 'Environment', 'Path') then
    if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Old) then begin
      { Never replace a value that could not be read. }
      Log('PATH cannot be read and is left as it is');
      Exit;
    end;
  New := Without(Old, Folder);
  if Wanted then begin
    if New <> '' then
      New := New + ';';
    New := New + Folder;
  end;
  if New <> Old then
    if not RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', New) then
      Log('PATH cannot be written');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    ChangePath(ExpandConstant('{app}'), True);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    ChangePath(ExpandConstant('{app}'), False);
end;
