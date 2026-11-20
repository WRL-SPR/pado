# Measures the native app on a big folder against the roadmap's lightness numbers, and keeps it
# open for a long while to see whether its memory grows.
#
#   powershell -ExecutionPolicy Bypass -File scripts\measure-big.ps1 -Exe <pado-native.exe> -Folder <big folder> -Data <data folder> [-Open <file in it>] [-Names a,b,c] [-Texts a,b] [-Minutes 120] [-Out <csv>]
#
# Four parts, each only when asked by its switch (all four when none is given):
#   -Start  the window on the folder: how long until it appears, and the private memory over the
#           first -Watch seconds (its peak and where it settles).
#   -Index  the folder's index as the app's own chart server (`--mcp-chart`) builds it: how long the
#           first question takes (the build), the memory after it, and how long each -Names lookup
#           takes once it is built.
#   -Soak   the window (with -Open in a tab) and the chart server kept open for -Minutes while a file
#           in the folder is rewritten every -Every seconds (what an agent at work does: the window
#           and the index watch it) and the open file is touched each minute; the memory of both is
#           written to -Out every minute.
#   -Search the window's search of the whole folder (Ctrl+Shift+F) for each of -Texts: how long
#           until its results are in, as the window itself says it (the `find-folder:` test step).
#
# -Data is used as LOCALAPPDATA for the app, so the measurement does not touch your own Pado data.
# The soak writes into `<Folder>\pado-soak` and puts back the open file as it was: give it a
# throwaway copy of a folder, never one you work in.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [Parameter(Mandatory = $true)][string]$Folder,
  [Parameter(Mandatory = $true)][string]$Data,
  [string]$Open = '',
  [string]$Names = 'main,init,probe',
  [string]$Texts = 'kmalloc,probe',
  [int]$Runs = 3,
  [int]$Watch = 30,
  [int]$Minutes = 120,
  [int]$Every = 10,
  [string]$Out = '',
  [switch]$Start,
  [switch]$Index,
  [switch]$Soak,
  [switch]$Search
)
if (-not ($Start -or $Index -or $Soak -or $Search)) { $Start = $true; $Index = $true; $Soak = $true; $Search = $true }
# A list does not survive `-File`: the names come comma-separated.
$Look = @($Names -split "[, ]" | ForEach-Object { $_.Trim() } | Where-Object { $_ })
Add-Type 'using System;using System.Runtime.InteropServices;public class PadoMeasureBig{[DllImport("user32.dll",EntryPoint="PostMessageW")]public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);}'

function Mb($bytes) { [int]($bytes / 1MB) }
function Private($p) { $p.Refresh(); Mb $p.PrivateMemorySize64 }

function Start-Window($argument) {
  $info = New-Object System.Diagnostics.ProcessStartInfo
  $info.FileName = $Exe
  $info.Arguments = "`"$argument`""
  $info.UseShellExecute = $false
  $info.EnvironmentVariables["LOCALAPPDATA"] = $Data
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $p = [System.Diagnostics.Process]::Start($info)
  # The window exists a little before its first frame is drawn: this is a lower bound.
  while ($watch.ElapsedMilliseconds -lt 60000) { $p.Refresh(); if ($p.HasExited -or $p.MainWindowHandle -ne 0) { break }; Start-Sleep -Milliseconds 10 }
  @{ Process = $p; Shown = $watch.ElapsedMilliseconds }
}

function Close-Window($p) {
  $p.Refresh()
  [void][PadoMeasureBig]::PostMessage($p.MainWindowHandle, 0x0010, [IntPtr]0, [IntPtr]0)   # WM_CLOSE
  if (-not $p.WaitForExit(10000)) { "  still running after the close message (pid $($p.Id)); ending it"; $p.Kill() }
}

# The chart server over its stdin and stdout, one JSON-RPC line each way.
function Start-Chart {
  $info = New-Object System.Diagnostics.ProcessStartInfo
  $info.FileName = $Exe
  $info.Arguments = '--mcp-chart'
  $info.UseShellExecute = $false
  $info.RedirectStandardInput = $true
  $info.RedirectStandardOutput = $true
  $info.StandardOutputEncoding = [Text.Encoding]::UTF8
  $info.EnvironmentVariables["LOCALAPPDATA"] = $Data
  $info.EnvironmentVariables["PADO_CHART_ROOT"] = $Folder
  $p = [System.Diagnostics.Process]::Start($info)
  $script:rpc = 0
  # Windows PowerShell may start the stream with a UTF-8 byte order mark, which spoils the first
  # line: that line is an empty one the server skips.
  $p.StandardInput.WriteLine('')
  [void](Ask $p 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'measure-big'; version = '1' } })
  $p
}

function Ask($p, $method, $params) {
  $script:rpc++
  $p.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = $script:rpc; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 6))
  $p.StandardInput.Flush()
  $p.StandardOutput.ReadLine()
}

function Find($p, $name) {
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $answer = Ask $p 'tools/call' @{ name = 'chart_find'; arguments = @{ name = $name } }
  $ms = $watch.ElapsedMilliseconds
  $text = (($answer | ConvertFrom-Json).result.content | Select-Object -First 1).text
  @{ Ms = $ms; Lines = @($text -split "`n").Count }
}

$files = (Get-ChildItem -LiteralPath $Folder -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object).Count
"folder: $Folder ($files files)"

if ($Start) {
  "-- start --"
  for ($i = 1; $i -le $Runs; $i++) {
    $w = Start-Window $Folder
    $p = $w.Process
    if ($p.HasExited) { "run ${i}: the app ended before a window appeared"; continue }
    $peak = 0; $seen = @()
    for ($s = 1; $s -le $Watch; $s++) { Start-Sleep -Seconds 1; $m = Private $p; $seen += $m; if ($m -gt $peak) { $peak = $m } }
    $p.Refresh()
    "run ${i}: window after $($w.Shown)ms; private peak ${peak}MB in ${Watch}s, at the end $($seen[-1])MB (5s: $($seen[4])MB); threads=$($p.Threads.Count) handles=$($p.HandleCount)"
    Close-Window $p
  }
}

if ($Index) {
  "-- index --"
  $chart = Start-Chart
  $before = Private $chart
  $first = Find $chart $Look[0]
  "build + first lookup ($($Look[0])): $($first.Ms)ms; private ${before}MB before, $(Private $chart)MB after"
  foreach ($name in $Look) {
    $times = @(1..5 | ForEach-Object { (Find $chart $name).Ms })
    $sorted = $times | Sort-Object
    "lookup ${name}: median $($sorted[2])ms, slowest $($sorted[-1])ms ($((Find $chart $name).Lines) lines)"
  }
  $chart.StandardInput.Close()
  if (-not $chart.WaitForExit(10000)) { $chart.Kill() }
}

if ($Search) {
  "-- search --"
  foreach ($text in @($Texts -split "[, ]" | Where-Object { $_ })) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $Exe
    $info.Arguments = "`"$Folder`""
    $info.UseShellExecute = $false
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables["LOCALAPPDATA"] = $Data
    $info.EnvironmentVariables["PADO_TEST_STEPS"] = "find-folder:$text"
    $p = [System.Diagnostics.Process]::Start($info)
    $said = ''
    $read = $p.StandardError.ReadLineAsync()
    $until = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $until) {
      if ($read.Wait(500)) {
        if ($null -eq $read.Result) { break }
        if ($read.Result -match 'find-folder: (.*)') { $said = $Matches[1]; break }
        $read = $p.StandardError.ReadLineAsync()
      }
    }
    "search ${text}: $(if ($said) { $said } else { 'no answer in 90s' }); private $(Private $p)MB"
    Close-Window $p
  }
}

if ($Soak) {
  "-- soak ($Minutes minutes) --"
  if (-not $Out) { $Out = Join-Path $Data 'soak.csv' }
  $place = Join-Path $Folder 'pado-soak'
  New-Item -ItemType Directory -Force $place | Out-Null
  $kept = if ($Open) { [IO.File]::ReadAllBytes($Open) } else { $null }
  $w = Start-Window ($(if ($Open) { $Open } else { $Folder }))
  $p = $w.Process
  $chart = Start-Chart
  [void](Find $chart $Look[0])
  'minute,window_private_mb,window_working_mb,window_threads,window_handles,chart_private_mb,lookup_ms' | Set-Content -Encoding utf8 $Out
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $n = 0
  try {
    for ($minute = 0; $minute -le $Minutes; $minute++) {
      $p.Refresh()
      if ($p.HasExited) { "the window ended at minute $minute (exit $($p.ExitCode))"; break }
      $answer = Find $chart $Look[$minute % $Look.Count]
      $line = '{0},{1},{2},{3},{4},{5},{6}' -f $minute, (Mb $p.PrivateMemorySize64), (Mb $p.WorkingSet64), $p.Threads.Count, $p.HandleCount, (Private $chart), $answer.Ms
      Add-Content -Encoding utf8 $Out $line
      if ($minute % 10 -eq 0) { $line }
      if ($minute -eq $Minutes) { break }
      # The open file changes on disk: the window reads it again.
      if ($Open) { [IO.File]::WriteAllBytes($Open, $kept); Add-Content -LiteralPath $Open "`n// pado soak $minute" }
      while ($clock.Elapsed.TotalMinutes -lt $minute + 1) {
        $n++
        Set-Content -Encoding utf8 (Join-Path $place ("f{0}.rs" -f ($n % 50))) "pub fn soak_$n() -> u32 { $n }"
        Start-Sleep -Seconds $Every
      }
    }
  } finally {
    if ($Open) { [IO.File]::WriteAllBytes($Open, $kept) }
    if (-not $p.HasExited) { Close-Window $p }
    $chart.StandardInput.Close()
    if (-not $chart.WaitForExit(10000)) { $chart.Kill() }
    Remove-Item -Recurse -Force $place
  }
  "written: $Out"
}
