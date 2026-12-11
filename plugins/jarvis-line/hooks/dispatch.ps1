param([string]$EventName)

$ErrorActionPreference = 'Stop'
$child = $null
try {
    if ($EventName -cnotin 'SessionStart', 'PermissionRequest') { return }

    $cli = $env:JARVIS_LINE_PLUGIN_CLI
    if ($null -eq $cli) {
        if (!$env:LOCALAPPDATA) { return }
        $cli = [IO.Path]::Combine($env:LOCALAPPDATA, 'Programs\Jarvis Line\bin\jarvis-line.exe')
    }
    # Only use an explicitly named executable in a local, marked distribution.
    if ($cli -notmatch '^[a-z]:[\\/]' -or $cli.Substring(2) -match '[:\x00-\x1f]' -or
        $cli -match '(?:^|[\\/])\.{1,2}(?:[\\/]|$)') { return }
    $cli = [IO.Path]::GetFullPath($cli)
    $bin = [IO.Directory]::GetParent($cli)
    if ([IO.Path]::GetFileName($cli) -ine 'jarvis-line.exe' -or $bin.Name -ine 'bin' -or
        ![IO.File]::Exists($cli) -or
        ![IO.File]::Exists([IO.Path]::Combine($bin.Parent.FullName, '.jarvis-line-native-plugin-hook'))) { return }

    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $cli
    $start.Arguments = "plugin-hook --if-unclaimed $EventName"
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $child = [Diagnostics.Process]::Start($start)
    $outDrain = $child.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
    $errDrain = $child.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    try {
        if ($EventName -ceq 'PermissionRequest') {
            [Console]::OpenStandardInput().CopyTo($child.StandardInput.BaseStream)
        }
    } finally {
        $child.StandardInput.Close()
    }
    $child.WaitForExit()
    [Threading.Tasks.Task]::WaitAll(@($outDrain, $errDrain))
} catch {
    # Hook delivery is optional. Never emit a Codex permission response.
} finally {
    if ($null -ne $child) { $child.Dispose() }
}
