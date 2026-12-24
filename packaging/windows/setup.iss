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
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutDir}
OutputBaseFilename=Chez-Haruo-Setup-{#Version}
SetupIconFile=..\..\crates\hydra-gpui\resources\hydra.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName={#Name}
; the app's own look, whatever Windows' mode is; pictures: tools/setup-art.py
WizardStyle=modern dark hidebevels
WizardBackColor=#17141a
WizardImageFile=art\side-*.png
WizardImageBackColor=#17141a
WizardSmallImageFile=art\small-*.png
WizardSmallImageBackColor=none
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
; the app and its folders may already be there
DirExistsWarning=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
SetupWindowTitle=%1
WelcomeLabel1=Chez Haruo
WelcomeLabel2=All the games on your PC in one place.%n%nThis installs version {#Version}, just for you.%nNo administrator rights needed.
ClickNext=
WizardSelectDir=Where should it go?
SelectDirDesc=The suggested folder is fine for most people.
SelectDirLabel3=
SelectDirBrowseLabel=Your games stay where they are.
DiskSpaceMBLabel=Needs [mb] MB of free space.
DiskSpaceGBLabel=Needs [gb] GB of free space.
WizardPreparing=Getting ready
PreparingDesc=Checking that everything is in place.
CannotContinue=Click Back to try again, or Cancel to close the setup.
WizardInstalling=Installing
InstallingLabel=This takes a few seconds.
FinishedHeadingLabel=Ready to play
FinishedLabelNoIcons=Chez Haruo is installed.
FinishedLabel=Chez Haruo is installed. You can find it in the Start menu.
ClickFinish=
StatusExtractFiles=Copying files...
StatusCreateDirs=Making folders...
StatusSavingUninstall=Finishing...
StatusRunProgram=Finishing...
ExitSetupTitle=Chez Haruo
ExitSetupMessage=Chez Haruo isn't installed yet. Close the setup anyway?
UninstallAppFullTitle=%1
ConfirmUninstall=Remove %1 from this PC?%n%nYour games stay where they are.
WizardUninstalling=Uninstalling
UninstallStatusLabel=This takes a few seconds.
StatusUninstalling=Removing %1...
UninstalledAll=%1 is gone from this PC. Thanks for playing!

[InstallDelete]
; left by an update from inside the app
Type: files; Name: "{app}\*.hydra-old"

[Files]
; only for the setup's own windows; first, so they unpack at once
Source: "..\..\crates\hydra-gpui\assets\fonts\PixelifySans-Regular.ttf"; Flags: dontcopy
Source: "..\..\crates\hydra-gpui\assets\fonts\HankenGrotesk-Regular.ttf"; Flags: dontcopy
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Exe}"; AppUserModelID: "{#Id}.desktop"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Exe}"; AppUserModelID: "{#Id}.desktop"; Check: WantsDesktop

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
  Blocks = 24;
  { $bbggrr }
  Pink = $C0B3F4;
  Empty = $352E38;
  Page = $1A1417;
  Light = $F7F1F0;
  Soft = $BBB0B4;
  PrivateFont = $10;
  PBM_SETBARCOLOR = $409;
  PBM_SETBKCOLOR = $2001;

var
  Desktop: TNewCheckBox;
  Main: TBitmapButton;
  Bar: TBitmapImage;
  Filled: Integer;

function AddFont(Name: String; Flags: Cardinal; Reserved: Cardinal): Integer;
  external 'AddFontResourceExW@gdi32.dll stdcall setuponly';
function RemoveFont(Name: String; Flags: Cardinal; Reserved: Cardinal): Boolean;
  external 'RemoveFontResourceExW@gdi32.dll stdcall setuponly';

function SetWindowTheme(Window: HWND; Name, Parts: String): Integer;
  external 'SetWindowTheme@uxtheme.dll stdcall uninstallonly';

{ The app's fonts, for this program only. Without them Windows uses its own. }
function LoadFont(Name: String): Boolean;
begin
  Result := False;
  try
    ExtractTemporaryFile(Name);
    Result := AddFont(ExpandConstant('{tmp}\') + Name, PrivateFont, 0) > 0;
  except
    Log('no font: ' + GetExceptionMessage);
  end;
end;

{ A colour of our own; in a high-contrast theme Windows' colours stay. }
procedure Paint(Text: TNewStaticText; Color: TColor);
begin
  if IsDarkInstallMode then begin
    Text.StyleElements := Text.StyleElements - [seFont];
    Text.Font.Color := Color;
  end;
end;

{ The pixel font is only sharp at multiples of 11. }
procedure Title(Text: TNewStaticText; Height: Integer; Pixels: Boolean);
begin
  if Pixels then begin
    Text.Font.Name := 'Pixelify Sans';
    Text.Font.Style := [];
    Text.Font.Height := -11 * ((ScaleY(Height) + 5) div 11);
  end;
  Paint(Text, Light);
end;

procedure Place(Control: TControl; Left, Top, Width, Height: Integer);
begin
  Control.SetBounds(Left, ScaleY(Top), Width, ScaleY(Height));
end;

procedure DrawBar(Count: Integer);
var
  I, Step, Gap: Integer;
  Block: TRect;
begin
  Filled := Count;
  Gap := ScaleX(3);
  Step := (Bar.Width + Gap) div Blocks;
  Bar.Bitmap.Canvas.Brush.Color := Page;
  Block.Left := 0;
  Block.Top := 0;
  Block.Right := Bar.Width;
  Block.Bottom := Bar.Height;
  Bar.Bitmap.Canvas.FillRect(Block);
  for I := 0 to Blocks - 1 do begin
    if I < Count then
      Bar.Bitmap.Canvas.Brush.Color := Pink
    else
      Bar.Bitmap.Canvas.Brush.Color := Empty;
    Block.Left := I * Step;
    Block.Right := Block.Left + Step - Gap;
    Bar.Bitmap.Canvas.FillRect(Block);
  end;
  Bar.Invalidate;
end;

procedure CurInstallProgressChanged(Done, All: Integer);
var
  Count: Integer;
begin
  if All <= 0 then
    exit;
  { in this order: the numbers are too large to multiply first }
  Count := Done div (All div Blocks + 1) + 1;
  if Done >= All then
    Count := Blocks;
  if Count <> Filled then
    DrawBar(Count);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if (Step = ssPostInstall) and not WizardSilent then begin
    DrawBar(Blocks);
    Bar.Update;
    Sleep(250);
  end;
end;

procedure MainClick(Sender: TObject);
begin
  if WizardForm.NextButton.Visible and WizardForm.NextButton.Enabled then
    WizardForm.NextButton.OnClick(WizardForm.NextButton);
end;

{ The pink button lies over Windows' own, which still does the work and
  answers Enter. }
procedure DrawMain();
var
  Next: TNewButton;
  Area: TRect;
  Text: String;
  Corner: Integer;
begin
  Next := WizardForm.NextButton;
  Main.Visible := Next.Visible and Next.Enabled;
  { it keeps two pixels around its picture for the focus frame }
  Main.SetBounds(Next.Left - 2, Next.Top - 2, Next.Width + 4, Next.Height + 4);
  Text := Next.Caption;
  StringChangeEx(Text, '&', '', True);
  Main.Caption := Text;
  Main.Bitmap.Width := Next.Width;
  Main.Bitmap.Height := Next.Height;
  Corner := ScaleX(2);
  Main.Bitmap.Canvas.Brush.Color := Page;
  Area.Left := 0;
  Area.Top := 0;
  Area.Right := Next.Width;
  Area.Bottom := Next.Height;
  Main.Bitmap.Canvas.FillRect(Area);
  Main.Bitmap.Canvas.Brush.Color := Pink;
  Area.Left := Corner;
  Area.Right := Next.Width - Corner;
  Main.Bitmap.Canvas.FillRect(Area);
  Area.Left := 0;
  Area.Right := Next.Width;
  Area.Top := Corner;
  Area.Bottom := Next.Height - Corner;
  Main.Bitmap.Canvas.FillRect(Area);
  Main.Bitmap.Canvas.Font.Name := WizardForm.Font.Name;
  Main.Bitmap.Canvas.Font.Height := WizardForm.Font.Height;
  Main.Bitmap.Canvas.Font.Color := Page;
  Main.Bitmap.Canvas.TextOut((Next.Width - Main.Bitmap.Canvas.TextWidth(Text)) div 2,
                             (Next.Height - Main.Bitmap.Canvas.TextHeight(Text)) div 2, Text);
  Main.Invalidate;
end;

procedure InitializeWizard();
var
  Left, Width: Integer;
  Pixels: Boolean;
begin
  if LoadFont('HankenGrotesk-Regular.ttf') then
    WizardForm.Font.Name := 'Hanken Grotesk';
  Pixels := LoadFont('PixelifySans-Regular.ttf');
  Title(WizardForm.WelcomeLabel1, 44, Pixels);
  Title(WizardForm.FinishedHeadingLabel, 33, Pixels);
  Title(WizardForm.PageNameLabel, 33, Pixels);
  Paint(WizardForm.WelcomeLabel2, Soft);
  Paint(WizardForm.FinishedLabel, Soft);
  Paint(WizardForm.PageDescriptionLabel, Soft);
  Paint(WizardForm.SelectDirBrowseLabel, Soft);
  Paint(WizardForm.DiskSpaceLabel, Soft);
  Paint(WizardForm.StatusLabel, Soft);

  { every page has the picture on the left and its text in the same place }
  Left := WizardForm.WelcomeLabel1.Left;
  Width := WizardForm.InnerPage.Width - Left - ScaleX(24);
  Place(WizardForm.WelcomeLabel1, Left, 84, Width, 58);
  Place(WizardForm.WelcomeLabel2, Left, 146, Width, 120);
  Place(WizardForm.FinishedHeadingLabel, Left, 92, Width, 48);
  Place(WizardForm.FinishedLabel, Left, 146, Width, 40);
  if WizardForm.PrevAppDir <> '' then
    WizardForm.WelcomeLabel2.Caption :=
      'Chez Haruo is already on this PC.' + #13#10#13#10 +
      'This installs version {#Version} over it.' + #13#10 + 'Your library and settings stay as they are.';

  WizardForm.MainPanel.Align := alNone;
  Place(WizardForm.MainPanel, Left, 0, Width, 172);
  Place(WizardForm.PageNameLabel, 0, 92, Width, 48);
  Place(WizardForm.PageDescriptionLabel, 0, 146, Width, 20);
  WizardForm.WizardSmallBitmapImage.Visible := False;
  WizardForm.InnerNotebook.SetBounds(Left, ScaleY(172), Width, WizardForm.InnerPage.Height - ScaleY(172));

  WizardForm.SelectDirBitmapImage.Visible := False;
  WizardForm.SelectDirLabel.Visible := False;
  Place(WizardForm.DirEdit, 0, 8, Width - WizardForm.DirBrowseButton.Width - ScaleX(8), 23);
  WizardForm.DirBrowseButton.Left := Width - WizardForm.DirBrowseButton.Width;
  WizardForm.DirBrowseButton.Top := WizardForm.DirEdit.Top + (WizardForm.DirEdit.Height - WizardForm.DirBrowseButton.Height) div 2;
  Place(WizardForm.SelectDirBrowseLabel, 0, 42, Width, 18);
  Place(WizardForm.DiskSpaceLabel, 0, 62, Width, 18);

  Desktop := TNewCheckBox.Create(WizardForm);
  Desktop.Parent := WizardForm.SelectDirPage;
  Desktop.Caption := 'Put a shortcut on the desktop';
  Place(Desktop, 0, 100, Width, 20);
  Desktop.Checked := FileExists(ExpandConstant('{autodesktop}\{#Name}.lnk'));

  Place(WizardForm.StatusLabel, 0, 38, Width, 18);
  WizardForm.FilenameLabel.Visible := False;
  { blocks, like the app's own bars, in place of Windows' green one }
  WizardForm.ProgressGauge.Visible := False;
  Bar := TBitmapImage.Create(WizardForm);
  Bar.Parent := WizardForm.InstallingPage;
  Place(Bar, 0, 10, Width, 18);
  Bar.Bitmap.Width := Bar.Width;
  Bar.Bitmap.Height := Bar.Height;
  DrawBar(0);

  if IsDarkInstallMode then begin
    Main := TBitmapButton.Create(WizardForm);
    Main.Parent := WizardForm.NextButton.Parent;
    Main.BackColor := Page;
    Main.Cursor := crHand;
    Main.OnClick := @MainClick;
    Main.TabOrder := WizardForm.NextButton.TabOrder;
    WizardForm.NextButton.TabStop := False;
  end;
end;

procedure CurPageChanged(Page: Integer);
begin
  { there is one picture; it moves to the page on show }
  if Page = wpWelcome then
    WizardForm.WizardBitmapImage.Parent := WizardForm.WelcomePage
  else
    WizardForm.WizardBitmapImage.Parent := WizardForm.InnerPage;
  if (Page = wpSelectDir) or ((Page = wpWelcome) and (WizardForm.PrevAppDir <> '')) then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
  { only now: Setup sizes the text and moves the list just before. After a
    problem the text is longer, and stays as Setup placed it. }
  if (Page = wpFinished) and WizardForm.RunList.Visible then begin
    WizardForm.FinishedLabel.Height := ScaleY(30);
    Place(WizardForm.RunList, WizardForm.FinishedLabel.Left - ScaleX(4), 184, WizardForm.FinishedLabel.Width, 60);
  end;
  if Main <> nil then begin
    DrawMain;
    Main.BringToFront;
    if Main.Visible then
      WizardForm.ActiveControl := WizardForm.NextButton;
  end;
end;

function WantsDesktop(): Boolean;
begin
  Result := Desktop.Checked;
end;

procedure DeinitializeSetup();
begin
  try
    RemoveFont(ExpandConstant('{tmp}\PixelifySans-Regular.ttf'), PrivateFont, 0);
    RemoveFont(ExpandConstant('{tmp}\HankenGrotesk-Regular.ttf'), PrivateFont, 0);
  except
  end;
end;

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

{ A small window: there is only a line and a bar to show. }
procedure InitializeUninstallProgressForm();
var
  Form: TUninstallProgressForm;
  Left, Width: Integer;
begin
  Form := UninstallProgressForm;
  Left := ScaleX(28);
  Form.ClientHeight := ScaleY(170);
  Form.ClientWidth := ScaleX(440);
  Width := Form.ClientWidth - 2 * Left;
  Form.CancelButton.Visible := False;
  Form.OuterNotebook.SetBounds(0, 0, Form.ClientWidth, Form.ClientHeight);
  Form.MainPanel.Align := alNone;
  Place(Form.MainPanel, 0, 0, Form.ClientWidth, 84);
  Place(Form.PageNameLabel, Left, 24, Width - ScaleX(70), 30);
  Form.PageNameLabel.Font.Style := [];
  Form.PageNameLabel.Font.Height := -ScaleY(21);
  Paint(Form.PageNameLabel, Light);
  Place(Form.PageDescriptionLabel, Left, 56, Width - ScaleX(70), 20);
  Paint(Form.PageDescriptionLabel, Soft);
  Form.WizardSmallBitmapImage.Left := Form.ClientWidth - Left - Form.WizardSmallBitmapImage.Width;
  Form.WizardSmallBitmapImage.Top := ScaleY(18);
  Form.InnerNotebook.SetBounds(Left, ScaleY(84), Width, Form.ClientHeight - ScaleY(84));
  Form.StatusLabel.Visible := False;
  Place(Form.ProgressBar, 0, 16, Width, 18);
  if IsDarkInstallMode then begin
    { without its theme Windows' bar takes a colour }
    Form.ProgressBar.StyleElements := [];
    SetWindowTheme(Form.ProgressBar.Handle, ' ', ' ');
    SendMessage(Form.ProgressBar.Handle, PBM_SETBARCOLOR, 0, Pink);
    SendMessage(Form.ProgressBar.Handle, PBM_SETBKCOLOR, 0, Empty);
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
