; Installer for Telemetry Logger (Inno Setup 6). Build it with
; scripts\build-installer.ps1, which compiles the programs first and passes
; the version from Cargo.toml.
;
; Installs for the current user by default (no administrator rights needed);
; the first page offers an installation for all users instead. Settings
; (%APPDATA%\telemetry_logger) and recordings are kept on uninstall.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif
#define AppName "Telemetry Logger"
#define LoggerExe "tl-logger.exe"
#define ViewerExe "tl-viewer.exe"

[Setup]
AppId={{CA441884-02A2-4A0C-AD0A-B850A5FDA194}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=telemetry_logger
AppPublisherURL=https://github.com/dr4k3y/telemetry-logger
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1803 or newer (high-resolution waitable timers).
MinVersion=10.0.17134
OutputDir=..\dist
OutputBaseFilename=TelemetryLogger-{#AppVersion}-setup
SetupIconFile=app.ico
UninstallDisplayIcon={app}\{#LoggerExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The logger is closed with "tl-logger --quit" (it finishes its recording
; first, and closes the overlay it started); Restart Manager only closes an
; open viewer or an overlay the viewer started for placing it.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "polish"; MessagesFile: "compiler:Languages\Polish.isl"

[CustomMessages]
english.AutoStart=Start the logger when Windows starts (recommended)
polish.AutoStart=Uruchamiaj logger przy starcie Windows (zalecane)
english.StartLogger=Start the telemetry logger
polish.StartLogger=Uruchom logger telemetrii
english.LoggerName=Telemetry Logger
polish.LoggerName=Telemetry Logger
english.ViewerName=Telemetry Viewer
polish.ViewerName=Telemetry Viewer

[Tasks]
Name: "autostart"; Description: "{cm:AutoStart}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BinDir}\{#LoggerExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\{#ViewerExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\tl-logger-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\tl-overlay.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{cm:LoggerName}"; Filename: "{app}\{#LoggerExe}"
Name: "{group}\{cm:ViewerName}"; Filename: "{app}\{#ViewerExe}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{cm:ViewerName}"; Filename: "{app}\{#ViewerExe}"; Tasks: desktopicon

[Registry]
; HKA = current user for a per-user installation, all users otherwise.
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "TelemetryLogger"; ValueData: """{app}\{#LoggerExe}"""; Flags: uninsdeletevalue; Tasks: autostart
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "TelemetryLogger"; Flags: deletevalue; Tasks: not autostart

[Run]
; A silent installation is an update started by the viewer: start the
; logger and the viewer again.
Filename: "{app}\{#LoggerExe}"; Description: "{cm:StartLogger}"; Flags: nowait postinstall
Filename: "{app}\{#ViewerExe}"; Flags: nowait postinstall skipifnotsilent

[UninstallRun]
Filename: "{app}\{#LoggerExe}"; Parameters: "--quit"; Flags: runhidden waituntilterminated; RunOnceId: "QuitLogger"

[Code]
// Close a running logger before its files are replaced. It finishes the
// current recording and exits; --quit waits until it has.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Exe: String;
  Code: Integer;
begin
  Result := '';
  Exe := ExpandConstant('{app}\{#LoggerExe}');
  if FileExists(Exe) then
    Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
