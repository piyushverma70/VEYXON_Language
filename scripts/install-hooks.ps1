$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $repoRoot
try {
    & git config --local core.hooksPath .githooks
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to configure local core.hooksPath."
    }
    Write-Host "Configured local Git hooks path to .githooks (pre-commit privacy check enabled)."
}
finally {
    Pop-Location
}
