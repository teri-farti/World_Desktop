#ifndef Version
#define Version "1.5.0"
#endif
[Setup]
AppId=WorldDesktop
AppName=World Desktop
AppVersion={#Version}
DefaultDirName={autopf}\World Desktop
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
OutputDir=..\..\dist
OutputBaseFilename=WorldDesktop-{#Version}-windows-x64-setup
Compression=lzma2/fast
DisableDirPage=yes
UsePreviousAppDir=no
WizardStyle=modern
SetupIconFile=..\..\app\windows\runner\resources\app_icon.ico
WizardSmallImageFile=..\..\assets\branding\wizard.bmp
UninstallDisplayIcon={app}\world_desktop.exe

[Files]
Source: "..\..\app\build\windows\x64\runner\Release\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
Source: "components.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "drivers.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\World Desktop"; Filename: "{app}\world_desktop.exe"; IconFilename: "{app}\world_desktop.exe"; AppUserModelID: "teri-farti.WorldDesktop"
Name: "{autoprograms}\World Desktop - Components"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy RemoteSigned -File ""{app}\components.ps1"" -Repair"; WorkingDir: "{app}"; IconFilename: "{app}\world_desktop.exe"
Name: "{autodesktop}\World Desktop"; Filename: "{app}\world_desktop.exe"; IconFilename: "{app}\world_desktop.exe"; AppUserModelID: "teri-farti.WorldDesktop"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "download"; Description: "Download USB tools, Parsec VDD, VB-CABLE, VAC Lite and retired ViGEmBus"
Name: "download\drivers"; Description: "Offer signed installers for missing host drivers and configure audio"
Name: "firewall"; Description: "Private LAN - allow TCP 7777 and 7778, QUIC UDP 7777 and outbound Wake-on-LAN UDP 9"
Name: "tailscale"; Description: "Tailscale - allow World Desktop TCP 7777 and 7778 on the Tailscale adapter (install Tailscale first)"; Flags: unchecked
Name: "service"; Description: "Install a separately supplied signed WorldDesktopHost service for boot and wake"; Flags: unchecked

[Run]
Filename: "{app}\world_desktop.exe"; Description: "Start World Desktop"; WorkingDir: "{app}"; Flags: postinstall nowait skipifsilent runasoriginaluser
Filename: "{cmd}"; Parameters: "/K """"{app}\wd-doctor.exe"""""; Description: "Run full hardware diagnostics"; WorkingDir: "{app}"; Flags: postinstall unchecked nowait skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy RemoteSigned -File ""{app}\components.ps1"" -Remove"; Flags: runhidden waituntilterminated; RunOnceId: "WorldDesktopCleanup"

[UninstallDelete]
Type: filesandordirs; Name: "{app}\extras"

[Code]
var
  ComponentError: Boolean;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if (CurUninstallStep = usUninstall) and
     RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'WorldDesktop', Command) and
     (Command = ExpandConstant('"{app}\world_desktop.exe"')) then
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'WorldDesktop');
end;

function Options: String;
begin
  Result := '';
  if WizardIsTaskSelected('download') then Result := Result + ' -Download';
  if WizardIsTaskSelected('firewall') then Result := Result + ' -Firewall';
  if WizardIsTaskSelected('tailscale') then Result := Result + ' -Tailscale';
  if WizardIsTaskSelected('download\drivers') then Result := Result + ' -Drivers';
  if WizardIsTaskSelected('service') then Result := Result + ' -Service';
  if WizardSilent then Result := Result + ' -Silent';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ExitCode, ShowMode: Integer;
begin
  if CurStep <> ssPostInstall then Exit;
  WizardForm.StatusLabel.Caption := 'Checking H.264 and Opus and preparing selected components...';
  ShowMode := SW_SHOWNORMAL;
  if WizardSilent then ShowMode := SW_HIDE;
  repeat
    ComponentError := not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
      ExpandConstant('-NoProfile -ExecutionPolicy RemoteSigned -File "{app}\components.ps1"') + Options,
      ExpandConstant('{app}'), ShowMode, ewWaitUntilTerminated, ExitCode);
    if ExitCode <> 0 then ComponentError := True;
    if not ComponentError then Exit;
    Log(Format('Component setup failed (%d)', [ExitCode]));
    if WizardSilent then Exit;
  until MsgBox('Component setup is incomplete. Retry now or select Cancel to finish and run World Desktop - Components from Start later.',
    mbError, MB_RETRYCANCEL) <> IDRETRY;
end;

function GetCustomSetupExitCode: Integer;
begin
  if ComponentError then Result := 10 else Result := 0;
end;

procedure InitializeWizard;
var
  Page: TOutputMsgWizardPage;
begin
  Page := CreateOutputMsgPage(wpWelcome, 'Optional components', 'Review before enabling drivers',
    'ViGEmBus was retired and archived on 2 November 2023. World Desktop uses the replaceable GamepadBackend interface.' + #13#10#13#10 +
    'Setup checks the bundled video and audio codecs. Each optional driver needs your approval. No certificates are imported.' + #13#10#13#10 +
    'Use Parsec VDD for a second screen. Virtual audio needs both VB-CABLE and VAC Lite (private home use only). Review vendor licenses before installation.' + #13#10#13#10 +
    'If a restart is required, run World Desktop - Components from Start afterwards to finish audio setup.');
end;
