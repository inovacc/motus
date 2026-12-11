<#
.SYNOPSIS
  Installs Motus (motus.exe) for the current Windows user from a GitHub release.
.DESCRIPTION
  Downloads motus.exe and its published SHA-256 from a release of inovacc/motus, compares them, puts the program
  in a folder of the user and puts that folder first on the user's PATH. Needs no administrator rights.
  A motus.exe that is running is never stopped: the script says where it runs and, with -UpdateRunning,
  puts the new program in its place, to be used once Motus is quit from its tray icon and started again.
.PARAMETER Version
  A release tag, such as v0.1.0. Not given: the latest release.
.PARAMETER InstallDir
  Where motus.exe goes. Not given: %LOCALAPPDATA%\Programs\Motus.
.PARAMETER NoPath
  Do not change the user's PATH.
.PARAMETER UpdateRunning
  Also put the new program in place of every motus.exe that is running from another folder (the old one is kept
  beside it as motus.exe.<date>.bak).
.PARAMETER Autostart
  Start Motus when you sign in to Windows (motus autostart on).
.EXAMPLE
  irm https://raw.githubusercontent.com/inovacc/motus/main/scripts/install.ps1 | iex
#>
[CmdletBinding()]
param(
    [string] $Version = '',
    [string] $InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Motus'),
    [switch] $NoPath,
    [switch] $UpdateRunning,
    [switch] $Autostart
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = 'inovacc/motus'

if (-not [Environment]::Is64BitOperatingSystem) { throw 'Motus needs 64-bit Windows.' }
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$api = if ($Version) { "https://api.github.com/repos/$repo/releases/tags/$Version" } else { "https://api.github.com/repos/$repo/releases/latest" }
$release = Invoke-RestMethod -Uri $api -Headers @{ 'User-Agent' = 'motus-install'; 'Accept' = 'application/vnd.github+json' }
$exe = $release.assets | Where-Object { $_.name -eq 'motus.exe' } | Select-Object -First 1
$sum = $release.assets | Where-Object { $_.name -eq 'motus.exe.sha256' } | Select-Object -First 1
if (-not $exe -or -not $sum) { throw "Release $($release.tag_name) of $repo has no motus.exe with its motus.exe.sha256." }

$temp = Join-Path ([IO.Path]::GetTempPath()) ("motus-install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temp | Out-Null
try {
    $downloaded = Join-Path $temp 'motus.exe'
    Invoke-WebRequest -Uri $exe.browser_download_url -OutFile $downloaded -UseBasicParsing
    $sumFile = Join-Path $temp 'motus.exe.sha256'
    Invoke-WebRequest -Uri $sum.browser_download_url -OutFile $sumFile -UseBasicParsing
    $published = ((Get-Content -Path $sumFile -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Path $downloaded -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($published -notmatch '^[0-9a-f]{64}$') { throw 'The published SHA-256 is not a SHA-256.' }
    if ($actual -ne $published) { throw "SHA-256 differs: downloaded $actual, published $published. Nothing was installed." }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $target = Join-Path $InstallDir 'motus.exe'
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    # A running program cannot be overwritten, but it can be renamed: the old file is kept beside the
    # new one and the running Motus goes on until it is quit.
    function Install-Over([string] $path) {
        if (Test-Path -LiteralPath $path) {
            try {
                Copy-Item -LiteralPath $downloaded -Destination $path -Force
                return
            } catch {
                Rename-Item -LiteralPath $path -NewName "motus.exe.$stamp.bak"
            }
        }
        Copy-Item -LiteralPath $downloaded -Destination $path -Force
    }
    try {
        Install-Over $target
    } catch {
        throw "Could not write $target. ($($_.Exception.Message))"
    }

    # Every motus.exe running now, by folder: a copy elsewhere keeps the old version until it is replaced.
    $running = @(Get-CimInstance Win32_Process -Filter "Name='motus.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.ExecutablePath } | Select-Object -ExpandProperty ExecutablePath | Sort-Object -Unique)
    $elsewhere = @($running | Where-Object { $_ -ne $target })
    # The program the running Motus is restarted from: one that now holds the new version.
    $restartFrom = if ($running -contains $target) { $target } else { $null }
    foreach ($path in $elsewhere) {
        if ($UpdateRunning) {
            try {
                Install-Over $path
                if (-not $restartFrom) { $restartFrom = $path }
                Write-Host "Put $($release.tag_name) in place of the running $path (the old file is kept as .bak)."
                Write-Host "  The PATH (and autostart, with -Autostart) point at ${target}; once the restart is done, $path is a second copy you may delete."
            } catch {
                Write-Warning "Could not replace the running $path. ($($_.Exception.Message))"
            }
        } else {
            Write-Warning "A Motus runs from $path, not from ${target}: it keeps its old version. Run this script with -UpdateRunning to replace it."
        }
    }
} finally {
    Remove-Item -Path $temp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $NoPath) {
    # First on the PATH, so an older motus.exe elsewhere (a Cargo build, an earlier install) does not answer instead.
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($userPath -split ';' | Where-Object { $_ })
    if ($parts.Count -eq 0 -or $parts[0] -ne $InstallDir) {
        $rest = @($parts | Where-Object { $_ -ne $InstallDir })
        [Environment]::SetEnvironmentVariable('Path', ((@($InstallDir) + $rest) -join ';'), 'User')
        Write-Host "Put $InstallDir first on your PATH. Open a new terminal for other programs to see it."
    }
    $env:Path = "$InstallDir;" + (($env:Path -split ';' | Where-Object { $_ -and $_ -ne $InstallDir }) -join ';')
    $answers = (Get-Command motus.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
    if ($answers -and $answers -ne $target) {
        Write-Warning "motus in a terminal is still $answers (the system PATH comes before the user's). Remove that copy, or call $target."
    }
}

if ($Autostart) {
    & $target autostart on
}

Write-Host "Motus $($release.tag_name) is installed: $target"
Write-Host "SHA-256 $actual"
if ($restartFrom) {
    # The new file is in place under the running one's name; the running Motus is asked to quit over its
    # control pipe, as Quit in its tray menu does, and the new one starts in its place.
    & $restartFrom restart
    if ($LASTEXITCODE -ne 0) {
        Write-Host 'Quit Motus from its tray icon and start it again (motus run) to use the new version.'
    }
} elseif ($running.Count -gt 0) {
    Write-Host 'A Motus is running: quit it from its tray icon and start it again (motus run) to use the new version.'
}
# What starts at sign-in is read from the Run key itself, not from the switches of this run (Planchet, 0.2.2).
$atSignIn = (Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name Motus -ErrorAction SilentlyContinue).Motus
if ($atSignIn) {
    Write-Host "Motus starts when you sign in: $atSignIn"
} else {
    Write-Host 'Motus does not start by itself when you sign in: motus autostart on, or run this with -Autostart.'
}
Write-Host 'Next: motus doctor, then motus run. The platform credential: docs/CREDENTIAL.md in the repository.'
