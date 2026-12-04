#define MyAppName "Zapret Control"
#define MyAppVersion "1.1.0"
#define MyAppPublisher "jdhka-dev"
#define MyAppURL "https://github.com/jdhka-dev/zapret-control"
#define MyAppExeName "zapret-control.exe"

[Setup]
AppId={{8D6B2A1E-5B7F-4D8E-9A4C-2F1E8B7D6C30}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName=C:\ZapretControl
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=output
OutputBaseFilename=ZapretControl-Setup-v{#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\zapret-control.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\zapret\*"; DestDir: "{app}\zapret"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\SECURITY.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "taskkill"; Parameters: "/F /T /IM winws.exe"; Flags: runhidden; StatusMsg: "Остановка winws.exe..."
Filename: "taskkill"; Parameters: "/F /T /IM winws2.exe"; Flags: runhidden
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent runascurrentuser

[UninstallRun]
Filename: "taskkill"; Parameters: "/F /T /IM zapret-control.exe"; Flags: runhidden; RunOnceId: "KillApp"
Filename: "taskkill"; Parameters: "/F /T /IM winws.exe"; Flags: runhidden; RunOnceId: "KillWinws"
Filename: "taskkill"; Parameters: "/F /T /IM winws2.exe"; Flags: runhidden; RunOnceId: "KillWinws2"
Filename: "sc"; Parameters: "stop WinDivert"; Flags: runhidden; RunOnceId: "StopWinDivert"
