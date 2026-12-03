<#
.SYNOPSIS
  Installs Motus (motus.exe) for the current Windows user from a GitHub release.
.DESCRIPTION
  Downloads motus.exe and its published SHA-256 from a release of inovacc/motus, compares them, puts the program
  in a folder of the user and adds that folder to the user's PATH. Needs no administrator rights.
.PARAMETER Version
  A release tag, such as v0.1.0. Not given: the latest release.
.PARAMETER InstallDir
  Where motus.exe goes. Not given: %LOCALAPPDATA%\Programs\Motus.
.PARAMETER NoPath
  Do not change the user's PATH.
.EXAMPLE
  irm https://raw.githubusercontent.com/inovacc/motus/main/scripts/install.ps1 | iex
#>
[CmdletBinding()]
param(
    [string] $Version = '',
    [string] $InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Motus'),
    [switch] $NoPath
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
    try {
        Copy-Item -Path $downloaded -Destination $target -Force
    } catch {
        throw "Could not write $target. If Motus is running, quit it from its tray icon and run this again. ($($_.Exception.Message))"
    }
} finally {
    Remove-Item -Path $temp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $NoPath) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($userPath -split ';' | Where-Object { $_ })
    if ($parts -notcontains $InstallDir) {
        [Environment]::SetEnvironmentVariable('Path', (($parts + $InstallDir) -join ';'), 'User')
        $env:Path = "$env:Path;$InstallDir"
        Write-Host "Added $InstallDir to your PATH. Open a new terminal for other programs to see it."
    }
}

Write-Host "Motus $($release.tag_name) is installed: $target"
Write-Host "SHA-256 $actual"
Write-Host 'Next: motus doctor, then motus run. The platform credential: docs/CREDENTIAL.md in the repository.'
