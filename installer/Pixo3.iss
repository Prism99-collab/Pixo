; Keep the Pixo 3 app ID and folder so updates replace the existing app.
; Build: "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\Pixo3.iss

#ifndef AppVersion
  #define AppVersion "4.0.0"
#endif

#ifndef Arch
  #define Arch "x64"
#endif

#define AppName "Pixo"
#define AppExe "Pixo.exe"
#define AppPublisher "Prism"

#if !FileExists("..\target\release\Pixo.exe")
  #error "Build the Rust release before packaging Pixo."
#endif

[Setup]
AppId={{7B0E2C54-3A91-4E7D-9B1F-5D2A6C8E4F30}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} Setup
AppCopyright=Copyright (c) 2026 Prism

PrivilegesRequired=lowest
DefaultDirName={autopf}\Pixo 3
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableWelcomePage=yes
UsePreviousTasks=yes
DisableDirPage=auto
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0.19041

OutputDir=..\target\installer
OutputBaseFilename=Pixo-Setup-{#AppVersion}-{#Arch}
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\app.ico
UninstallDisplayName={#AppName} 4
LicenseFile=..\LICENSE
WizardStyle=modern
Compression=lzma2/max
LZMANumFastBytes=273
SolidCompression=yes

; Restart Manager closes the running app during an upgrade.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; Separate portable battery reader, with its original license and notices.
Source: "..\assets\BatteryHub\BatteryHub.exe"; DestDir: "{app}\Tools\BatteryHub"; Flags: ignoreversion
Source: "..\assets\BatteryHub\headsetcontrol.exe"; DestDir: "{app}\Tools\BatteryHub"; Flags: ignoreversion
Source: "..\assets\BatteryHub\*.txt"; DestDir: "{app}\Tools\BatteryHub"; Flags: ignoreversion
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\app.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Pixo 4"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\app.ico"
Name: "{autodesktop}\Pixo 4"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\app.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Flags: nowait; Check: IsPixoUpdate
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--uninstall"; Flags: runhidden skipifdoesntexist; RunOnceId: "PixoCleanup"

[Code]
const
  Pixo3Key = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{7B0E2C54-3A91-4E7D-9B1F-5D2A6C8E4F30}_is1';
  Pixo2Key = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{CD4578A0-5D80-422D-9C75-1054B3DA5884}_is1';

var
  Upgrading, RestartOnFailure: Boolean;

function OpenProcess(Access: Cardinal; Inherit: LongBool; PID: Cardinal): THandle; external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal; external 'WaitForSingleObject@kernel32.dll stdcall';
function OpenEvent(Access: Cardinal; Inherit: LongBool; Name: String): THandle; external 'OpenEventW@kernel32.dll stdcall';
function SetEvent(Handle: THandle): LongBool; external 'SetEvent@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): LongBool; external 'CloseHandle@kernel32.dll stdcall';

{ Two notches would fight over the top of the screen and over Alt+Space, so Pixo 3 takes Pixo 2's place. Its
  uninstaller runs silently, and a silent uninstall never deletes Pixo 2's data: Pixo 3 copies it on first launch. }
procedure RetirePixo2();
var
  Root, I, ResultCode: Integer;
  Uninstaller: String;
  Quit: THandle;
begin
  if RegQueryStringValue(HKCU, Pixo2Key, 'UninstallString', Uninstaller) then Root := HKCU
  else if RegQueryStringValue(HKLM, Pixo2Key, 'UninstallString', Uninstaller) then Root := HKLM
  else exit;
  Uninstaller := RemoveQuotes(Uninstaller);
  if not FileExists(Uninstaller) then exit;
  if SuppressibleMsgBox('Remove the previous Pixo 2 app to avoid two notches and conflicting shortcuts? Your profile will be kept.', mbConfirmation, MB_YESNO, IDNO) <> IDYES then exit;
  Log('Pixo 2 found, retiring it: ' + Uninstaller);
  { its keep-alive task would start it again halfway through }
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/Change /TN "Pixo" /DISABLE', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  { asked politely first: it saves everything and closes }
  Quit := OpenEvent($0002 { EVENT_MODIFY_STATE }, False, 'Pixo.Quit');
  if Quit <> 0 then
  begin
    SetEvent(Quit);
    CloseHandle(Quit);
    Sleep(2500);
  end;
  { (ShellExec: an install for all users asks Windows for permission) }
  if not ShellExec('', Uninstaller, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
  begin
    Log('Pixo 2 uninstaller did not start: ' + SysErrorMessage(ResultCode));
    exit;
  end;
  { the uninstaller hands over to a copy of itself and returns at once: wait until Pixo 2 is really gone }
  for I := 1 to 120 do
  begin
    if not RegKeyExists(Root, Pixo2Key) then break;
    Sleep(500);
  end;
  Log('Pixo 2 retired');
end;

function IsPixoUpdate(): Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:PIXOUPDATE|}') <> '');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  PID: Integer;
  Ready, Parent: THandle;
  Previous, Location: String;
begin
  Result := '';
  Previous := '';
  RegQueryStringValue(HKCU, Pixo3Key, 'DisplayVersion', Previous);
  Upgrading := FileExists(ExpandConstant('{app}\{#AppExe}')) and (Previous <> '{#AppVersion}');
  if not IsPixoUpdate() then
  begin
    if not WizardSilent then RetirePixo2();
    exit;
  end;
  { Do not close a working app until setup is actually ready. }
  Result := 'Could not prepare the Pixo update.';
  if not RegQueryStringValue(HKCU, Pixo3Key, 'InstallLocation', Location) then exit;
  if CompareText(AddBackslash(Location), AddBackslash(ExpandConstant('{app}'))) <> 0 then exit;
  if not FileExists(ExpandConstant('{app}\{#AppExe}')) then exit;
  PID := StrToIntDef(ExpandConstant('{param:PIXOUPDATE|0}'), 0);
  if PID <= 0 then exit;
  Parent := OpenProcess($00100000, False, PID);
  if Parent = 0 then exit;
  Ready := OpenEvent($0002, False, 'Local\Pixo.Setup.' + IntToStr(PID));
  if Ready <> 0 then
  begin
    if SetEvent(Ready) then
    if WaitForSingleObject(Parent, 30000) = 0 then
    begin
      Result := '';
      RestartOnFailure := True;
    end;
    CloseHandle(Ready);
  end;
  CloseHandle(Parent);
end;

{ Retire only standard shortcuts after their replacements exist. Leave
  customized shortcuts and shortcuts for other copies alone. }
procedure RetireOldShortcut(Folder: String);
var
  Previous: String;
  Shell, Link: Variant;
begin
  Previous := AddBackslash(Folder) + 'Pixo 3.lnk';
  if not FileExists(Previous) then exit;
  if not FileExists(AddBackslash(Folder) + 'Pixo 4.lnk') then exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(Previous);
    if (CompareText(Link.TargetPath, ExpandConstant('{app}\{#AppExe}')) = 0)
       and (Link.Arguments = '') then
      DeleteFile(Previous);
  except
    Log('Kept the previous shortcut.');
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Profile: String;
begin
  if Step = ssPostInstall then
  begin
    RetireOldShortcut(ExpandConstant('{autoprograms}'));
    if WizardIsTaskSelected('desktopicon') then
      RetireOldShortcut(ExpandConstant('{autodesktop}'));
    if Upgrading then
    begin
      Profile := ExpandConstant('{userappdata}\Pixo3');
      ForceDirectories(Profile);
      SaveStringToFile(Profile + '\update-ready.txt', '{#AppVersion}', False);
    end;
    RestartOnFailure := False;
  end;
end;

procedure DeinitializeSetup();
var
  Code: Integer;
begin
  { Inno has rolled back an unsuccessful replacement. Reopen the surviving copy. }
  if RestartOnFailure and FileExists(ExpandConstant('{app}\{#AppExe}')) then
    Exec(ExpandConstant('{app}\{#AppExe}'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;
