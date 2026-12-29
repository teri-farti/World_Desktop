# Download only. Never import certificates or execute a driver installer here.
param([hashtable]$Verified = @{})
# A PowerShell 7 parent can pass a module path incompatible with Windows PowerShell.
if ($PSVersionTable.PSEdition -eq 'Desktop') { $env:PSModulePath = "$PSHOME\Modules" }
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$extras = Join-Path $PSScriptRoot 'extras'
New-Item -ItemType Directory -Force -Path $extras | Out-Null
$ready = Join-Path $extras 'ready-v2'
foreach ($marker in $ready, (Join-Path $extras 'ready-v1')) {
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
}
$packages = @(
    @{
        Name = 'USB'
        Url = 'https://dl.google.com/android/repository/platform-tools_r37.0.3-win.zip'
        Hash = '89D108360A3BF2924D3BEA837239EDACCC22FD6FF5BEFD3787C4348A9FE4F09D'
        Folder = '.'
        Entry = 'platform-tools\adb.exe'
        EntryHash = 'BAE5CE98846B19CAA74A34900850CAA8B21D01976932B2AD83BAEB5DE5651AEE'
    }
    @{
        Name = 'VB-CABLE'
        Url = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
        Hash = 'BC44E8974191A5A2427D6C979E2DAB08DBB09925F3F435DFA2F0BA3E45B6EB90'
        Folder = 'VB-CABLE'
        Entry = 'VB-CABLE\VBCABLE_Setup_x64.exe'
        EntryHash = '734C35DFA6D98F48782A451633CEB471166EC70D60482FD89A1123D0EE3C4F41'
    }
    @{
        Name = 'VAC Lite'
        Url = 'https://software.muzychenko.net/freeware/vac471lite.zip'
        Hash = '1ED42A7E763BF6237438FB62191AE88B2922F014B37658B29D7801D72C9D5357'
        Folder = 'VAC-Lite'
        Entry = 'VAC-Lite\setup64.exe'
        EntryHash = '5D5CAE815DF9EA895C8E7EEF48FD361803D8827C7C941B30642F53AEAA10CFFB'
    }
    @{
        Name = 'Parsec VDD'
        Url = 'https://builds.parsec.app/vdd/parsec-vdd-0.45.0.0.exe'
        Hash = 'E23332448FDAF5AA017CB308DB5EF6855FAC526A7DED05D80C039404126D5362'
    }
    @{
        Name = 'ViGEmBus'
        Url = 'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe'
        Hash = '89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A'
    }
)
$failures = @()
$Verified.Clear()
foreach ($package in $packages) {
    $file = Join-Path $extras ($package.Url.Split('/')[-1])
    $temp = Join-Path $extras ([IO.Path]::GetRandomFileName())
    try {
        if (!(Test-Path -LiteralPath $file -PathType Leaf) -or
            (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $package.Hash) {
            for ($attempt = 1; $attempt -le 3; $attempt++) {
                try {
                    Write-Host "Downloading $($package.Name) ($attempt/3)"
                    Invoke-WebRequest -UseBasicParsing -Uri $package.Url -OutFile $temp -TimeoutSec 90
                    if ((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash -ne $package.Hash) {
                        throw 'SHA-256 mismatch'
                    }
                    break
                } catch {
                    if ($attempt -eq 3) { throw }
                    Start-Sleep -Seconds $attempt
                }
            }
            Move-Item -LiteralPath $temp -Destination $file -Force
        }
        $entry = $file
        if ($package.Folder) {
            Expand-Archive -LiteralPath $file -DestinationPath (Join-Path $extras $package.Folder) -Force
            $entry = Join-Path $extras $package.Entry
            if (!(Test-Path -LiteralPath $entry -PathType Leaf)) { throw "Missing $entry" }
            if ($package.EntryHash -and (Get-FileHash -LiteralPath $entry -Algorithm SHA256).Hash -ne $package.EntryHash) {
                throw 'Extracted executable SHA-256 mismatch'
            }
        }
        if ($package.Name -eq 'USB') {
            & $entry version | Out-Null
            if ($LASTEXITCODE) { throw 'adb version failed' }
        }
        $Verified[$package.Name] = $entry
        Write-Output "Verified $file"
    } catch {
        $failures += "$file - $($_.Exception.Message)"
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}
if ($failures.Count) {
    $failures | Set-Content -LiteralPath (Join-Path $extras 'errors.log')
    throw ($failures -join [Environment]::NewLine)
}
Remove-Item -LiteralPath (Join-Path $extras 'errors.log') -ErrorAction SilentlyContinue
Set-Content -LiteralPath $ready -Value 'Verified'
