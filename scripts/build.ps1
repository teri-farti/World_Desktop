param([string]$Target = 'windows')
$ErrorActionPreference = 'Stop'
python "$PSScriptRoot/build.py" $Target
exit $LASTEXITCODE
