param([switch]$Download, [switch]$Firewall, [switch]$Tailscale, [switch]$Drivers, [switch]$Service,
      [switch]$Remove, [switch]$Repair, [switch]$Silent)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -eq 'Desktop') { $env:PSModulePath = "$PSHOME\Modules" }
Add-Type -AssemblyName System.Windows.Forms

function Select-SignedPackage([string]$Title, [string]$Filter) {
    $dialog = New-Object System.Windows.Forms.OpenFileDialog
    $dialog.Title = $Title
    $dialog.InitialDirectory = Join-Path $PSScriptRoot 'extras'
    $dialog.Filter = $Filter
    if ($dialog.ShowDialog() -ne 'OK') { return }
    $signature = Get-AuthenticodeSignature -LiteralPath $dialog.FileName
    if ($signature.Status -ne 'Valid') { throw 'Invalid Authenticode signature' }
    $message = "Install $($dialog.FileName) signed by $($signature.SignerCertificate.Subject)?"
    if ([Windows.Forms.MessageBox]::Show($message, $Title, 'YesNo') -eq 'Yes') {
        return $dialog.FileName
    }
}

function Install-Components {
    foreach ($required in 'ffmpeg.exe','wd-doctor.exe','flutter_windows.dll','wd_ffi.dll','data\app.so') {
        if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot $required) -PathType Leaf)) {
            throw "Missing $required. Reinstall World Desktop."
        }
    }
    & (Join-Path $PSScriptRoot 'wd-doctor.exe') --check-runtime
    if ($LASTEXITCODE) { throw 'H.264 or Opus test failed. Reinstall World Desktop.' }
    if (!$Download -and !$Drivers) { return }
    $verified = @{}
    $issues = @()
    try {
        & (Join-Path $PSScriptRoot 'download.ps1') -Verified $verified
    } catch { $issues += $_.Exception.Message }
    if ($Drivers -and !$Silent) {
        . (Join-Path $PSScriptRoot 'drivers.ps1')
        try { Install-HostDrivers $verified }
        catch { $issues += $_.Exception.Message }
    }
    if ($issues.Count) { throw ($issues -join [Environment]::NewLine) }
}

try {
    if ($Repair) {
        $user = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
        if (!$user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            $argsLine = '-NoProfile -ExecutionPolicy RemoteSigned -File "' + $PSCommandPath + '" -Repair'
            Start-Process -FilePath "$PSHOME\powershell.exe" -Verb RunAs -ArgumentList $argsLine
            return
        }
        $Drivers = $true
        Install-Components
        [void][Windows.Forms.MessageBox]::Show('Packages verified. Restart Windows if requested by a driver, then run diagnostics.', 'World Desktop')
        return
    }
    Get-NetFirewallRule -Name 'WorldDesktop-QUIC','WorldDesktop-TCP','WorldDesktop-Wake','WorldDesktop-Tailscale' -ErrorAction SilentlyContinue |
        Remove-NetFirewallRule
    $agent = Join-Path $PSScriptRoot 'WorldDesktopHost.exe'
    if ($Remove) {
        if (Test-Path -LiteralPath $agent) {
            Stop-Service WorldDesktopHost -ErrorAction SilentlyContinue
            sc.exe delete WorldDesktopHost
            Remove-Item -LiteralPath $agent
        }
        return
    }
    # Keep the application tree read-only for standard users. The runtime
    # creates each private AppContainer profile under the interactive owner.
    icacls.exe $PSScriptRoot /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX'
    if ($LASTEXITCODE) { throw 'Application ACL setup failed' }
    if ($Firewall) {
        $app = Join-Path $PSScriptRoot 'world_desktop.exe'
        New-NetFirewallRule -Name WorldDesktop-TCP -DisplayName 'World Desktop TCP' -Program $app -Profile Private -Protocol TCP -LocalPort 7777,7778,7779,7780 -RemoteAddress LocalSubnet -Direction Inbound -Action Allow
        New-NetFirewallRule -Name WorldDesktop-QUIC -DisplayName 'World Desktop QUIC' -Program $app -Profile Private -Protocol UDP -LocalPort 7777 -RemoteAddress LocalSubnet -Direction Inbound -Action Allow
        New-NetFirewallRule -Name WorldDesktop-Wake -DisplayName 'World Desktop Wake' -Program $app -Profile Private -Protocol UDP -RemotePort 9 -Direction Outbound -Action Allow
    }
    if ($Tailscale) {
        $app = Join-Path $PSScriptRoot 'world_desktop.exe'
        New-NetFirewallRule -Name WorldDesktop-Tailscale -DisplayName 'World Desktop Tailscale' -Program $app -InterfaceAlias 'Tailscale' -Protocol TCP -LocalPort 7777,7778 -RemoteAddress '100.64.0.0/10' -Direction Inbound -Action Allow
    }
    if ($Service -and !$Silent -and !(Get-Service WorldDesktopHost -ErrorAction SilentlyContinue)) {
        $file = Select-SignedPackage 'Select SCM-compatible WorldDesktopHost service' 'Service|*.exe'
        if ($file) {
            Copy-Item -LiteralPath $file -Destination $agent
            if ((Get-AuthenticodeSignature $agent).Status -ne 'Valid') { throw 'Invalid service signature' }
            sc.exe create WorldDesktopHost binPath= ('\"' + $agent + '\"') start= auto obj= 'NT AUTHORITY\LocalService'
            if ($LASTEXITCODE) { throw 'Service configuration failed' }
            Start-Service WorldDesktopHost
        }
    }
    Install-Components
} catch {
    if (!$Silent) {
        [void][Windows.Forms.MessageBox]::Show($_.Exception.Message, 'World Desktop - incomplete setup')
    }
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
