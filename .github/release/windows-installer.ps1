[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PortableZip,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$WixBin = (Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'WiX Toolset v3.14\bin')
)
$ErrorActionPreference = 'Stop'
foreach ($tool in 'candle.exe','light.exe') {
    $version = (Get-Item -LiteralPath (Join-Path $WixBin $tool)).VersionInfo
    if ($version.FileMajorPart -ne 3 -or $version.FileMinorPart -ne 14) { throw "Expected WiX 3.14 for $tool, found $($version.FileVersion)" }
}

$app = Join-Path $PSScriptRoot '../../apps/windows'
$zip = (Resolve-Path -LiteralPath $PortableZip).Path
& (Join-Path $app 'installer/build.ps1') -PortableZip $zip -OutputDirectory $OutputDirectory -WixBin $WixBin
$msi = (Resolve-Path -LiteralPath (Join-Path $OutputDirectory 'JarvisLine-Windows-x64-Setup.msi')).Path

# Administrative extraction reads the MSI payload without registering a local installation.
$temp = [IO.Path]::GetTempPath()
$work = [IO.Directory]::CreateDirectory((Join-Path $temp ("jarvis-msi-check-" + [guid]::NewGuid()))).FullName
try {
    $image = Join-Path $work 'image'
    $proc = Start-Process msiexec.exe -ArgumentList ('/a "{0}" /qn /norestart TARGETDIR="{1}"' -f $msi,$image) -WindowStyle Hidden -Wait -PassThru
    if ($proc.ExitCode -ne 0) { throw "MSI administrative extraction returned $($proc.ExitCode)" }
    $installed = Join-Path $image 'Programs/Jarvis Line'
    $expanded = Join-Path $work 'portable'
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $expanded)
    $payload = (Get-Item -LiteralPath (Join-Path $expanded 'JarvisLine-windows-x86_64')).FullName
    $files = @(Get-ChildItem -LiteralPath $payload -File -Recurse -Force)
    if ($files.Count -ne @(Get-ChildItem -LiteralPath $installed -File -Recurse -Force).Count) { throw 'MSI and ZIP file counts differ' }
    foreach ($file in $files) {
        $relative = [IO.Path]::GetRelativePath($payload, $file.FullName)
        $actual = (Get-FileHash -LiteralPath (Join-Path $installed $relative) -Algorithm SHA256).Hash
        if ($actual -ne (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash) { throw "MSI file differs from portable ZIP: $relative" }
    }
    Write-Host "Verified all $($files.Count) MSI payload files against the portable ZIP."
} finally {
    $path = [IO.Path]::GetFullPath($work)
    if ([IO.Path]::GetDirectoryName($path) -eq $temp.TrimEnd('\') -and [IO.Path]::GetFileName($path) -like 'jarvis-msi-check-*') {
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}
