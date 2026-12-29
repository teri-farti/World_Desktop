# Interactive Setup only. The portable downloader never invokes these functions.
function Get-AudioPair($Devices) {
    $ids = @{}
    # Windows can localize the endpoint label (e.g. Speakers). Match the
    # adapter and direction, excluding VB-CABLE's separate 16-channel input.
    $patterns = @{
        sink   = '\(Virtual Audio Cable(?: 4)?\)$'
        inject = '^(?!.*\b16\s*Ch\b).+ \(VB-Audio Virtual Cable\)$'
        source = '\(VB-Audio Virtual Cable\)$'
    }
    foreach ($key in $patterns.Keys) {
        $flow = if ($key -eq 'source') { '1' } else { '0' }
        $prefix = '^SWD\\MMDEVAPI\\(\{0\.0\.' + $flow + '\.00000000\}\.\{[0-9a-f-]{36}\})$'
        $found = @(foreach ($device in $Devices) {
            if ($device.Status -eq 'OK' -and $device.FriendlyName -match $patterns[$key] -and
                $device.InstanceId -match $prefix) {
                $Matches[1]
            }
        })
        if ($found.Count -ne 1) { return }
        $ids[$key] = $found[0]
    }
    if ($ids.sink -ne $ids.inject) { return $ids }
}

function Test-VirtualAudio {
    while ($true) {
        $result = & (Join-Path $PSScriptRoot 'wd-doctor.exe') --check-virtual-audio
        if ($LASTEXITCODE -eq 0) { return }
        $reason = "Virtual audio setup failed. $result"
        $help = 'Press Win+R and run mmsys.cpl. On Playback and Recording, set your usual speakers or headset and microphone as both Default Device and Default Communication Device. Leave VAC and VB-CABLE free. Then click Retry.'
        if ([Windows.Forms.MessageBox]::Show("$reason`r`n`r`n$help", 'World Desktop - Virtual audio', 'RetryCancel') -ne 'Retry') {
            throw $reason
        }
    }
}

function Save-AudioPair($Pair, $Config) {
    $json = ConvertTo-Json -InputObject @($Pair) -Compress
    # Probe the candidate without replacing a working configuration on failure.
    $previous = $env:WD_AUDIO_DEVICES
    try {
        $env:WD_AUDIO_DEVICES = $json
        Test-VirtualAudio
    } finally {
        $env:WD_AUDIO_DEVICES = $previous
    }
    Set-Content -LiteralPath $Config -Encoding Ascii -Value $json
}

function Install-VerifiedDriver($Verified, $Name, $Purpose) {
    if (!$Verified.ContainsKey($Name)) { return }
    $file = $Verified[$Name]
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid') { throw "$Name - invalid signature ($($signature.Status))" }
    $text = "$Purpose`r`n`r`n$($signature.SignerCertificate.Subject)`r`n`r`nOpen the signed $Name installer?"
    if ([Windows.Forms.MessageBox]::Show($text, 'World Desktop', 'YesNo') -ne 'Yes') { return }
    $process = Start-Process -FilePath $file -WorkingDirectory (Split-Path -Parent $file) -Wait -PassThru
    if ($process.ExitCode -notin 0,3010,1641) { throw "$Name - exit code $($process.ExitCode)" }
    if ($process.ExitCode -ne 0) {
        [void][Windows.Forms.MessageBox]::Show("Restart Windows to finish installing $Name.", 'World Desktop')
    }
    return $true
}

function Install-HostDrivers($Verified) {
    $devices = @(Get-PnpDevice -PresentOnly | Where-Object Status -eq OK)
    $missing = [ordered]@{}
    if (!$env:WD_VDD_CLI -and !($devices.HardwareID -contains 'Root\Parsec\VDA')) {
        $missing['Parsec VDD'] = 'Second screen and tablet mode. Review the vendor license before installing.'
    }
    if (!(Get-Service ViGEmBus -ErrorAction SilentlyContinue)) {
        $missing['ViGEmBus'] = 'Virtual Xbox gamepads only. This driver was retired in 2023.'
    }
    if (!$env:WD_AUDIO_DEVICES) {
        if (!($devices.FriendlyName -match 'VB-Audio Virtual Cable')) {
            $missing['VB-CABLE'] = 'Virtual microphone (1 of 2 audio drivers). A restart may be needed.'
        }
        if (!($devices.FriendlyName -match '(^|\()Virtual Audio Cable( 4)?\)?$')) {
            $missing['VAC Lite'] = 'Isolated app output (2 of 2 audio drivers). VAC Lite is for private, non-commercial home use only.'
        }
    }
    $issues = @()
    $audioChanged = $false
    foreach ($name in $missing.Keys) {
        try {
            $installed = Install-VerifiedDriver $Verified $name $missing[$name]
            if ($installed -and $name -in 'VB-CABLE','VAC Lite') { $audioChanged = $true }
        }
        catch { $issues += $_.Exception.Message }
    }
    if (!$env:WD_AUDIO_DEVICES) {
        $pair = Get-AudioPair (Get-PnpDevice -Class AudioEndpoint -PresentOnly -ErrorAction SilentlyContinue)
        $config = Join-Path $PSScriptRoot 'extras\audio-devices.json'
        if ($pair) {
            $text = 'Dedicate Virtual Audio Cable to app output and VB-CABLE to microphone passthrough for World Desktop on this PC? Use only private cables, never your default playback or recording devices.'
            if ([Windows.Forms.MessageBox]::Show($text, 'World Desktop', 'YesNo') -eq 'Yes') {
                try { Save-AudioPair $pair $config }
                catch { $issues += $_.Exception.Message }
            }
        } elseif ($missing.Contains('VAC Lite') -or $missing.Contains('VB-CABLE')) {
            if ($audioChanged) {
                [void][Windows.Forms.MessageBox]::Show('Virtual audio needs both cables. Restart Windows and open World Desktop - Components from Start to finish setup.', 'World Desktop')
            }
        } else {
            $issues += 'No unique virtual cable pair. Restart and run World Desktop - Components or configure WD_AUDIO_DEVICES.'
        }
    }
    if ($issues.Count) { throw ($issues -join [Environment]::NewLine) }
}
