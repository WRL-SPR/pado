# Measures the native app against the roadmap's lightness numbers: how long the window takes to
# appear, the app's private memory, and the processes it starts.
#
#   powershell -ExecutionPolicy Bypass -File scripts\measure-native.ps1 -Exe <pado-native.exe> -Folder <folder to open> -Data <data folder>
#
# -Data is used as LOCALAPPDATA for the app, so the measurement does not touch your own Pado
# data: give it an empty or throwaway folder. The app is started -Runs times and closed again
# each time by a close message to its window. Nothing is written by this script itself.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [Parameter(Mandatory = $true)][string]$Folder,
  [Parameter(Mandatory = $true)][string]$Data,
  [int]$Runs = 3,
  [int]$Settle = 6
)
Add-Type 'using System;using System.Runtime.InteropServices;public class PadoMeasure{[DllImport("user32.dll",EntryPoint="PostMessageW")]public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);}'
function Report($id) {
  $p = Get-Process -Id $id
  $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$id" | ForEach-Object { "$($_.Name)($([int]($_.WorkingSetSize/1MB))MB)" })
  "private={0}MB working={1}MB threads={2} handles={3} children=[{4}]" -f [int]($p.PrivateMemorySize64 / 1MB), [int]($p.WorkingSet64 / 1MB), $p.Threads.Count, $p.HandleCount, ($kids -join ' ')
}
for ($i = 1; $i -le $Runs; $i++) {
  $info = New-Object System.Diagnostics.ProcessStartInfo
  $info.FileName = $Exe
  $info.Arguments = "`"$Folder`""
  $info.UseShellExecute = $false
  $info.EnvironmentVariables["LOCALAPPDATA"] = $Data
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $p = [System.Diagnostics.Process]::Start($info)
  if (-not $p) { "could not start $Exe"; exit 1 }
  # The window exists a little before its first frame is drawn: this is a lower bound.
  while ($watch.ElapsedMilliseconds -lt 15000) { $p.Refresh(); if ($p.HasExited -or $p.MainWindowHandle -ne 0) { break }; Start-Sleep -Milliseconds 10 }
  $shown = $watch.ElapsedMilliseconds
  if ($p.HasExited) { "run ${i}: the app ended before a window appeared"; continue }
  Start-Sleep -Seconds $Settle
  "run ${i}: window after ${shown}ms; after ${Settle}s: $(Report $p.Id)"
  $p.Refresh()
  [void][PadoMeasure]::PostMessage($p.MainWindowHandle, 0x0010, [IntPtr]0, [IntPtr]0)   # WM_CLOSE
  if (-not $p.WaitForExit(5000)) { "run ${i}: still running after the close message (pid $($p.Id))" }
}
