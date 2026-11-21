# audit.ps1 — dependency policy audit for GUDEA.
#
# Usage:
#   powershell -File scripts/audit.ps1
#   pwsh scripts/audit.ps1
#
# Runs `cargo deny check` (policy + advisory + license + source audit using
# deny.toml) and `cargo audit` (RustSec advisory database) when those tools
# are installed. If a tool is missing this script prints the exact install
# command and exits 0 with a warning — it never installs anything itself.
# It exits nonzero only when an audit that actually ran failed.

$repoRoot = Split-Path -Parent $PSScriptRoot

$haveDeny = $null -ne (Get-Command cargo-deny -ErrorAction SilentlyContinue)
$haveAudit = $null -ne (Get-Command cargo-audit -ErrorAction SilentlyContinue)
$failed = $false

Push-Location $repoRoot
try {
    if ($haveDeny) {
        Write-Host "==> cargo deny check" -ForegroundColor Cyan
        & cargo deny check
        if ($LASTEXITCODE -ne 0) {
            Write-Host "AUDIT: FAIL (cargo deny check exited with code $LASTEXITCODE)" -ForegroundColor Red
            $failed = $true
        }
    }

    if ($haveAudit) {
        Write-Host "==> cargo audit" -ForegroundColor Cyan
        & cargo audit
        if ($LASTEXITCODE -ne 0) {
            Write-Host "AUDIT: FAIL (cargo audit exited with code $LASTEXITCODE)" -ForegroundColor Red
            $failed = $true
        }
    }
}
finally {
    Pop-Location
}

if (-not $haveDeny -or -not $haveAudit) {
    Write-Warning "Some audit tools are not installed; those checks were skipped."
    if (-not $haveDeny) {
        Write-Host "cargo-deny is not installed." -ForegroundColor Yellow
        Write-Host "  install with: cargo install cargo-deny"
    }
    if (-not $haveAudit) {
        Write-Host "cargo-audit is not installed." -ForegroundColor Yellow
        Write-Host "  install with: cargo install cargo-audit"
    }
}

if ($failed) {
    Write-Host "AUDIT: FAIL (see output above)" -ForegroundColor Red
    exit 1
}

Write-Host "AUDIT: PASS (all checks that ran succeeded)" -ForegroundColor Green
exit 0
