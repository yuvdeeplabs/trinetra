<# Samples a running Trinetra once a minute for the endurance run. Reads only: it never starts,
   stops or changes the app. Ends by itself after -Hours or when the app is gone.
   powershell -ExecutionPolicy Bypass -File sample.ps1 -RootPid <id> -Out C:\endurance -Hours 48 #>
param([Parameter(Mandatory)][int]$RootPid, [Parameter(Mandatory)][string]$Out, [double]$Hours = 48, [int]$EverySeconds = 60)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Out | Out-Null
$root = Get-Process -Id $RootPid; $started = $root.StartTime
$app = Join-Path $Out "app.csv"; $net = Join-Path $Out "adapters.csv"
if ((Test-Path $app) -or (Test-Path $net)) { throw "$Out already holds a run; choose an empty folder" }
"unix,processes,cpu_s,private_mb,main_private_mb,handles,threads" | Out-File $app -Encoding ascii
"unix,luid,rx,tx" | Out-File $net -Encoding ascii
function Unix { [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }
function Adapters {
  $t = Unix
  foreach ($a in Get-NetAdapter -ErrorAction SilentlyContinue) {
    $s = $a | Get-NetAdapterStatistics -ErrorAction SilentlyContinue
    if ($s) { "{0},{1:x16},{2},{3}" -f $t, [uint64]$a.NetLuid, $s.ReceivedBytes, $s.SentBytes }
  }
}
$end = (Get-Date).AddHours($Hours)
while ((Get-Date) -lt $end) {
  $now = Get-Process -Id $RootPid -ErrorAction SilentlyContinue
  if (-not $now -or $now.StartTime -ne $started) { "$(Unix) the app ended" | Out-File (Join-Path $Out "ended.txt") -Encoding ascii; break }
  # a query that fails once (after a resume, or a file being read) costs one sample, not the run
  try {
  # its descendants (the web view), found by parent and start time because ids are reused
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, CreationDate
  $born = @{}; foreach ($p in $all) { $born[[int]$p.ProcessId] = $p.CreationDate }
  $ids = @($RootPid); $n = 0
  while ($ids.Count -ne $n) { $n = $ids.Count; $ids += @($all | Where-Object { $ids -contains [int]$_.ParentProcessId -and $ids -notcontains [int]$_.ProcessId -and $_.CreationDate -ge $born[[int]$_.ParentProcessId] } | ForEach-Object { [int]$_.ProcessId }) }
  $ps = @(Get-Process -Id $ids -ErrorAction SilentlyContinue)
  $cpu = ($ps | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
  $inv = [Globalization.CultureInfo]::InvariantCulture
  [string]::Format($inv, "{0},{1},{2:f2},{3:f1},{4:f1},{5},{6}", (Unix), $ps.Count, $cpu, (($ps | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB), ($now.PrivateMemorySize64 / 1MB), ($ps | Measure-Object HandleCount -Sum).Sum, ($ps | ForEach-Object { $_.Threads.Count } | Measure-Object -Sum).Sum) | Out-File $app -Append -Encoding ascii
  Adapters | Out-File $net -Append -Encoding ascii
  } catch { try { "$(Unix) $($_.Exception.Message)" | Out-File (Join-Path $Out "errors.txt") -Append -Encoding ascii } catch {} }
  Start-Sleep -Seconds $EverySeconds
}
