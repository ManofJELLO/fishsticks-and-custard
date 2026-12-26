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
; It and the folder keep the name FSC had up to 0.31, so Setup finds and
; updates what's installed.
AppId=FishsticksAndCustard
AppName=Custard Fish
AppVersion={#Version}
AppVerName=Custard Fish {#Version}
UninstallDisplayName=Custard Fish
AppPublisher=ManofJELLO
AppPublisherURL=https://github.com/ManofJELLO/custard-fish
AppSupportURL=https://github.com/ManofJELLO/custard-fish/issues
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
OutputBaseFilename=CustardFish-{#Version}-windows-setup
Compression=lzma2/max
SolidCompression=yes

[Messages]
WizardSelectTasks=Custard Fish
SelectTasksDesc=A voice assistant in the tray, for you on this computer.
SelectTasksLabel2=Choose what Setup should do, then click Install.
FinishedLabel=Custard Fish is installed.%n%nIts icon, a small fish, sits in the tray at the end of the taskbar; Windows may tuck it under the ^ arrow. Press Alt+A to type, or hold Alt+Shift+A to talk.

[Tasks]
Name: startup; Description: "Start it when I sign in (the wake phrase only works while it's running)"
Name: desktopicon; Description: "Add a desktop icon"; Flags: unchecked
Name: models; Description: "Download the speech models if they're missing (about 1 GB)"
Name: claudepath; Description: "Make the claude command work in terminals (it's installed, but not on the PATH)"; Check: ClaudeOffPath
Name: fscpath; Description: "Make the fsc command work in terminals"

[InstallDelete]
; From when it was called Fishsticks & Custard, up to 0.31.
Type: files; Name: "{userprograms}\Fishsticks & Custard.lnk"
Type: files; Name: "{userstartup}\Fishsticks & Custard.lnk"
Type: files; Name: "{userdesktop}\Fishsticks & Custard.lnk"
; Setup run again with these unticked.
Type: files; Name: "{userstartup}\Custard Fish.lnk"; Tasks: not startup
Type: files; Name: "{userdesktop}\Custard Fish.lnk"; Tasks: not desktopicon

[Files]
; First, so they unpack quickly: these ask a running fscd to quit, before
; anything is installed.
Source: "{#AppDir}\fsc.exe"; Flags: dontcopy
Source: "{#AppDir}\vcruntime140*.dll"; Flags: dontcopy
Source: "agent.ps1"; Flags: dontcopy
Source: "{#AppDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "fsc.ico"; DestDir: "{app}"; Flags: ignoreversion
; What goes on the PATH: only this folder, as the app's own has Qt's DLLs,
; which other programs could pick up.
Source: "bin\fsc.cmd"; DestDir: "{app}\bin"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Custard Fish"; Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"
Name: "{userdesktop}\Custard Fish"; Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"; Tasks: desktopicon
Name: "{userstartup}\Custard Fish"; Filename: "{app}\fscd.exe"; Parameters: "--autostart"; WorkingDir: "{app}"; IconFilename: "{app}\fsc.ico"; Tasks: startup

[Run]
Filename: "{app}\fscd.exe"; WorkingDir: "{app}"; Description: "Start Custard Fish"; Flags: postinstall nowait skipifsilent

[Code]
const
  EnvKey = 'Environment';
  ClaudeDir = '%USERPROFILE%\.local\bin';

  { The agents, as fsc names them, in the order of the page. }
  Claude = 0;
  Codex = 1;
  Antigravity = 2;
  OpenCode = 3;
  Acp = 4;

var
  AgentPage: TInputOptionWizardPage;
  CommandPage: TInputQueryWizardPage;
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

function AgentKey(Agent: Integer): String;
begin
  case Agent of
    Claude: Result := 'claude';
    Codex: Result := 'codex';
    Antigravity: Result := 'antigravity';
    OpenCode: Result := 'opencode';
  else
    Result := 'acp';
  end;
end;

{ Whether the program fscd runs for this agent is where fscd looks for it
  (missing_dirs in fsc-app's platform.rs). }
function HasAgent(Agent: Integer): Boolean;
var
  Home, Dirs, Name: String;
begin
  case Agent of
    Claude: Name := 'claude';
    Codex: Name := 'codex-acp';
    Antigravity: Name := 'agy';
    OpenCode: Name := 'opencode';
  end;
  Result := False;
  if Name = '' then exit;
  Home := GetEnv('USERPROFILE');
  Dirs := GetEnv('PATH') + ';' + Home + '\.local\bin;' + Home + '\.bun\bin;' + Home + '\.opencode\bin;' +
    Home + '\.cargo\bin;' + GetEnv('APPDATA') + '\npm;' + GetEnv('LOCALAPPDATA') + '\agy\bin;' +
    ExpandConstant('{localappdata}\Programs\FishsticksAndCustard\node');
  Result := (FileSearch(Name + '.exe', Dirs) <> '') or (FileSearch(Name + '.cmd', Dirs) <> '');
end;

{ `backend` in the settings file, or -1 if it doesn't say. }
function SavedAgent: Integer;
var
  Lines: TArrayOfString;
  Line: String;
  I, Agent: Integer;
begin
  Result := -1;
  if not LoadStringsFromFile(ExpandConstant('{userappdata}\fsc\config.toml'), Lines) then exit;
  for I := 0 to GetArrayLength(Lines) - 1 do begin
    Line := Lines[I];
    StringChangeEx(Line, ' ', '', True);
    for Agent := Claude to Acp do
      if Pos('backend="' + AgentKey(Agent) + '"', Lowercase(Line)) = 1 then Result := Agent;
  end;
end;

{ The agent chosen: on the page, or with /AGENT= when there are no pages. -1
  leaves it all as it is. }
function ChosenAgent: Integer;
var
  Param: String;
  Agent: Integer;
begin
  Result := -1;
  if not WizardSilent then
    Result := AgentPage.SelectedValueIndex
  else begin
    Param := Lowercase(ExpandConstant('{param:AGENT|}'));
    for Agent := Claude to OpenCode do
      if Param = AgentKey(Agent) then Result := Agent;
  end;
end;

{ npm's commands, beside fsc's, so `codex login` and the like work in
  terminals without putting Node.js on the PATH. }
procedure AddShim(Name: String);
begin
  if FileExists(ExpandConstant('{app}\node\') + Name + '.cmd') then
    SaveStringToFile(ExpandConstant('{app}\bin\') + Name + '.cmd', '@"%~dp0..\node\' + Name + '.cmd" %*' + #13#10, False);
end;

{ Install the agent if it's missing, sign in, and have fscd use it. }
procedure SetUpAgent(Agent: Integer);
var
  Name, Options, Command: String;
  Code: Integer;
  There: Boolean;
begin
  There := HasAgent(Agent);
  if Agent = Acp then
    Command := Trim(CommandPage.Values[0])
  else if not (There and WizardSilent) then begin
    Name := AgentPage.CheckListBox.ItemCaption[Agent];
    BusyPage.SetText('Setting up ' + Copy(Name, 1, Pos(' (', Name) - 1), 'This can take a few minutes, in a window of its own.');
    BusyPage.Show;
    try
      Options := '';
      if There then Options := ' -Installed';
      if WizardSilent then Options := Options + ' -NoSignIn';
      Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
        '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{tmp}\agent.ps1') + '" -Agent ' + AgentKey(Agent) +
        ' -Node "' + ExpandConstant('{app}\node') + '"' + Options, '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
    finally
      BusyPage.Hide;
    end;
    if not HasAgent(Agent) then begin
      SuppressibleMsgBox('The agent was not installed. The rest of Setup goes on.' + #13#10#13#10 +
        'To try again, run this Setup again. The README says how to install each one yourself:' + #13#10 +
        'https://github.com/ManofJELLO/custard-fish#choosing-an-agent', mbError, MB_OK, IDOK);
      exit;
    end;
    if not There and (Agent = Claude) then AddToPath(ClaudeDir);
    AddShim('codex');
    AddShim('opencode');
  end;
  if (Agent = SavedAgent) and (Command = '') then exit;
  { fsc splits the command into its words, as Windows does. }
  if Command <> '' then Command := ' -- ' + Command;
  if not Exec(ExpandConstant('{app}\fsc.exe'), 'set-agent ' + AgentKey(Agent) + Command, ExpandConstant('{app}'), SW_HIDE,
    ewWaitUntilTerminated, Code) or (Code <> 0) then
    SuppressibleMsgBox('Could not save the agent in the settings. Choose it from the tray''s Agent menu instead.', mbError, MB_OK, IDOK);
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
var
  Agent: Integer;
  Note: String;
begin
  AgentPage := CreateInputOptionPage(wpWelcome, 'Custard Fish', 'A voice assistant in the tray, for you on this computer.',
    'Which AI should answer you? If it isn''t installed, Setup installs it. You can add others by running Setup again, ' +
    'and switch from the tray''s Agent menu.', True, False);
  for Agent := Claude to OpenCode do begin
    Note := 'will be installed';
    if HasAgent(Agent) then Note := 'installed';
    case Agent of
      Claude: AgentPage.Add('Claude (needs a Claude Pro or Max account; ' + Note + ')');
      Codex: AgentPage.Add('Codex (needs a ChatGPT account; ' + Note + ')');
      Antigravity: AgentPage.Add('Antigravity (needs a Google account; ' + Note + ')');
      OpenCode: AgentPage.Add('OpenCode (has free models, with no account; ' + Note + ')');
    end;
  end;
  AgentPage.Add('Another agent that supports ACP, the Agent Client Protocol');
  { The one in use; the first time, one that's there already, or Claude. }
  if SavedAgent >= 0 then
    AgentPage.SelectedValueIndex := SavedAgent
  else begin
    AgentPage.SelectedValueIndex := Claude;
    for Agent := OpenCode downto Claude do
      if HasAgent(Agent) then AgentPage.SelectedValueIndex := Agent;
  end;

  CommandPage := CreateInputQueryPage(AgentPage.ID, 'Another ACP agent', 'Any program that speaks the Agent Client Protocol.',
    'Type the command that starts it, with its options. You can change it later in the settings file, under [acp].');
  CommandPage.Add('Command:', False);

  BusyPage := CreateOutputMarqueeProgressPage('Agent', 'Setting up the AI that answers you.');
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
function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := (PageID = CommandPage.ID) and (AgentPage.SelectedValueIndex <> Acp);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID <> CommandPage.ID) or WizardSilent or (Trim(CommandPage.Values[0]) <> '') then exit;
  { Empty is fine when it has one already. }
  if SavedAgent = Acp then exit;
  MsgBox('Type the command that starts the agent, or go back and choose another.', mbError, MB_OK);
  Result := False;
end;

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
  { The "dontcopy" lines: fsc.exe, the C++ runtime it needs, agent.ps1. }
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
      if CompareText(Rec.Name, 'Custard Fish.lnk') <> 0 then begin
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
  if WizardIsTaskSelected('claudepath') then AddToPath(ClaudeDir);
  if ChosenAgent >= 0 then SetUpAgent(ChosenAgent);
  { Also for the agents' own commands: when one isn't signed in, fscd says
    to run, say, codex login. }
  if WizardIsTaskSelected('fscpath') or FileExists(ExpandConstant('{app}\bin\codex.cmd')) or
    FileExists(ExpandConstant('{app}\bin\opencode.cmd')) then
    AddToPath(ExpandConstant('{app}\bin'))
  else
    RemoveFromPath(ExpandConstant('{app}\bin'));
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
    { What tray updates added since, and the node folder of npm's agents. Only in the usual place: a folder given
      with /DIR= may hold other things. }
    if CompareText(App, ExpandConstant('{localappdata}\Programs\FishsticksAndCustard')) = 0 then DelTree(App, True, True, True);
    if SuppressibleMsgBox('Also remove your settings, its memory, past conversations and the speech models?' + #13#10#13#10 +
      'Choose No if you might install it again.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then begin
      DelTree(ExpandConstant('{userappdata}\fsc'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\fsc'), True, True, True);
    end;
  end;
end;
