param(
    [string]$Command = "test",
    [string]$Target = "all"
)
$ErrorActionPreference = "Stop"
python "$PSScriptRoot\build.py" $Command $Target
exit $LASTEXITCODE
