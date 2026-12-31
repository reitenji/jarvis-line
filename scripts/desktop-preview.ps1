# Build a separate portable preview on a disposable GitHub-hosted machine.
# Keep the Win32 manager out of these archives.
#requires -Version 7.4
param(
    [Parameter(Mandatory)]
    [ValidateSet('x86_64-pc-windows-msvc', 'aarch64-apple-darwin')]
    [string] $Target
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_ACTIONS -ne 'true') {
    throw 'The packaged CLI tests require a disposable GitHub-hosted account.'
}

Set-Location -LiteralPath (Join-Path $PSScriptRoot '..')
$hostTarget = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
if ($hostTarget -ne $Target) { throw "Expected $Target, got $hostTarget" }

$desktop = 'apps/desktop/Cargo.toml'
$package = 'tools/package/Cargo.toml'
$verify = 'tools/verify/Cargo.toml'
$build = Join-Path $env:RUNNER_TEMP 'gpui-target'
$stage = Join-Path $env:RUNNER_TEMP ('jarvis-preview-' + [guid]::NewGuid())
$output = [IO.Directory]::CreateDirectory('dist/desktop-preview').FullName
$flags = @('--release', '--locked', '--manifest-path', $desktop, '--target-dir', $build)
if ($IsMacOS) {
    # Compile the embedded Metal source at runtime, including on runners
    # where the optional offline Metal compiler is unavailable.
    $flags += @('--features', 'gpui_platform/runtime_shaders')
}
cargo test @flags
# GPUI only records selector bounds with debug assertions. Keep the binary and
# packaged-runtime checks in release mode, but run the full UI suite in test mode.
$visualFlags = $flags | Where-Object { $_ -ne '--release' }
cargo test @visualFlags --features visual-tests --bin JarvisLine -- ui::fixtures
cargo build @flags --bins

$metadata = cargo metadata --format-version 1 --locked --no-deps --manifest-path $desktop | ConvertFrom-Json
$version = $metadata.packages[0].version
if ($version -notmatch '^\d+\.\d+\.\d+(-[A-Za-z0-9.-]+)?$') { throw 'Invalid app version' }
$name = "JarvisLine-GPUI-$version-$Target"
$archive = Join-Path $output "$name.zip"
if ($IsWindows) {
    $runtime = Join-Path $stage $name
    cargo fetch --locked --manifest-path native/Cargo.toml
    cargo build --locked --release --manifest-path native/Cargo.toml --bin jarvis-line --target-dir $build
    cargo run --locked --manifest-path $package -- bundle --target windows-x86_64 --output $runtime
    [void][IO.Directory]::CreateDirectory("$runtime/bin")
    Copy-Item -LiteralPath "$build/release/jarvis-line.exe" -Destination "$runtime/bin/"
    Copy-Item -LiteralPath "$build/release/JarvisLine.exe", 'LICENSE' -Destination $runtime
    Copy-Item -LiteralPath 'THIRD_PARTY_NOTICES.md' -Destination "$runtime/licenses/"
    [IO.File]::WriteAllText("$runtime/.jarvis-line-native-plugin-hook", '')
    cargo run --locked --manifest-path $package -- marketplace "$runtime/codex-plugin"
    cargo run --locked --manifest-path $package -- notices native/Cargo.lock "$runtime/licenses/native"
    foreach ($file in 'lib/onnxruntime.dll', 'lib/libespeak-ng.dll', 'share/espeak-ng-data/phondata') {
        if (!(Get-Item -LiteralPath "$runtime/$file").Length) { throw "Empty voice dependency $file" }
    }
} else {
    $app = "$stage/Jarvis Line Preview.app"
    $resources = "$app/Contents/Resources"
    $runtime = "$resources/runtime"
    $plist = "$app/Contents/Info.plist"
    $mac = 'apps/macos/JarvisLine'
    [void][IO.Directory]::CreateDirectory("$app/Contents/MacOS")
    [void][IO.Directory]::CreateDirectory($resources)
    Copy-Item -LiteralPath "$mac/Resources/Info.plist" -Destination $plist
    /bin/bash "$mac/scripts/compile-icon.sh" "$app/Contents"
    plutil -replace CFBundleIdentifier -string 'dev.jarvisline.gpui.preview' $plist
    plutil -replace CFBundleName -string 'Jarvis Line Preview' $plist
    plutil -replace CFBundleShortVersionString -string ($version.Split('-')[0]) $plist
    plutil -replace CFBundleVersion -string $env:GITHUB_RUN_NUMBER $plist
    plutil -lint $plist
    /usr/bin/install -m 755 "$build/release/JarvisLine" "$app/Contents/MacOS/JarvisLine"
    /bin/bash "$mac/scripts/bundle-runtime.sh" $runtime
    /usr/bin/install -m 755 "$build/release/jarvis-play" "$runtime/bin/jarvis-play"
    codesign --force --sign - "$runtime/bin/jarvis-play"
}

& "$PSScriptRoot/desktop-preview-notices.ps1" -Destination "$runtime/licenses/desktop" -Target $Target
if ($IsWindows) {
    # Compress-Archive can skip hidden dotfiles, including .agents and the plugin marker.
    [IO.Compression.ZipFile]::CreateFromDirectory($runtime, $archive, [IO.Compression.CompressionLevel]::Optimal, $true)
    $extracted = "$stage/extracted"
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $extracted)
    $unpacked = "$extracted/$name"
    if ((Get-FileHash "$unpacked/JarvisLine.exe").Hash -ne (Get-FileHash "$build/release/JarvisLine.exe").Hash) {
        throw 'The ZIP does not contain the GPUI build'
    }
    if (!(Test-Path -LiteralPath "$unpacked/.jarvis-line-native-plugin-hook")) { throw 'Missing plugin marker' }
    cargo run --locked --manifest-path $verify -- portable-cli $archive
    $env:JARVIS_DESKTOP_TEST_CLI = "$unpacked/bin/jarvis-line.exe"
} else {
    codesign --force --sign - $app
    /usr/bin/ditto -c -k --keepParent $app $archive
    /usr/bin/ditto -x -k $archive "$stage/extracted"
    $unpacked = "$stage/extracted/Jarvis Line Preview.app"
    codesign --verify --deep --strict $unpacked
    $runtime = "$unpacked/Contents/Resources/runtime"
    foreach ($file in "$unpacked/Contents/MacOS/JarvisLine", "$runtime/bin/jarvis-line", "$runtime/bin/jarvis-play",
        "$runtime/lib/libonnxruntime.dylib", "$runtime/lib/libespeak-ng.dylib") {
        lipo $file -verify_arch arm64
        codesign --verify --strict $file
    }
    cargo run --locked --manifest-path $verify -- desktop-marketplace "$runtime/codex-plugin"
    cargo run --locked --manifest-path $verify -- macos-setup "$runtime/bin/jarvis-line" --preview
    cargo run --locked --manifest-path $verify -- bundled-sessions "$runtime/bin/jarvis-line"
    $env:JARVIS_DESKTOP_TEST_CLI = "$runtime/bin/jarvis-line"
}
cargo test @flags --bin JarvisLine packaged_runtime_reports_desktop_state -- --ignored
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash.ToLowerInvariant()
"$hash  $name.zip" | Set-Content -LiteralPath "$archive.sha256" -Encoding ascii
Write-Host "Verified $name.zip"
