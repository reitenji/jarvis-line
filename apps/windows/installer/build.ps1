[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PortableZip,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$WixBin = (Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'WiX Toolset v3.14\bin')
)
$ErrorActionPreference = 'Stop'
$app = Split-Path $PSScriptRoot
$version = [regex]::Match([IO.File]::ReadAllText((Join-Path $app '../desktop/Cargo.toml')), '(?m)^version = "([\d.]+)"').Groups[1].Value
if (!$version) { throw 'Expected a stable desktop version' }
$out = [IO.Directory]::CreateDirectory($OutputDirectory).FullName
$scratch = Join-Path ([IO.Path]::GetTempPath()) ("jarvis-msi-" + [Guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $scratch
$ns = 'http://schemas.microsoft.com/wix/2006/wi'
$xml = [xml]"<Wix xmlns='$ns'><Fragment><DirectoryRef Id='INSTALLFOLDER'/><ComponentGroup Id='Payload'/></Fragment></Wix>"
$group = $xml.Wix.Fragment.ComponentGroup

function Add-Node($Parent, $Name, [hashtable]$Attributes) {
    $node = $xml.CreateElement($Name, $ns)
    foreach ($key in $Attributes.Keys) { $node.SetAttribute($key, [string]$Attributes[$key]) }
    [void]$Parent.AppendChild($node)
    return ,$node
}
function Get-Hash([string]$Name) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Name.ToLowerInvariant()))).Replace('-','') }
    finally { $sha.Dispose() }
}
function Add-Directory($Parent, $Dir, [string]$Relative) {
    $hash = Get-Hash "JarvisLine-MSI/$Relative"
    $componentId = 'C' + $hash.Substring(0,24)
    $guid = [Guid]::ParseExact($hash.Substring(0,32),'N').ToString('B')
    $component = Add-Node $Parent 'Component' @{Id=$componentId;Guid=$guid;Win64='yes'}
    $null = Add-Node $group 'ComponentRef' @{Id=$componentId}
    $null = Add-Node $component 'RegistryValue' @{Root='HKCU';Key='Software\Jarvis Line\Installer\Folders';Name=$componentId;Type='integer';Value='1';KeyPath='yes'}
    $null = Add-Node $component 'RemoveFolder' @{Id=('R'+$hash.Substring(0,24));On='uninstall'}
    foreach ($entry in $Dir.GetFileSystemInfos() | Sort-Object Name) {
        $rel = "$Relative/$($entry.Name)"
        $id = (Get-Hash $rel).Substring(0,24)
        if ($entry -is [IO.DirectoryInfo]) {
            $next = Add-Node $Parent 'Directory' @{Id=('D'+$id);Name=$entry.Name}
            Add-Directory $next $entry $rel
        } else {
            $fileId = switch ($rel) {
                '/JarvisLine.exe' { 'ManagerExe' }
                '/bin/jarvis-line.exe' { 'RuntimeExe' }
                default { 'F'+$id }
            }
            $null = Add-Node $component 'File' @{Id=$fileId;Name=$entry.Name;Source=$entry.FullName}
        }
    }
}
try {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path $PortableZip).Path,$scratch)
    $payload = Get-Item -LiteralPath (Join-Path $scratch 'JarvisLine-windows-x86_64')
    if ((Get-Item -LiteralPath (Join-Path $payload.FullName 'JarvisLine.exe')).VersionInfo.ProductVersion -cne $version) {
        throw 'Installer and desktop versions differ'
    }
    foreach ($file in 'JarvisLine.exe','bin/jarvis-line.exe','desktop.json','.jarvis-line-native-plugin-hook','codex-plugin/.agents/plugins/marketplace.json') {
        if (!(Test-Path -LiteralPath (Join-Path $payload.FullName $file) -PathType Leaf)) { throw "Incomplete portable build, missing $file" }
    }
    Add-Directory $xml.Wix.Fragment.DirectoryRef $payload ''
    $xml.Save((Join-Path $scratch 'Payload.wxs'))
    $license = [IO.File]::ReadAllText((Join-Path $payload.FullName 'LICENSE')).Replace('\','\\').Replace('{','\{').Replace('}','\}')
    $rtf = Join-Path $scratch 'license.rtf'
    [IO.File]::WriteAllText($rtf, ('{\rtf1\ansi '+($license -replace '\r?\n','\par ')+'}'))
    $product = Join-Path $PSScriptRoot 'Product.wxs'
    $sources = @($product, (Join-Path $scratch 'Payload.wxs'))
    & (Join-Path $WixBin 'candle.exe') -nologo "-dVersion=$version" "-dAppIcon=$app\app.ico" "-dLicenseRtf=$rtf" -out "$scratch\" @sources
    if ($LASTEXITCODE) { throw 'WiX compilation failed' }
    $objects = @((Join-Path $scratch 'Product.wixobj'), (Join-Path $scratch 'Payload.wixobj'))
    $msi = Join-Path $out 'JarvisLine-Windows-x64-Setup.msi'
    # The installation is always per-user, so the machine-wide ICE91 test does not apply.
    & (Join-Path $WixBin 'light.exe') -nologo -spdb -sice:ICE91 -ext WixUIExtension -cultures:en-us -o $msi @objects
    if ($LASTEXITCODE) { throw 'WiX linking failed' }
    Get-Item -LiteralPath $msi
} finally {
    $full = [IO.Path]::GetFullPath($scratch)
    if ([IO.Path]::GetDirectoryName($full) -eq [IO.Path]::GetTempPath().TrimEnd('\') -and [IO.Path]::GetFileName($full) -match '^jarvis-msi-[a-f0-9-]{36}$') {
        Remove-Item -LiteralPath $full -Recurse -Force
    }
}
