; Build: ISCC.exe /DAppExe=<path to RiotAccountManager.exe> installer\setup.iss
;
; Releases are built by .github/workflows/release.yml, which passes the tag's
; version as /DAppVersion. Code signing happens outside Inno Setup, through
; SignPath: the app exe is signed before this script packs it, Inno Setup's
; uninstaller via /DUninstallerDir (below), and the finished Setup exe last.

#define AppName "Riot Account Manager"
; Keep in step with Cargo.toml for local builds; the release workflow checks it.
#ifndef AppVersion
  #define AppVersion "0.2.8"
#endif
#define AppExeName "RiotAccountManager.exe"
#ifndef AppExe
  #define AppExe "..\target\release\RiotAccountManager.exe"
#endif

[Setup]
AppId={{6F3D2B8E-4C1A-4E7B-9A55-2D8C1F0B7E31}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=susceptive
AppPublisherURL=https://github.com/susceptive/riot-account-manager
AppSupportURL=https://github.com/susceptive/riot-account-manager/issues
AppUpdatesURL=https://github.com/susceptive/riot-account-manager/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; "Install for all users" or "only for me", asked on the first page.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=RiotAccountManager-Setup-{#AppVersion}
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
WizardStyle=modern
WizardSmallImageFile=wizard-small-55.bmp,wizard-small-110.bmp
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplications=force
RestartApplications=no
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} Setup
#ifdef UninstallerDir
; Uninstaller signed outside Inno Setup: without a SignTool, the first compile
; only writes the unsigned uninstaller (uninst-*.e32) to this folder and stops;
; once it is signed there, the next compile embeds it.
SignedUninstaller=yes
SignedUninstallerDir={#UninstallerDir}
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
; The app's manifest requires administrator rights. CreateProcess can't start
; it from a non-elevated (per-user) install and fails with error 740;
; shellexec goes through ShellExecute, which shows the UAC prompt instead.
; An elevated installer passes its rights on (runascurrentuser), so no prompt.
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent shellexec runascurrentuser
; In-app updates start the new version afterwards, back in the tray if the old
; one was there. winget and other unattended installs don't.
Filename: "{app}\{#AppExeName}"; Parameters: "{code:RestartParams}"; Flags: nowait shellexec runascurrentuser; Check: StartedByUpdater

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#AppExeName} /F"; Flags: runhidden; RunOnceId: "StopApp"
; Logon task created by "Start with Windows".
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /TN ""{#AppName}"" /F"; Flags: runhidden; RunOnceId: "RemoveAutostart"

[Code]
function HasParam(const Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Name) = 0 then
      Result := True;
end;

// The app runs its updates with /UPDATER (/VERYSILENT for automatic ones,
// /SILENT with a progress window for "Update now"). Older app versions pass
// only /SILENT, which no other caller uses, so that still counts.
function StartedByUpdater: Boolean;
begin
  Result := WizardSilent and (HasParam('/UPDATER') or HasParam('/SILENT'));
end;

// /TRAY: the app was hidden in the tray when it updated itself.
function RestartParams(Param: String): String;
begin
  if HasParam('/TRAY') then
    Result := '--tray'
  else
    Result := '';
end;
