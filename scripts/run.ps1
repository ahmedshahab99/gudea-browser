# run.ps1 — passthrough to the GUDEA command-line front end.
#
# Usage:
#   powershell -File scripts/run.ps1 -- --version
#   pwsh scripts/run.ps1 parse tests\fixtures\sample.html
#
# Everything after the script name is forwarded verbatim to:
#   cargo run -q -p gudea-browser -- <args>
# The CLI's exit code is preserved.

$repoRoot = Split-Path -Parent $PSScriptRoot

Push-Location $repoRoot
try {
    & cargo run -q -p gudea-browser -- @args
    $exitCode = $LASTEXITCODE
}
finally {
    Pop-Location
}

exit $exitCode
