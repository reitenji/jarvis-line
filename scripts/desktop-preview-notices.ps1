# Record the dependency graph actually resolved for this target. The native
# runtime's own notices and Rust toolchain texts are staged separately.
#requires -Version 7.4
param([Parameter(Mandatory)][string]$Destination, [Parameter(Mandatory)][string]$Target)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$flags = @('--manifest-path', 'apps/desktop/Cargo.toml', '--filter-platform', $Target)
if ($IsMacOS) { $flags += @('--features', 'gpui_platform/runtime_shaders') }
$graph = cargo metadata --locked --format-version 1 @flags | ConvertFrom-Json -AsHashtable -Depth 100
[void][IO.Directory]::CreateDirectory($Destination)
Copy-Item -LiteralPath 'apps/desktop/Cargo.lock' -Destination $Destination
Copy-Item -LiteralPath 'tools/package/notices/winapi.LICENSE-APACHE' -Destination "$Destination/Apache-2.0.txt"

# Some crates publish their license expression but keep the license text
# outside the crate. Keep attribution and complete terms for those too.
$mit = [IO.File]::ReadAllText('LICENSE')
$mit = $mit.Substring($mit.IndexOf('Permission is hereby granted'))
$archive = [IO.Compression.ZipFile]::Open("$Destination/notices.zip", 'Create')
try {
    $items = foreach ($pkg in $graph.packages) {
        if ($pkg.id -eq $graph.resolve.root) { continue }
        if ($pkg.source -ne 'registry+https://github.com/rust-lang/crates.io-index') {
            throw "Unexpected desktop dependency source for $($pkg.name)"
        }
        $tag = "$($pkg.name)-$($pkg.version)"
        $base = Split-Path -LiteralPath $pkg.manifest_path
        $hasLicense = $false
        foreach ($file in [IO.Directory]::EnumerateFiles($base, '*', [IO.SearchOption]::AllDirectories)) {
            $leaf = [IO.Path]::GetFileName($file).ToUpperInvariant()
            $license = $leaf -cmatch '^(LICENSE|LICENCE|COPYING|UNLICENSE)' -and $leaf -cnotmatch '\.RS$'
            if (!$license -and $file -ne $pkg.license_file -and $leaf -cnotmatch '^(COPYRIGHT|NOTICE)') { continue }
            if ([IO.File]::GetAttributes($file).HasFlag([IO.FileAttributes]::ReparsePoint)) { throw "Linked notice in $tag" }
            $path = [IO.Path]::GetRelativePath($base, $file).Replace('\','/')
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file, "$tag/$path")
            if ($license -or $file -eq $pkg.license_file) { $hasLicense = $true }
        }
        $notice = "notices.zip/$tag"
        if (!$hasLicense) {
            # Choose Apache when one of several alternative licenses is Apache.
            # Multi-part requirements (AND) need their own upstream notices.
            if ($pkg.license -notmatch ' AND ' -and 'Apache-2.0' -in ($pkg.license -split ' OR |/')) {
                $notice = 'Apache-2.0.txt'
            } elseif ($pkg.license -eq 'MIT') {
                $credit = if ($pkg.repository -eq 'https://github.com/madsmtm/objc2') {
                    # The original MIT notice lives in the workspace LICENSE.txt
                    # at e282618be4c3a3b9542957e0c8540e9588472ce8.
                    "Copyright (c) Steven Sheldon`nMads Marquart and the objc2 contributors"
                } elseif ($tag -eq 'taffy-0.16.1') {
                    "Copyright (c) 2018 Visly Inc.`nCopyright (c) 2026 Taffy Authors"
                } else {
                    $pkg.authors -join ', '
                }
                if (!$credit) { throw "Missing MIT attribution for $tag" }
                $writer = [IO.StreamWriter]::new($archive.CreateEntry("$tag/LICENSE-MIT").Open())
                try { $writer.WriteLine("$credit`n`n$mit") } finally { $writer.Dispose() }
            } else {
                throw "Missing upstream notices for $tag ($($pkg.license))"
            }
        }
        [ordered]@{
            name = $pkg.name
            version = $pkg.version
            license = $pkg.license
            repository = $pkg.repository
            notice = $notice
        }
    }
} finally {
    $archive.Dispose()
}
if ('gpui' -notin $items.name) { throw 'Missing GPUI license' }
$items | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$Destination/metadata.json" -Encoding utf8
Write-Host "Collected $($items.Count) desktop crate notices for $Target"
