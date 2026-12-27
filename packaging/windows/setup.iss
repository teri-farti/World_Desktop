#ifndef Version
#define Version "1.1.0"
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

[Icons]
Name: "{autoprograms}\World Desktop"; Filename: "{app}\world_desktop.exe"; IconFilename: "{app}\world_desktop.exe"; AppUserModelID: "teri-farti.WorldDesktop"
Name: "{autodesktop}\World Desktop"; Filename: "{app}\world_desktop.exe"; IconFilename: "{app}\world_desktop.exe"; AppUserModelID: "teri-farti.WorldDesktop"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "firewall"; Description: "Allow QUIC UDP 7777 from private LAN and outbound Wake-on-LAN UDP 9"
Name: "drivers"; Description: "Check IddCx, virtual audio and gamepad devices and offer signed installers"; Flags: unchecked
Name: "service"; Description: "Install a separately supplied signed WorldDesktopHost service for boot and wake"; Flags: unchecked

[Run]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy RemoteSigned -File ""{app}\components.ps1"" {code:Options}"; Flags: waituntilterminated
Filename: "{cmd}"; Parameters: "/K """"{app}\wd-doctor.exe"""""; Description: "Run wd-doctor"; WorkingDir: "{app}"; Flags: postinstall nowait skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy RemoteSigned -File ""{app}\components.ps1"" -Remove"; Flags: runhidden waituntilterminated; RunOnceId: "WorldDesktopCleanup"

[Code]
function Options(Param: String): String;
begin
  Result := '';
  if WizardIsTaskSelected('firewall') then Result := Result + ' -Firewall';
  if WizardIsTaskSelected('drivers') then Result := Result + ' -Drivers';
  if WizardIsTaskSelected('service') then Result := Result + ' -Service';
end;

procedure InitializeWizard;
var
  Page: TOutputMsgWizardPage;
begin
  Page := CreateOutputMsgPage(wpWelcome, 'Optional components', 'Review before enabling drivers',
    'ViGEmBus was retired and archived on 2 November 2023. World Desktop uses the replaceable GamepadBackend interface.' + #13#10#13#10 +
    'Only install trusted vendor packages. Drivers and the pre-login service are supplied separately. Guest AppContainer profiles are created per seat.');
end;
