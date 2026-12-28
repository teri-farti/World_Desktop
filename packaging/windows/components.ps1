param([switch]$Download, [switch]$Firewall, [switch]$Drivers, [switch]$Service, [switch]$Remove)
$ErrorActionPreference = 'Stop'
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

try {
    Get-NetFirewallRule -Name 'WorldDesktop-QUIC','WorldDesktop-TCP','WorldDesktop-Wake' -ErrorAction SilentlyContinue |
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
        New-NetFirewallRule -Name WorldDesktop-TCP -DisplayName 'World Desktop TCP' -Program $app -Profile Private -Protocol TCP -LocalPort 7777 -RemoteAddress LocalSubnet -Direction Inbound -Action Allow
        New-NetFirewallRule -Name WorldDesktop-QUIC -DisplayName 'World Desktop QUIC' -Program $app -Profile Private -Protocol UDP -LocalPort 7777 -RemoteAddress LocalSubnet -Direction Inbound -Action Allow
        New-NetFirewallRule -Name WorldDesktop-Wake -DisplayName 'World Desktop Wake' -Program $app -Profile Private -Protocol UDP -RemotePort 9 -Direction Outbound -Action Allow
    }
    if ($Download) {
        try {
            & (Join-Path $PSScriptRoot 'download.ps1')
        } catch {
            [void][Windows.Forms.MessageBox]::Show("Optional packages incomplete. Retry download.ps1 as administrator.$([Environment]::NewLine)$($_.Exception.Message)", 'World Desktop')
        }
    }
    if ($Drivers) {
        $devices = (Get-PnpDevice -PresentOnly | Where-Object Status -eq OK).FriendlyName
        $patterns = @{
            'IddCx display' = 'virtual display|indirect display'
            'Virtual audio' = 'virtual audio|VB-Audio|CABLE Input'
            'GamepadBackend (ViGEmBus retired 2023-11-02)' = 'ViGEm|Virtual Gamepad Emulation'
        }
        foreach ($label in $patterns.Keys) {
            if ($devices -match $patterns[$label]) { continue }
            if ([Windows.Forms.MessageBox]::Show("$label not detected. Select a signed installer?", 'Drivers', 'YesNo') -ne 'Yes') { continue }
            $file = Select-SignedPackage $label 'Vendor installer|*.exe;*.msi'
            if ($file) {
                $result = Start-Process -FilePath $file -PassThru -Wait
                if ($result.ExitCode -notin 0,3010) { throw "$label failed" }
            }
        }
    }
    if ($Service -and !(Get-Service WorldDesktopHost -ErrorAction SilentlyContinue)) {
        $file = Select-SignedPackage 'Select SCM-compatible WorldDesktopHost service' 'Service|*.exe'
        if ($file) {
            Copy-Item -LiteralPath $file -Destination $agent
            if ((Get-AuthenticodeSignature $agent).Status -ne 'Valid') { throw 'Invalid service signature' }
            sc.exe create WorldDesktopHost binPath= ('\"' + $agent + '\"') start= auto obj= 'NT AUTHORITY\LocalService'
            if ($LASTEXITCODE) { throw 'Service configuration failed' }
            Start-Service WorldDesktopHost
        }
    }
} catch {
    [void][Windows.Forms.MessageBox]::Show($_.Exception.Message, 'World Desktop setup failed')
    exit 1
}
