# test.ps1 — run the full GUDEA test suite.
#
# Usage:
#   powershell -File scripts/test.ps1
#   pwsh scripts/test.ps1
#
# Runs `cargo test --workspace`, prints the complete output, then prints a
# per-crate summary of the harness "test result:" lines. Exits nonzero when
# any test (or the build) fails.

$repoRoot = Split-Path -Parent $PSScriptRoot

Push-Location $repoRoot
try {
    Write-Host "==> cargo test --workspace" -ForegroundColor Cyan
    $output = @(& cargo test --workspace 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
}
finally {
    Pop-Location
}

# Print the full cargo/test output as-is.
foreach ($line in $output) {
    Write-Host $line
}

# Collect the "test result:" lines, attributed to the crate binary or
# doc-test target they belong to.
Write-Host ""
Write-Host "==> Test summary (per crate)" -ForegroundColor Cyan
$context = ""
$found = $false
foreach ($line in $output) {
    if ($line -match '^\s*Running\s+.*\((.+)\)') {
        # Binary under test, e.g. target\debug\deps\gudea_dom-1a2b3c4d5e.exe
        $name = Split-Path -Leaf $Matches[1]
        $name = $name -replace '-[0-9a-f]{8,}(\.exe)?$', ''
        $context = $name
    }
    elseif ($line -match '^\s*Doc-tests\s+(\S+)') {
        $context = "$($Matches[1]) (doc-tests)"
    }
    if ($line -match 'test result:') {
        $found = $true
        $result = $line.Trim()
        if ($context -ne "") {
            Write-Host ("{0}: {1}" -f $context, $result)
        }
        else {
            Write-Host $result
        }
    }
}
if (-not $found) {
    Write-Host "(no 'test result:' lines were produced)"
}

Write-Host ""
if ($exitCode -eq 0) {
    Write-Host "TESTS: PASS (cargo test --workspace)" -ForegroundColor Green
    exit 0
}
else {
    Write-Host "TESTS: FAIL (cargo test --workspace exited with code $exitCode)" -ForegroundColor Red
    exit $exitCode
}
