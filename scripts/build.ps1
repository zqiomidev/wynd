# build.ps1 - Wynd build, gate, package and deploy script (PowerShell 5+, Windows)
#
# Usage (run from anywhere):
#   .\scripts\build.ps1                          # debug build + fmt/clippy/test gates
#   .\scripts\build.ps1 -Release                 # release build + gates
#   .\scripts\build.ps1 -Package                 # release + gates + portable package in dist\
#   .\scripts\build.ps1 -Install                 # release + gates + deploy to default dir
#   .\scripts\build.ps1 -Install -DeployDir D:\My\Wynd
#                                                # deploy to a custom directory
#   .\scripts\build.ps1 -Install -NoShortcuts    # deploy without desktop/start-menu links
#   .\scripts\build.ps1 -SkipChecks              # build only, skip fmt/clippy/test
#
# Execution policy: set once with
#   Set-ExecutionPolicy -Scope CurrentUser RemoteSigned
# or bypass for a single run with
#   powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1
#
# Project name, version, description and executable names are read from
# Cargo.toml / cargo metadata; this script owns no hardcoded product metadata.
#
# Note: this script is intentionally ASCII-only so PowerShell 5 parses it
# correctly regardless of system codepage (no UTF-8 BOM dependency).

param(
    [switch]$Release,
    [switch]$SkipChecks,
    [switch]$Package,
    [switch]$Install,
    [string]$DeployDir = '',
    [switch]$NoShortcuts
)

$ErrorActionPreference = 'Continue'
# This script lives in <repo>\scripts, so the repo root is one level up.
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $root

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error 'cargo not found; install the Rust toolchain and ensure it is on PATH.'
    exit 1
}

if ($Package) { $Release = $true }
if ($Install) { $Release = $true }

$profile = if ($Release) { 'release' } else { 'debug' }
$buildArgs = @('build', '--workspace')
if ($Release) { $buildArgs += '--release' }

function Fail($code) {
    Write-Host ('!! build failed, exit code ' + $code) -ForegroundColor Red
    exit $code
}

function Get-ProjectMeta {
    $raw = & cargo metadata --no-deps --format-version 1 --quiet
    if ($LASTEXITCODE -ne 0) { Fail $LASTEXITCODE }
    $m = ($raw -join "`n") | ConvertFrom-Json
    $pkg = $m.packages | Where-Object { $_.name -eq 'wynd_core' } | Select-Object -First 1
    if (-not $pkg) {
        Write-Error 'wynd_core package missing from cargo metadata'
        exit 1
    }
    $name = $m.metadata.project.name
    if (-not $name) { $name = $pkg.name }
    $binOf = {
        param($crate)
        $p = $m.packages | Where-Object { $_.name -eq $crate } | Select-Object -First 1
        $t = $p.targets | Where-Object { $_.kind -contains 'bin' } | Select-Object -First 1
        return $t.name
    }
    return @{
        Name        = $name
        Version     = $pkg.version
        Description = $pkg.description
        Repository  = $pkg.repository
        CliExe      = (& $binOf 'wynd_cli') + '.exe'
        DaemonExe   = (& $binOf 'wynd_daemon') + '.exe'
        GuiExe      = (& $binOf 'wynd_gui') + '.exe'
    }
}

$project = Get-ProjectMeta

Write-Host ('==> building workspace (' + $profile + ')') -ForegroundColor Cyan
& cargo @buildArgs
if ($LASTEXITCODE -ne 0) { Fail $LASTEXITCODE }

if (-not $SkipChecks) {
    Write-Host '==> cargo fmt --check' -ForegroundColor Cyan
    & cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { Fail $LASTEXITCODE }

    Write-Host '==> cargo clippy (-D warnings)' -ForegroundColor Cyan
    & cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { Fail $LASTEXITCODE }

    Write-Host '==> cargo test' -ForegroundColor Cyan
    & cargo test --workspace
    if ($LASTEXITCODE -ne 0) { Fail $LASTEXITCODE }
}

$binDir = Join-Path $root ("target\" + $profile)
Write-Host '==> built binaries:' -ForegroundColor Green
Get-ChildItem (Join-Path $binDir '*.exe') -ErrorAction SilentlyContinue |
    ForEach-Object { Write-Host ('    ' + $_.Name) }

# Validate that all three executables were produced before packaging/deploying.
foreach ($f in @($project.CliExe, $project.DaemonExe, $project.GuiExe)) {
    if (-not (Test-Path (Join-Path $binDir $f))) {
        Fail "Missing build output: $f"
    }
}

if ($Package) {
    $version = $project.Version
    $distRoot = Join-Path $root 'dist'
    $pkgDir = Join-Path $distRoot $project.Name

    Write-Host ('==> packaging portable build v' + $version) -ForegroundColor Cyan
    Remove-Item $pkgDir -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($d in @('bin', 'data', 'share')) {
        New-Item -ItemType Directory -Force -Path (Join-Path $pkgDir $d) | Out-Null
    }

    # Only the CLI goes in bin\ (so PATH gives a bare `wynd` command);
    # the daemon and GUI live at the portable root.
    Copy-Item (Join-Path $binDir $project.CliExe)    (Join-Path $pkgDir 'bin') -Force
    Copy-Item (Join-Path $binDir $project.DaemonExe) $pkgDir -Force
    Copy-Item (Join-Path $binDir $project.GuiExe)    $pkgDir -Force
    Copy-Item (Join-Path $root 'README.md')          $pkgDir -Force
    if (Test-Path (Join-Path $root 'LICENSE')) {
        Copy-Item (Join-Path $root 'LICENSE')        $pkgDir -Force
    }

    # Zip root must contain the package folder itself.
    $zipName = $project.Name + '-' + $version + '.zip'
    $zip = Join-Path $distRoot $zipName
    Remove-Item $zip -Force -ErrorAction SilentlyContinue
    Compress-Archive -Path $pkgDir -DestinationPath $zip -CompressionLevel Optimal
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    "$hash  $zipName" | Set-Content ($zip + '.sha256') -Encoding ascii

    Write-Host ('    dir: ' + $pkgDir) -ForegroundColor Green
    Write-Host ('    zip: ' + $zip) -ForegroundColor Green
    Write-Host ('    sha256: ' + $hash) -ForegroundColor Green
}

if ($Install) {
    if (-not $DeployDir) {
        $DeployDir = Join-Path 'D:\Apps\Dev' $project.Name
    }
    $deploy = $DeployDir
    $ico = Join-Path $root 'crates\gui\assets\app.ico'
    Write-Host ('==> deploying ' + $project.Name) -ForegroundColor Cyan
    Write-Host ('    from: ' + $binDir)
    Write-Host ('      to: ' + $deploy)

    if (-not (Test-Path $ico)) {
        Write-Error "Missing icon: $ico"
        exit 1
    }

    # Stop stale processes only when redeploying into the same folder.
    $procNames = @(
        ($project.DaemonExe -replace '\.exe$', ''),
        ($project.GuiExe -replace '\.exe$', '')
    )
    $running = Get-Process -Name $procNames -ErrorAction SilentlyContinue
    if ($running) {
        Write-Host ('==> stopping running ' + $project.Name + ' processes for a clean update...') -ForegroundColor Yellow
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 400
    }

    # Layout: bin\ holds only the CLI; daemon + GUI live at the portable root.
    foreach ($d in @($deploy, (Join-Path $deploy 'bin'), (Join-Path $deploy 'data'), (Join-Path $deploy 'share'))) {
        New-Item -ItemType Directory -Force -Path $d | Out-Null
    }
    Copy-Item (Join-Path $binDir $project.CliExe)    (Join-Path $deploy ('bin\' + $project.CliExe)) -Force
    Copy-Item (Join-Path $binDir $project.DaemonExe) (Join-Path $deploy $project.DaemonExe) -Force
    Copy-Item (Join-Path $binDir $project.GuiExe)    (Join-Path $deploy $project.GuiExe) -Force
    Copy-Item (Join-Path $root 'README.md')          (Join-Path $deploy 'README.md') -Force
    if (Test-Path (Join-Path $root 'LICENSE')) {
        Copy-Item (Join-Path $root 'LICENSE')        (Join-Path $deploy 'LICENSE') -Force
    }

    if (-not $NoShortcuts) {
        # Desktop + per-user Start Menu shortcuts pointing at the GUI, with the
        # deploy root as working dir so the portable data\ layout resolves.
        try {
            $ws = New-Object -ComObject WScript.Shell
            $desktop = [Environment]::GetFolderPath('Desktop')
            $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
            foreach ($p in @((Join-Path $desktop ($project.Name + '.lnk')), (Join-Path $startMenu ($project.Name + '.lnk')))) {
                $lnk = $ws.CreateShortcut($p)
                $lnk.TargetPath       = Join-Path $deploy $project.GuiExe
                $lnk.Arguments        = ''
                $lnk.WorkingDirectory = $deploy
                $lnk.Description      = $project.Description
                $lnk.IconLocation     = "$ico,0"
                $lnk.Save()
                Write-Host ('    shortcut: ' + $p)
            }
        } catch {
            Write-Host ('!! shortcut creation failed (non-fatal): ' + $_.Exception.Message) -ForegroundColor Yellow
        }
    }

    Write-Host ('    GUI: ' + (Join-Path $deploy $project.GuiExe)) -ForegroundColor Green
    Write-Host ('    CLI: ' + (Join-Path $deploy ('bin\' + $project.CliExe))) -ForegroundColor Green
    Write-Host ('    For a bare `wynd` command, run: ' + (Join-Path $deploy ('bin\' + $project.CliExe)) + ' env install')
}

Write-Host '==> done' -ForegroundColor Green
exit 0
