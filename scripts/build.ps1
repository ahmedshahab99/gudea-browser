# build.ps1 — build the entire GUDEA workspace.
#
# Usage:
#   powershell -File scripts/build.ps1
#   pwsh scripts/build.ps1
#
# Runs `cargo build --workspace`, echoes a clear PASS/FAIL banner, and exits
# with a nonzero code when the build fails.

$repoRoot = Split-Path -Parent $PSScriptRoot

Push-Location $repoRoot
try {
    Write-Host "==> cargo build --workspace" -ForegroundColor Cyan
    & cargo build --workspace
    $exitCode = $LASTEXITCODE
}
finally {
    Pop-Location
}

if ($exitCode -eq 0) {
    Write-Host "BUILD: PASS (cargo build --workspace)" -ForegroundColor Green
    exit 0
}
else {
    Write-Host "BUILD: FAIL (cargo build --workspace exited with code $exitCode)" -ForegroundColor Red
    exit $exitCode
}
