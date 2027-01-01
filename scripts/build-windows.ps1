# Production build for Windows: runs every test, and only then builds
#   dist\TidyDeps.exe       the app
#   dist\tidydeps-cli.exe   the same program with a console, for terminals
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# CI uses this script too, so a local build and a release go through the same checks.
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)

function Invoke-Cargo {
    & cargo @args
    if ($LASTEXITCODE -ne 0) {
        Write-Host "`ncargo $args failed. No production build was made." -ForegroundColor Red
        exit 1
    }
}

# A failed run must not leave an older build behind that looks like this one.
New-Item -ItemType Directory -Force dist | Out-Null
foreach ($f in "TidyDeps.exe", "tidydeps-cli.exe") {
    if (Test-Path "dist\$f") { Remove-Item "dist\$f" -Force }
}

# Release mode, so the tests run on the same kind of build that ships.
Invoke-Cargo test --release --locked

# The console version first, so target\release ends up holding the real app.
Invoke-Cargo build --release --locked --features console
Copy-Item target\release\tidydeps.exe dist\tidydeps-cli.exe
Invoke-Cargo build --release --locked
Copy-Item target\release\tidydeps.exe dist\TidyDeps.exe

Write-Host "`nAll tests passed. Built:" -ForegroundColor Green
Get-Item dist\TidyDeps.exe, dist\tidydeps-cli.exe | ForEach-Object { "  {0}  {1:N1} MB" -f $_.FullName, ($_.Length / 1MB) }
