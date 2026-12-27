param([ValidateRange(1,65535)][int]$Port = 7777)
$ErrorActionPreference = 'Stop'
adb reverse "tcp:$Port" "tcp:$Port"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Write-Host "USB 127.0.0.1:$Port"
