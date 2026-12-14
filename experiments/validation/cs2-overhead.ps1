param(
  [Parameter(Mandatory)] [string]$PresentMon,
  [Parameter(Mandatory)] [string]$Trinetra,
  [int]$Rounds = 6,
  [int]$Seconds = 60,
  [string]$OnState = "tray",
  [string]$Game = "cs2.exe"
)
# Alternating off/on rounds; PresentMon frames of the game plus a 1 s system sample (CPU, memory,
# GPUs, Trinetra's own processes). Every wait is bounded.
$ErrorActionPreference = "Stop"
$out = Join-Path $PSScriptRoot ("results-" + (Get-Date -Format "yyyyMMdd-HHmmss"))
New-Item -ItemType Directory $out | Out-Null
$exeName = [IO.Path]::GetFileNameWithoutExtension($Trinetra)

function Get-TrinetraIds {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
  $ids = @($all | Where-Object { $_.Name -eq "$exeName.exe" } | ForEach-Object { [uint32]$_.ProcessId })
  $added = $true
  while ($added) { $added = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $added = $true } } }
  $ids
}
function Set-Trinetra([bool]$on) {
  $running = @(Get-Process -Name $exeName -ErrorAction SilentlyContinue)
  if ($on -and -not $running) {
    Start-Process $Trinetra | Out-Null
    Write-Host "Trinetra started. Put its window in the '$OnState' state, then wait 30 s for it to settle."
    Start-Sleep 30
  } elseif (-not $on -and $running) {
    $running | Stop-Process -Force
    Start-Sleep 5
  }
}
function Start-Sampler($file, $seconds) {
  Start-Job -ArgumentList $file, $seconds, $exeName -ScriptBlock {
    param($file, $seconds, $exeName)
    "unix,cpu_total_pct,mem_used_mb,smi_util,smi_power_w,smi_mem_mb,trinetra_cpu_s,trinetra_private_mb" | Out-File $file -Encoding utf8
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
      $t = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
      $cpu = (Get-Counter '\Processor(_Total)\% Processor Time').CounterSamples[0].CookedValue
      $os = Get-CimInstance Win32_OperatingSystem
      $smi = (& nvidia-smi --query-gpu=utilization.gpu,power.draw,memory.used --format=csv,noheader,nounits 2>$null) -split ',\s*'
      $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
      $ids = @($all | Where-Object { $_.Name -eq "$exeName.exe" } | ForEach-Object { [uint32]$_.ProcessId })
      $added = $true
      while ($added) { $added = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $added = $true } } }
      $tc = 0.0; $tm = 0
      foreach ($i in $ids) { $p = Get-Process -Id $i -ErrorAction SilentlyContinue; if ($p) { $tc += $p.TotalProcessorTime.TotalSeconds; $tm += $p.PrivateMemorySize64 } }
      "$t,$([math]::Round($cpu,2)),$([math]::Round(($os.TotalVisibleMemorySize - $os.FreePhysicalMemory)/1KB)),$($smi[0]),$($smi[1]),$($smi[2]),$([math]::Round($tc,3)),$([math]::Round($tm/1MB))" | Out-File $file -Append -Encoding utf8
      Start-Sleep -Milliseconds 1000
    }
  }
}

if (-not (Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($Game)) -ErrorAction SilentlyContinue)) { throw "$Game is not running. Start CS2 and load the benchmark first." }
$meta = [ordered]@{ started = (Get-Date).ToString("o"); rounds = $Rounds; seconds = $Seconds; on_state = $OnState; trinetra = $Trinetra
  gpu = (& nvidia-smi --query-gpu=name,driver_version --format=csv,noheader 2>$null); cpu = (Get-CimInstance Win32_Processor).Name }
$meta | ConvertTo-Json | Out-File (Join-Path $out "meta.json") -Encoding utf8

for ($r = 1; $r -le $Rounds; $r++) {
  $on = ($r % 2) -eq 0
  $tag = "{0:D2}-{1}" -f $r, $(if ($on) { "on" } else { "off" })
  Set-Trinetra $on
  Read-Host "Round $r of $Rounds (Trinetra $(if ($on) {'ON'} else {'OFF'})): start the benchmark pass in CS2, then press Enter"
  Start-Sleep 3
  $job = Start-Sampler (Join-Path $out "$tag-system.csv") $Seconds
  & $PresentMon --process_name $Game --output_file (Join-Path $out "$tag-frames.csv") --timed $Seconds --terminate_after_timed --stop_existing_session --no_console_stats 2>&1 | Out-Null
  Wait-Job $job -Timeout ($Seconds + 30) | Out-Null; Remove-Job $job -Force
  Write-Host "Round $r recorded ($tag)."
}
Write-Host "Done. Analyse with: python analyze.py `"$out`""
