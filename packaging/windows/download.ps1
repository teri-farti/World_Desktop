# Download only. Never import certificates or execute a driver installer here.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$extras = Join-Path $PSScriptRoot 'extras'
New-Item -ItemType Directory -Force -Path $extras | Out-Null
$packages = @(
    @{
        Url = 'https://dl.google.com/android/repository/platform-tools_r37.0.3-win.zip'
        Hash = '89D108360A3BF2924D3BEA837239EDACCC22FD6FF5BEFD3787C4348A9FE4F09D'
        Folder = '.'
    }
    @{
        Url = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
        Hash = 'BC44E8974191A5A2427D6C979E2DAB08DBB09925F3F435DFA2F0BA3E45B6EB90'
        Folder = 'VB-CABLE'
    }
    @{
        Url = 'https://github.com/MolotovCherry/virtual-display-rs/releases/download/v0.3.1/virtual-desktop-driver-installer-x64.zip'
        Hash = 'B3E3A5AB9B49BD56A7E753120CDDB1D913479BC5C0DFA781C3D43392DDE2FB75'
        Folder = 'Display'
    }
    @{
        Url = 'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe'
        Hash = '89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A'
    }
)
$failures = @()
foreach ($package in $packages) {
    $file = Join-Path $extras ($package.Url.Split('/')[-1])
    $temp = Join-Path $extras ([IO.Path]::GetRandomFileName())
    try {
        if (!(Test-Path -LiteralPath $file -PathType Leaf) -or
            (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $package.Hash) {
            Invoke-WebRequest -UseBasicParsing -Uri $package.Url -OutFile $temp -TimeoutSec 90
            if ((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash -ne $package.Hash) {
                throw 'SHA-256 mismatch'
            }
            Move-Item -LiteralPath $temp -Destination $file -Force
        }
        if ($package.Folder) {
            Expand-Archive -LiteralPath $file -DestinationPath (Join-Path $extras $package.Folder) -Force
        }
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
Set-Content -LiteralPath (Join-Path $extras 'ready-v1') -Value 'Verified'
