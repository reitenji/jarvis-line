param([string]$EventName)

$ErrorActionPreference = 'Stop'
$child = $null
$response = $null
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
    # Windows PowerShell chooses the child stdin writer from the console encoding
    # and can emit a preamble before the first byte is copied.
    $utf8 = [Text.UTF8Encoding]::new($false)
    if ($start.PSObject.Properties['StandardInputEncoding']) {
        $start.StandardInputEncoding = $utf8
        $child = [Diagnostics.Process]::Start($start)
    } elseif ([Console]::InputEncoding.GetPreamble().Length) {
        $encoding = [Console]::InputEncoding
        try {
            [Console]::InputEncoding = $utf8
            $child = [Diagnostics.Process]::Start($start)
        } finally {
            [Console]::InputEncoding = $encoding
        }
    } else {
        $child = [Diagnostics.Process]::Start($start)
    }
    $response = [IO.MemoryStream]::new()
    $outDrain = $child.StandardOutput.BaseStream.CopyToAsync($response)
    $errDrain = $child.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    $inputPipe = $child.StandardInput.BaseStream
    try {
        if ([Console]::IsInputRedirected) {
            [Console]::OpenStandardInput().CopyTo($inputPipe)
        }
    } finally {
        $inputPipe.Close()
    }
    $child.WaitForExit()
    [Threading.Tasks.Task]::WaitAll(@($outDrain, $errDrain))
    if ($EventName -ceq 'SessionStart' -and $child.ExitCode -eq 0 -and $response.Length) {
        $bytes = $response.ToArray()
        $result = $utf8.GetString($bytes) | ConvertFrom-Json
        if ($result.hookSpecificOutput.hookEventName -ceq 'SessionStart' -and
            $result.hookSpecificOutput.additionalContext -is [string]) {
            [Console]::OpenStandardOutput().Write($bytes, 0, $bytes.Length)
        }
    }
} catch {
    # Hook delivery is optional. Never emit a Codex permission response.
} finally {
    if ($null -ne $response) { $response.Dispose() }
    if ($null -ne $child) { $child.Dispose() }
}
