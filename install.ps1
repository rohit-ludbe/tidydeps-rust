# Installs the latest TidyDeps for Windows, for the current user (no admin needed).
#
#   irm https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/install.ps1 | iex
#
# Puts TidyDeps.exe (the app) and tidydeps-cli.exe (the terminal command) in
# %LOCALAPPDATA%\Programs\TidyDeps, adds a Start menu shortcut, and adds that folder
# to your user PATH. Every file is checked against the SHA-256 published with the
# release before it's installed.
#
# Downloads made by PowerShell carry no "from the internet" mark, so neither the
# browser nor SmartScreen blocks the (not yet code-signed) exe.
#
# Options, as environment variables:
#   TIDYDEPS_INSTALL_DIR       install somewhere else
#   TIDYDEPS_NO_MODIFY_PATH=1  leave PATH alone
#   TIDYDEPS_NO_SHORTCUT=1     no Start menu shortcut

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes Invoke-WebRequest many times slower
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$base = 'https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download'
$dir = if ($env:TIDYDEPS_INSTALL_DIR) { $env:TIDYDEPS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\TidyDeps' }

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'TidyDeps for Windows is built for 64-bit Windows only.'
}

Write-Host 'Finding the latest TidyDeps...'
$version = (Invoke-RestMethod "$base/latest.json" -UseBasicParsing).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "Unexpected version '$version' in latest.json." }

# "<sha256>  <file>" per line, published with each release.
$sums = @{}
foreach ($line in ((Invoke-WebRequest "$base/SHA256SUMS.txt" -UseBasicParsing).Content -split "`n")) {
    if ($line -match '^([0-9a-fA-F]{64})\s+\*?(\S+)\s*$') { $sums[$Matches[2]] = $Matches[1].ToLower() }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("tidydeps-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $files = [ordered]@{
        'TidyDeps.exe'     = 'TidyDeps.exe'
        'tidydeps-cli.exe' = 'tidydeps-cli.exe'
    }
    foreach ($remote in $files.Keys) {
        if (-not $sums.Contains($remote)) { throw "No published checksum for $remote." }
        Write-Host "Downloading $remote..."
        $path = Join-Path $tmp $files[$remote]
        Invoke-WebRequest "$base/$remote" -OutFile $path -UseBasicParsing
        $hash = (Get-FileHash $path -Algorithm SHA256).Hash.ToLower()
        if ($hash -ne $sums[$remote]) { throw "Checksum mismatch for $remote. Nothing was installed." }
    }

    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    foreach ($name in $files.Values) {
        $target = Join-Path $dir $name
        # A running exe can't be overwritten but can be renamed: move it aside first.
        if (Test-Path $target) {
            $old = "$target.old"
            Remove-Item $old -Force -ErrorAction SilentlyContinue
            Move-Item $target $old -Force
        }
        Move-Item (Join-Path $tmp $name) $target -Force
        Remove-Item "$target.old" -Force -ErrorAction SilentlyContinue
    }
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $env:TIDYDEPS_NO_SHORTCUT) {
    $lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'TidyDeps.lnk'
    $shell = New-Object -ComObject WScript.Shell
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = Join-Path $dir 'TidyDeps.exe'
    $s.WorkingDirectory = $dir
    $s.Save()
}

if (-not $env:TIDYDEPS_NO_MODIFY_PATH) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($userPath -split ';' | Where-Object { $_ })
    if ($parts -notcontains $dir) {
        [Environment]::SetEnvironmentVariable('Path', (($parts + $dir) -join ';'), 'User')
        $env:Path = "$env:Path;$dir"
        Write-Host "Added $dir to your PATH (new terminals pick it up)."
    }
}

Write-Host "Installed TidyDeps $version in $dir"
Write-Host 'Open it from the Start menu, or run: tidydeps-cli --help'
