; The setup program for Windows (Inno Setup 7). package-windows.ps1 -Setup
; runs it, with Version, Source (the packaged app folder) and OutDir.
;
; It installs for the person who runs it, without administrator rights, so
; the app can update itself. Uninstalling never touches a game, and keeps the
; library and settings unless asked to delete them.

#define Name "Chez Haruo"
#define Id "chezharuo"
#define Exe "Chez Haruo.exe"

[Setup]
; also in services/app_update.rs. Never change it: it is how a newer setup
; finds the installed app.
AppId={{7B0C2F5E-3D1A-4C86-9E47-51A8D0C6B2F9}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=Haruo
VersionInfoVersion={#Version}
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutDir}
OutputBaseFilename=Chez-Haruo-Setup-{#Version}
SetupIconFile=..\..\crates\hydra-gpui\resources\hydra.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName={#Name}
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
; the app and its folders may already be there
DirExistsWarning=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
WelcomeLabel2=This installs [name/ver] on your computer.%n%nIt is only installed for you, and needs no administrator rights.

[Tasks]
Name: "desktop"; Description: "Put a shortcut on the desktop"; Flags: unchecked

[InstallDelete]
; left by an update from inside the app
Type: files; Name: "{app}\*.hydra-old"

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Exe}"; AppUserModelID: "{#Id}.desktop"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Exe}"; AppUserModelID: "{#Id}.desktop"; Tasks: desktop

[Run]
Filename: "{app}\{#Exe}"; Description: "Open {#Name}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; files a newer version brought, which this setup didn't install
Type: files; Name: "{app}\*.hydra-old"
Type: files; Name: "{app}\avcodec-*.dll"
Type: files; Name: "{app}\avdevice-*.dll"
Type: files; Name: "{app}\avfilter-*.dll"
Type: files; Name: "{app}\avformat-*.dll"
Type: files; Name: "{app}\avutil-*.dll"
Type: files; Name: "{app}\swresample-*.dll"
Type: files; Name: "{app}\swscale-*.dll"
Type: files; Name: "{app}\licenses\*"
Type: dirifempty; Name: "{app}\licenses"
Type: dirifempty; Name: "{app}"

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  LinkKey = 'Software\Classes\{#Id}';

{ The open app saves its work and quits. True when it isn't open any more. }
function CloseApp(): Boolean;
var
  Code: Integer;
  Exe: String;
begin
  Exe := ExpandConstant('{app}\{#Exe}');
  Result := not FileExists(Exe);
  if not Result then
    Result := Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
end;

{ Something else is in the folder: the app gets one of its own, so that
  uninstalling can't mix them up. }
function Taken(Folder: String): Boolean;
var
  Found: TFindRec;
begin
  Result := False;
  if FileExists(AddBackslash(Folder) + '{#Exe}') then
    exit;
  if FindFirst(AddBackslash(Folder) + '*', Found) then
  try
    repeat
      if (Found.Name <> '.') and (Found.Name <> '..') then
        Result := True;
    until Result or not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

function TakenText(): String;
begin
  Result := 'This folder already has other files in it. Choose an empty folder for {#Name}.';
end;

function NextButtonClick(Page: Integer): Boolean;
begin
  Result := True;
  if (Page = wpSelectDir) and Taken(WizardDirValue) then begin
    MsgBox(TakenText, mbError, MB_OK);
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if Taken(ExpandConstant('{app}')) then
    Result := TakenText
  else if not CloseApp then
    Result := '{#Name} is still open. Close it, then try again.';
end;

function InitializeUninstall(): Boolean;
begin
  Result := CloseApp;
  if not Result then
    SuppressibleMsgBox('{#Name} is still open. Close it, then uninstall again.', mbError, MB_OK, IDOK);
end;

{ What the app itself registered, only where it points to this copy. }
procedure Unregister();
var
  Value, Exe: String;
begin
  Exe := Lowercase(ExpandConstant('{app}\{#Exe}'));
  if RegQueryStringValue(HKCU, RunKey, '{#Name}', Value) and (Pos(Exe, Lowercase(Value)) > 0) then
    RegDeleteValue(HKCU, RunKey, '{#Name}');
  if RegQueryStringValue(HKCU, LinkKey + '\shell\open\command', '', Value) and (Pos(Exe, Lowercase(Value)) > 0) then begin
    RegDeleteKeyIncludingSubkeys(HKCU, LinkKey);
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\AppUserModelId\{#Id}.desktop');
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  if Step = usUninstall then
    Unregister;
  if Step = usPostUninstall then begin
    Data := ExpandConstant('{userappdata}\{#Id}');
    { kept when nobody is asked }
    if DirExists(Data) and not UninstallSilent and
       (MsgBox('Delete your library list, play time and settings too?' + #13#10#13#10 +
               'Your games stay on this PC either way.',
               mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
      DelTree(Data, True, True, True);
  end;
end;
