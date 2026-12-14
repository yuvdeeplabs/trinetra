param([double]$Hours = 8, [string]$Name = "trinetra-ai-review", [int]$EverySeconds = 60)
# Unattended soak: every minute, Trinetra's CPU (since the previous sample), memory, handles and
# threads, its data folder size, and whole-machine CPU, to soak-<timestamp>.csv. Bounded by -Hours.
# Start Trinetra first (window closed to the tray), then run this and leave the computer alone.
$out = Join-Path $PSScriptRoot ("soak-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".csv")
$data = Join-Path $env:LOCALAPPDATA "app.trinetra.ai-review"
"time,trinetra_cpu_pct_of_core,private_mb,handles,threads,processes,data_mb,machine_cpu_pct" | Out-File $out -Encoding utf8
$end = (Get-Date).AddHours($Hours); $prev = $null
while ((Get-Date) -lt $end) {
  $ps = @(Get-Process -Name $Name -ErrorAction SilentlyContinue)
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
  $ids = @($ps | ForEach-Object { [uint32]$_.Id }); $added = $true
  while ($added) { $added = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $added = $true } } }
  $cpu = 0.0; $mem = 0; $h = 0; $th = 0
  foreach ($i in $ids) { $p = Get-Process -Id $i -ErrorAction SilentlyContinue; if ($p) { $cpu += $p.TotalProcessorTime.TotalSeconds; $mem += $p.PrivateMemorySize64; $h += $p.HandleCount; $th += $p.Threads.Count } }
  $now = Get-Date
  $pct = if ($prev -and $ps) { [math]::Round(100 * ($cpu - $prev[1]) / ($now - $prev[0]).TotalSeconds, 2) } else { "" }
  $size = [math]::Round(((Get-ChildItem $data -Recurse -File -ErrorAction SilentlyContinue | Where-Object { $_.FullName -notmatch "EBWebView" } | Measure-Object Length -Sum).Sum) / 1MB, 2)
  $m = [math]::Round((Get-Counter '\Processor(_Total)\% Processor Time').CounterSamples[0].CookedValue, 1)
  "$($now.ToString('s')),$pct,$([math]::Round($mem/1MB)),$h,$th,$($ids.Count),$size,$m" | Out-File $out -Append -Encoding utf8
  if (-not $ps) { "$($now.ToString('s')),Trinetra not running" | Out-File $out -Append -Encoding utf8 }
  $prev = @($now, $cpu)
  Start-Sleep $EverySeconds
}
