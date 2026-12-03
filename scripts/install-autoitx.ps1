param(
    [string] $InstallRoot = (Join-Path $env:LOCALAPPDATA 'Motus\AutoItX\3.3.18.0')
)

$ErrorActionPreference = 'Stop'
$sourceUrl = 'https://www.autoitscript.com/autoit3/files/archive/autoit/autoit-v3.3.18.0.zip'
$archiveSha256 = 'CEB666A993A9F62621C3A0D4EE602774B2E7F543DE1F08EC0380632EE3F89BEB'
$x86Sha256 = 'F6EAF5F179759A42B330AF96B822DE259437A8DFE7A241576D8F70B558ED8627'
$x64Sha256 = '5330DEBD46771F496F32D951DC933EDDA75498D7A929D3CA57494D8646E8DB8E'
$archivePath = Join-Path $env:TEMP 'motus-autoitx-3.3.18.0.zip'

Invoke-WebRequest -Uri $sourceUrl -OutFile $archivePath
$archiveHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash
if ($archiveHash -ne $archiveSha256) {
    throw "AutoItX archive SHA-256 mismatch. Expected $archiveSha256, got $archiveHash"
}

[System.IO.Directory]::CreateDirectory($InstallRoot) | Out-Null
$archive = [System.IO.Compression.ZipFile]::OpenRead($archivePath)
try {
    foreach ($item in @(
        @{ Entry = 'install/AutoItX/AutoItX3.dll'; Name = 'AutoItX3.dll'; Hash = $x86Sha256 },
        @{ Entry = 'install/AutoItX/AutoItX3_x64.dll'; Name = 'AutoItX3_x64.dll'; Hash = $x64Sha256 }
    )) {
        $entry = $archive.GetEntry($item.Entry)
        if ($null -eq $entry) {
            throw "AutoItX archive is missing $($item.Entry)"
        }
        $destination = Join-Path $InstallRoot $item.Name
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destination, $true)
        $dllHash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash
        if ($dllHash -ne $item.Hash) {
            Remove-Item -LiteralPath $destination -Force
            throw "AutoItX DLL SHA-256 mismatch for $($item.Name). Expected $($item.Hash), got $dllHash"
        }
    }
}
finally {
    $archive.Dispose()
}

$dllName = if ([Environment]::Is64BitProcess) { 'AutoItX3_x64.dll' } else { 'AutoItX3.dll' }
$dllPath = Join-Path $InstallRoot $dllName
[Environment]::SetEnvironmentVariable('MOTUS_AUTOITX_DLL', $dllPath, 'User')
$env:MOTUS_AUTOITX_DLL = $dllPath
Write-Output "Installed verified AutoItX 3.3.18.0 at $dllPath"
