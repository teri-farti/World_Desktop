# No elevation or driver installation. Supply a scratch directory to also test real downloads.
param([string]$DownloadTestDir)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -eq 'Desktop') { $env:PSModulePath = "$PSHOME\Modules" }
foreach ($script in 'download.ps1','components.ps1','drivers.ps1') {
    $tokens = $errors = $null
    [void][Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $script), [ref]$tokens, [ref]$errors)
    if ($errors) { throw $errors }
}
. (Join-Path $PSScriptRoot 'drivers.ps1')
function New-TestEndpoint($name, $flow, $id) {
    [pscustomobject]@{
        Status = 'OK'
        FriendlyName = $name
        InstanceId = "SWD\MMDEVAPI\{0.0.$flow.00000000}.{12345678-0000-0000-0000-00000000000$id}"
    }
}
$endpoints = @(
    New-TestEndpoint 'Line 1 (Virtual Audio Cable)' 0 1
    New-TestEndpoint 'CABLE Input (VB-Audio Virtual Cable)' 0 2
    New-TestEndpoint 'CABLE Output (VB-Audio Virtual Cable)' 1 3
    New-TestEndpoint 'CABLE In 16 Ch (VB-Audio Virtual Cable)' 0 4
    New-TestEndpoint 'Speakers (Realtek)' 0 5
    New-TestEndpoint 'Line 1 (Virtual Audio Cable)' 1 6
)
$pair = Get-AudioPair $endpoints
if (!$pair -or !$pair.sink.EndsWith('1}') -or !$pair.inject.EndsWith('2}') -or !$pair.source.EndsWith('3}')) {
    throw 'Wrong audio routing'
}
if (Get-AudioPair $endpoints[1..4]) { throw 'Accepted only one cable' }
if (Get-AudioPair ($endpoints + $endpoints[1])) { throw 'Accepted ambiguous playback endpoint' }
$endpoints[1].FriendlyName = 'Speakers (VB-Audio Virtual Cable)'
$endpoints[2].FriendlyName = 'Microphone (VB-Audio Virtual Cable)'
$localized = Get-AudioPair $endpoints
if ($localized.inject -ne $pair.inject -or $localized.sink -ne $pair.sink -or
    $localized.source -ne '{0.0.1.00000000}.{12345678-0000-0000-0000-000000000003}') {
    throw 'Failed to match localized endpoints by adapter and direction'
}
if (Get-AudioPair $endpoints[0,2,3,4,5]) { throw 'Accepted only the 16-channel input' }
if (Get-AudioPair ($endpoints + $endpoints[2])) { throw 'Accepted ambiguous capture endpoint' }
$endpoints[2].Status = 'Error'
if (Get-AudioPair $endpoints) { throw 'Accepted unavailable capture endpoint' }
Write-Host 'Audio routing and scripts OK'
function Test-AudioConfig {
    $config = [IO.Path]::GetTempFileName()
    $previous = $env:WD_AUDIO_DEVICES
    function Test-VirtualAudio {
        $candidate = ConvertFrom-Json -InputObject $env:WD_AUDIO_DEVICES
        if ($env:WD_AUDIO_DEVICES[0] -ne '[' -or $candidate.source -ne $pair.source) {
            throw 'Invalid audio probe input'
        }
        if ($reject) { throw 'Device reserved' }
    }
    try {
        $env:WD_AUDIO_DEVICES = 'previous'
        Set-Content -LiteralPath $config -Value 'existing'
        $reject = $true
        try {
            Save-AudioPair $pair $config
            throw 'Saved rejected audio pair'
        } catch {
            if ($_.Exception.Message -ne 'Device reserved') { throw }
        }
        if ((Get-Content -LiteralPath $config) -ne 'existing' -or $env:WD_AUDIO_DEVICES -ne 'previous') {
            throw 'Failed probe changed audio configuration'
        }
        $reject = $false
        Save-AudioPair $pair $config
        $saved = Get-Content -LiteralPath $config -Raw
        if ($saved[0] -ne '[' -or (ConvertFrom-Json -InputObject $saved).sink -ne $pair.sink -or
            $env:WD_AUDIO_DEVICES -ne 'previous') {
            throw 'Wrong audio configuration after retry'
        }
    } finally {
        $env:WD_AUDIO_DEVICES = $previous
        Remove-Item -LiteralPath $config
    }
}
Test-AudioConfig
Write-Host 'Audio probe, retry and configuration preservation OK'
# Exercise a corrupt cache and failed download without touching the network.
function Test-FailedDownload {
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
    $extras = New-Item -ItemType Directory -Path (Join-Path $scratch 'extras') -Force
    $script = Join-Path $scratch 'download.ps1'
    $attempts = [System.Collections.ArrayList]::new()
    function Invoke-WebRequest($Uri, $OutFile, $TimeoutSec, [switch]$UseBasicParsing) {
        [void]$attempts.Add($Uri)
        Set-Content -LiteralPath $OutFile -Value 'bad download'
    }
    function Start-Sleep($Seconds) {}
    try {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'download.ps1') -Destination $script
        $marker = Join-Path $extras 'ready-v2'
        Set-Content -LiteralPath $marker -Value 'Verified'
        $cache = Join-Path $extras 'vac471lite.zip'
        Set-Content -LiteralPath $cache -Value 'corrupt cache'
        $verified = @{stale = 'stale'}
        try {
            & $script -Verified $verified
            throw 'Unexpected download success'
        } catch {
            if ($_.Exception.Message -notmatch 'SHA-256 mismatch') { throw }
        }
        if ($verified.Count -or (Test-Path -LiteralPath $marker) -or
            !(Test-Path -LiteralPath (Join-Path $extras 'errors.log')) -or
            (Get-Content -LiteralPath $cache) -ne 'corrupt cache' -or
            @($attempts -match 'vac471lite.zip').Count -ne 3) {
            throw 'Invalid package was accepted or not retried'
        }
    } finally {
        if ((Split-Path -Parent (Resolve-Path -LiteralPath $scratch).Path) -eq [IO.Path]::GetTempPath().TrimEnd('\')) {
            Remove-Item -LiteralPath $scratch -Recurse -Force
        }
    }
}
Test-FailedDownload
Write-Host 'Failed downloads leave no completion marker'
if (!$DownloadTestDir) { return }

$folder = New-Item -ItemType Directory -Path $DownloadTestDir -Force
$script = Join-Path $folder.FullName 'download.ps1'
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'download.ps1') -Destination $script
$verified = @{}
& $script -Verified $verified
foreach ($key in 'USB','Parsec VDD','VB-CABLE','VAC Lite','ViGEmBus') {
    if ((Get-AuthenticodeSignature -LiteralPath $verified[$key]).Status -ne 'Valid') {
        throw "Untrusted $key"
    }
}
if (!(Test-Path -LiteralPath (Join-Path $folder 'extras\ready-v2'))) { throw 'No completion marker' }
Write-Host 'Verified downloads and signatures OK'
