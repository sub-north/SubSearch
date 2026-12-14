# Windows-only launch, process and private-memory samples for a disposable profile.
# Example: .\tests\measure.ps1 -Executable .\target\release\sub-search.exe
param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [ValidateRange(1,20)][int]$Runs = 3
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$results = foreach ($mode in @('Blank','Engine')) {
    for ($trial = 1; $trial -le $Runs; $trial++) {
        $scratch = Join-Path ([IO.Path]::GetTempPath()) ('Sub Search-check-' + [guid]::NewGuid())
        [void][IO.Directory]::CreateDirectory($scratch)
        # Benchmark normal launches after the one-time welcome screen.
        $profileDir = Join-Path $scratch 'SubSearchPreview08'
        [void][IO.Directory]::CreateDirectory($profileDir)
        [IO.File]::WriteAllText((Join-Path $profileDir 'password-setup'), 'skipped')
        $process = $null
        try {
            $start = [Diagnostics.ProcessStartInfo]::new()
            $start.FileName = $exe
            $start.UseShellExecute = $false
            $start.EnvironmentVariables['LOCALAPPDATA'] = $scratch
            $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $scratch 'Engine'
            [void]$start.EnvironmentVariables.Remove('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS')
            if ($mode -eq 'Engine') { $start.Arguments = '--load-home' }
            $watch = [Diagnostics.Stopwatch]::StartNew()
            $process = [Diagnostics.Process]::Start($start)
            while ($process.MainWindowHandle -eq [IntPtr]::Zero) {
                if ($process.HasExited -or $watch.Elapsed.TotalSeconds -ge 15) {
                    throw 'Sub Search did not show a window within 15 seconds.'
                }
                Start-Sleep -Milliseconds 10
                $process.Refresh()
            }
            $watch.Stop()
            Start-Sleep -Seconds 3
            $process.Refresh()
            # Only count descendants of this run. Do not sum WebView2 processes
            # from other Windows apps or double count shared working sets.
            $queue = [Collections.Generic.Queue[int]]::new()
            $queue.Enqueue($process.Id)
            $bytes = $process.PrivateMemorySize64
            $children = 0
            while ($queue.Count -gt 0) {
                $parent = $queue.Dequeue()
                $filter = "ParentProcessId=$parent AND Name='msedgewebview2.exe'"
                foreach ($item in (Get-CimInstance -ClassName Win32_Process -Filter $filter -Property ProcessId,PrivatePageCount)) {
                    $bytes += [int64]$item.PrivatePageCount
                    $queue.Enqueue([int]$item.ProcessId)
                    $children++
                }
            }
            [pscustomobject]@{
                Mode = $mode
                Trial = $trial
                WindowMs = $watch.ElapsedMilliseconds
                WebView2Children = $children
                HostPrivateMiB = [math]::Round($process.PrivateMemorySize64 / 1MB, 1)
                TreePrivateMiB = [math]::Round($bytes / 1MB, 1)
            }
            if ($mode -eq 'Engine' -and !$children) {
                Write-Warning 'No WebView2 child found after three seconds. Check runtime startup before using this sample.'
            }
        } finally {
            if ($null -ne $process -and !$process.HasExited) {
                [void]$process.CloseMainWindow()
                if (!$process.WaitForExit(5000)) { throw 'The sample window is still open. Its temporary profile was retained.' }
            }
            for ($attempt=1; $attempt -le 10; $attempt++) {
                try { Remove-Item -LiteralPath $scratch -Recurse -Force; break }
                catch {
                    if ($attempt -eq 10) { Write-Warning "Temporary folder retained at $scratch" }
                    Start-Sleep -Milliseconds 300
                }
            }
        }
    }
}
$results
