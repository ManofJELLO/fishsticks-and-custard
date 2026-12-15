; The Windows installer, made with Inno Setup 6.7 from the app folder that
; build-zip.ps1 builds. build-installer.ps1 runs this and tests the result.
;
; It installs for the person running it, into their own app-data folder: no
; administrator prompt, and fscd can still update itself there.

#ifndef Version
  #error Pass /DVersion=1.2.3
#endif
#ifndef FileVersion
  #define FileVersion Version
#endif
#ifndef AppDir
  #error Pass /DAppDir=<the folder with fscd.exe>
#endif

[Setup]
; fscd keeps the version in this AppId's registry key right after it updates
; itself (note_version in fsc-core's update.rs): don't change one alone.
AppId=FishsticksAndCustard
AppName=Fishsticks & Custard
AppVersion={#Version}
AppVerName=Fishsticks & Custard {#Version}
UninstallDisplayName=Fishsticks & Custard
AppPublisher=ManofJELLO
AppPublisherURL=https://github.com/ManofJELLO/fishsticks-and-custard
AppSupportURL=https://github.com/ManofJELLO/fishsticks-and-custard/issues
VersionInfoVersion={#FileVersion}
PrivilegesRequired=lowest
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Not asked: uninstalling removes this whole folder (see [Code]).
DefaultDirName={localappdata}\Programs\FishsticksAndCustard
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
ChangesEnvironment=yes
; [Code] asks fscd to quit first; this is for one that doesn't.
CloseApplications=force
RestartApplications=no
WizardStyle=modern dynamic
SetupIconFile=fsc.ico
WizardSmallImageFile=fsc.png
WizardImageFile=fsc-side.png
WizardImageFileDynamicDark=fsc-side-dark.png
WizardSmallImageFileDynamicDark=fsc.png
UninstallDisplayIcon={app}\fsc.ico
OutputBaseFilename=FishsticksAndCustard-{#Version}-windows-setup
Compression=lzma2/max
SolidCompression=yes

[Messages]
WizardSelectTasks=Fishsticks & Custard
SelectTasksDesc=A voice assistant in the tray, for you on this computer.
SelectTasksLabel2=Choose what Setup should do, then click Install.
FinishedLabel=Fishsticks & Custard is installed.%n%nIts icon, a police box, sits in the tray at the end of the taskbar; Windows may tuck it under the ^ arrow. Press Alt+A to type, or hold Alt+Shift+A to talk.

[Tasks]
Name: startup; Description: "Start it when I sign in (the wake phrase only works while it's running)"
Name: desktopicon; Description: "Add a desktop icon"; Flags: unchecked
Name: models; Description: "Download the speech models if they're missing (about 900 MB)"
Name: installclaude; Description: "Install Claude Code and sign in (it needs an agent, and none was found)"; Check: NoAgent
Name: claudepath; Description: "Make the claude command work in terminals (it's installed, but not on the PATH)"; Check: ClaudeOffPath
Name: fscpath; Description: "Make the fsc command work in terminals"

[InstallDelete]
; Setup run again with these unticked.
Type: files; Name: "{userstartup}\Fishsticks & Custard.lnk"; Tasks: not startup
Type: files; Name: "{userdesktop}\Fishsticks & Custard.lnk"; Tasks: not desktopicon

[Files]
; First, so they unpack quickly: these ask a running fscd to quit, before
; anything is installed.
Source: "{#AppDir}\fsc.exe"; Flags: dontcopy
Source: "{#AppDir}\vcruntime140*.dll"; Flags: dontcopy
Source: "{#AppDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "fsc.ico"; DestDir: "{app}"; Flags: ignoreversion
; What goes on the PATH: only this folder, as the app's own has Qt's DLLs,
; which other programs could pick up.
Source: "bin\fsc.cmd"; DestDir: "{app}\bin"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Fishsticks & Custard"; Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"
Name: "{userdesktop}\Fishsticks & Custard"; Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"; Tasks: desktopicon
Name: "{userstartup}\Fishsticks & Custard"; Filename: "{app}\fscd.exe"; Parameters: "--autostart"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"; Tasks: startup

[Run]
Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; Description: "Start Fishsticks && Custard"; Flags: postinstall nowait skipifsilent

[Code]
const
  EnvKey = 'Environment';
  ClaudeDir = '%USERPROFILE%\.local\bin';

var
  BusyPage: TOutputMarqueeProgressWizardPage;
  ModelsPage: TOutputProgressWizardPage;
  SkipButton: TNewButton;
  Skipped: Boolean;

{ ---- The PATH ---- }

{ A PATH entry in the form compared: expanded, lower case, no last backslash. }
function PlainDir(Dir: String): String;
begin
  Result := Lowercase(RemoveQuotes(Trim(Dir)));
  StringChangeEx(Result, '%userprofile%', Lowercase(GetEnv('USERPROFILE')), True);
  StringChangeEx(Result, '%localappdata%', Lowercase(GetEnv('LOCALAPPDATA')), True);
  StringChangeEx(Result, '%appdata%', Lowercase(GetEnv('APPDATA')), True);
  Result := RemoveBackslash(Result);
end;

{ Path without the entries that are Dir; Found says whether there were any. }
function WithoutDir(Path, Dir: String; var Found: Boolean): String;
var
  I: Integer;
  Item: String;
begin
  Result := '';
  Found := False;
  while Path <> '' do begin
    I := Pos(';', Path);
    if I = 0 then I := Length(Path) + 1;
    Item := Copy(Path, 1, I - 1);
    Delete(Path, 1, I);
    if PlainDir(Item) = PlainDir(Dir) then
      Found := True
    else if Item <> '' then begin
      if Result <> '' then Result := Result + ';';
      Result := Result + Item;
    end;
  end;
end;

{ The PATH new terminals get, from the registry: this process's may be old. }
function OnPath(Dir: String): Boolean;
var
  Path: String;
begin
  Result := False;
  if RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then WithoutDir(Path, Dir, Result);
  if not Result and RegQueryStringValue(HKLM, 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment', 'Path', Path) then
    WithoutDir(Path, Dir, Result);
end;

procedure AddToPath(Dir: String);
var
  Path: String;
begin
  if OnPath(Dir) then exit;
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then begin
    { There but unreadable: leave it alone rather than replace it. }
    if RegValueExists(HKCU, EnvKey, 'Path') then begin
      Log('The user PATH could not be read; not adding ' + Dir);
      exit;
    end;
    Path := '';
  end;
  if (Path <> '') and (Path[Length(Path)] <> ';') then Path := Path + ';';
  if not RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path + Dir) then Log('Could not add to the user PATH: ' + Dir);
end;

procedure RemoveFromPath(Dir: String);
var
  Path, Rest: String;
  Found: Boolean;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then exit;
  Rest := WithoutDir(Path, Dir, Found);
  if Found then RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Rest);
end;

{ ---- Agents ---- }

function ClaudeExe: String;
begin
  Result := GetEnv('USERPROFILE') + '\.local\bin\claude.exe';
end;

function ClaudeOffPath: Boolean;
begin
  Result := FileExists(ClaudeExe) and not OnPath(ClaudeDir);
end;

{ None of the programs fscd can talk to, where it looks for them
  (missing_dirs in fsc-app's platform.rs). }
function NoAgent: Boolean;
var
  Home, Dirs: String;
begin
  Home := GetEnv('USERPROFILE');
  Dirs := GetEnv('PATH') + ';' + Home + '\.local\bin;' + Home + '\.bun\bin;' + Home + '\.opencode\bin;' +
    Home + '\.cargo\bin;' + GetEnv('APPDATA') + '\npm';
  Result := (FileSearch('claude.exe', Dirs) = '') and (FileSearch('claude.cmd', Dirs) = '') and
    (FileSearch('codex-acp.exe', Dirs) = '') and (FileSearch('codex-acp.cmd', Dirs) = '') and
    (FileSearch('agy.exe', Dirs) = '') and (FileSearch('agy.cmd', Dirs) = '') and
    (FileSearch('opencode.exe', Dirs) = '') and (FileSearch('opencode.cmd', Dirs) = '');
end;

{ Anthropic's own installer, in a window that shows how it's going, then
  signing in, which opens the browser. }
procedure InstallClaude;
var
  Code: Integer;
begin
  BusyPage.SetText('Installing Claude Code', 'This takes a minute or two, in a window of its own.');
  BusyPage.Show;
  try
    Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      '-NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol = ' +
      '[Net.ServicePointManager]::SecurityProtocol -bor 3072; irm https://claude.ai/install.ps1 | iex"',
      '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
    if FileExists(ClaudeExe) then begin
      AddToPath(ClaudeDir);
      if WizardSilent then exit;
      BusyPage.SetText('Signing in to Claude', 'Sign in with the browser window that opens. To do it later, close the black window and run: claude');
      Exec(ClaudeExe, 'auth login', '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
    end else
      SuppressibleMsgBox('Claude Code was not installed. Everything else is fine; you can install it later from' + #13#10 +
        'https://claude.com/claude-code', mbError, MB_OK, IDOK);
  finally
    BusyPage.Hide;
  end;
end;

{ ---- The speech models ---- }

procedure SkipClick(Sender: TObject);
begin
  Skipped := True;
  SkipButton.Enabled := False;
end;

{ The next word of S, taken off it. }
function NextWord(var S: String): String;
var
  I: Integer;
begin
  I := Pos(' ', S);
  if I = 0 then I := Length(S) + 1;
  Result := Copy(S, 1, I - 1);
  Delete(S, 1, I);
end;

{ fsc downloads them, and says how far it is in a file (see fetch.rs). }
procedure FetchModels;
var
  Report, Line, Last, Word, Problem, FileNo, Files: String;
  Raw: AnsiString;
  Code, Still, Done, Total: Integer;
  Ended: Boolean;
begin
  Report := ExpandConstant('{tmp}\models.txt');
  Skipped := False;
  SkipButton.Enabled := True;
  ModelsPage.SetText('Looking for what''s missing...', '');
  ModelsPage.SetProgress(0, 1);
  ModelsPage.Show;
  try
    Ended := not Exec(ExpandConstant('{app}\fsc.exe'), 'fetch-models --progress "' + Report + '"',
      ExpandConstant('{app}'), SW_HIDE, ewNoWait, Code);
    if Ended then Problem := SysErrorMessage(Code);
    Still := 0;
    while not (Ended or Skipped) do begin
      Sleep(100);
      { It can be between two versions just now: then next time. }
      if LoadStringFromFile(Report, Raw) then Line := String(Raw);
      if Line <> Last then begin
        Last := Line;
        Still := 0;
        Word := NextWord(Line);
        if Word = 'get' then begin
          FileNo := NextWord(Line);
          Files := NextWord(Line);
          Done := StrToIntDef(NextWord(Line), 0);
          Total := StrToIntDef(NextWord(Line), 0);
          ModelsPage.SetText('File ' + FileNo + ' of ' + Files,
            IntToStr(Done div 1000) + ' of ' + IntToStr(Total div 1000) + ' MB');
          if Total > 0 then ModelsPage.SetProgress(Done, Total);
        end else if Word = 'done' then
          Ended := True
        else if Word = 'failed' then begin
          Ended := True;
          Problem := Line;
        end;
        Line := Last;
      end else begin
        { Also lets the Skip button work. }
        ModelsPage.SetProgress(ModelsPage.ProgressBar.Position, ModelsPage.ProgressBar.Max);
        { It gives up by itself after a minute without data, and says so. }
        Still := Still + 1;
        if Still > 1200 then begin
          Ended := True;
          Problem := 'it stopped answering';
        end;
      end;
    end;
    if Skipped or (Problem <> '') then SaveStringToFile(Report + '.stop', '', False);
  finally
    ModelsPage.Hide;
  end;
  if Problem <> '' then
    SuppressibleMsgBox('The speech models did not download: ' + Problem + #13#10#13#10 +
      'You can type to it, but not talk, until they do. To try again, run this Setup again, or: fsc fetch-models',
      mbError, MB_OK, IDOK);
end;

{ ---- Setup ---- }

procedure InitializeWizard;
begin
  BusyPage := CreateOutputMarqueeProgressPage('Claude', 'Setting up the agent it talks to.');
  ModelsPage := CreateOutputProgressPage('Speech models', 'Downloading what it needs to hear you and to speak.');
  SkipButton := TNewButton.Create(ModelsPage);
  SkipButton.Parent := ModelsPage.Surface;
  SkipButton.Caption := '&Skip this';
  { Alt+S or a click: with the focus, a second Enter on Install would skip. }
  SkipButton.TabStop := False;
  SkipButton.Width := ScaleX(90);
  SkipButton.Height := WizardForm.CancelButton.Height;
  SkipButton.Top := ModelsPage.ProgressBar.Top + ModelsPage.ProgressBar.Height + ScaleY(16);
  SkipButton.OnClick := @SkipClick;
end;

{ No "ready to install" page follows, so this one's button says Install. }
procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

{ Whether this program file can be written: not while it runs. }
function Writable(Name: String): Boolean;
var
  F: TFileStream;
begin
  Result := True;
  if not FileExists(Name) then exit;
  try
    F := TFileStream.Create(Name, fmOpenReadWrite or fmShareDenyNone);
    F.Free;
  except
    Result := False;
  end;
end;

{ Ask a running fscd to quit, wherever it was started from, and wait until it
  has: it may first save its memory (up to 30 s), then has 10 s to stop. }
procedure QuitFscd(Fsc: String);
var
  Code, I: Integer;
begin
  if not Exec(Fsc, 'quit', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then exit;
  for I := 1 to 180 do begin
    if Exec(Fsc, 'status', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code <> 0) and
      Writable(ExpandConstant('{app}\fscd.exe')) then exit;
    Sleep(250);
  end;
  Log('fscd is still running after quit');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  { fsc.exe and the C++ runtime it needs: the two "dontcopy" lines. }
  ExtractTemporaryFiles('{tmp}\*');
  QuitFscd(ExpandConstant('{tmp}\fsc.exe'));
end;

{ Shortcuts to an fscd.exe someone put in the Startup folder by hand, as the
  README used to say: theirs would start the old copy first, and ours stop. }
procedure RemoveOldStartup;
var
  Rec: TFindRec;
  Shell: Variant;
  Dir, Target: String;
begin
  Dir := ExpandConstant('{userstartup}\');
  if not FindFirst(Dir + '*.lnk', Rec) then exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    repeat
      if CompareText(Rec.Name, 'Fishsticks & Custard.lnk') <> 0 then begin
        Target := Shell.CreateShortcut(Dir + Rec.Name).TargetPath;
        if CompareText(ExtractFileName(Target), 'fscd.exe') = 0 then begin
          Log('Replacing the startup shortcut ' + Rec.Name + ' to ' + Target);
          DeleteFile(Dir + Rec.Name);
        end;
      end;
    until not FindNext(Rec);
  except
    Log('Looking for old startup shortcuts: ' + GetExceptionMessage);
  finally
    FindClose(Rec);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then exit;
  if WizardIsTaskSelected('startup') then RemoveOldStartup;
  if WizardIsTaskSelected('fscpath') then
    AddToPath(ExpandConstant('{app}\bin'))
  else
    RemoveFromPath(ExpandConstant('{app}\bin'));
  if WizardIsTaskSelected('claudepath') then AddToPath(ClaudeDir);
  if WizardIsTaskSelected('installclaude') then InstallClaude;
  if WizardIsTaskSelected('models') then FetchModels;
end;

{ ---- Uninstalling ---- }

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  App: String;
begin
  App := ExpandConstant('{app}');
  if CurUninstallStep = usUninstall then begin
    QuitFscd(App + '\fsc.exe');
    RemoveFromPath(App + '\bin');
  end;
  if CurUninstallStep = usPostUninstall then begin
    { What tray updates added since. Only in the usual place: a folder given
      with /DIR= may hold other things. }
    if CompareText(App, ExpandConstant('{localappdata}\Programs\FishsticksAndCustard')) = 0 then DelTree(App, True, True, True);
    if SuppressibleMsgBox('Also remove your settings, its memory, past conversations and the speech models?' + #13#10#13#10 +
      'Choose No if you might install it again.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then begin
      DelTree(ExpandConstant('{userappdata}\fsc'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\fsc'), True, True, True);
    end;
  end;
end;
