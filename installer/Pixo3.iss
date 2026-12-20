; Pixo 3 setup. Installs beside Pixo 2 (its own folder, its own entry in Windows' app list), never over it.
; Build: "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\Pixo3.iss

#ifndef AppVersion
  #define AppVersion "3.0.0"
#endif

#ifndef Arch
  #define Arch "x64"
#endif

#define AppName "Pixo 3"
#define AppExe "Pixo.exe"
#define AppPublisher "Prism"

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
UninstallDisplayName={#AppName}
LicenseFile=..\LICENSE
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

; only the files being replaced are closed: a running Pixo 2 is left alone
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
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\app.ico"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\app.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--uninstall"; Flags: runhidden skipifdoesntexist; RunOnceId: "PixoCleanup"
