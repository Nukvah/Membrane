# The swarm view on iced's CPU renderer: frame statistics, CPU use and memory.
# Usage: powershell -File tools\swarm-measure.ps1 -Exe target\release\swarm.exe [-Size 1280x800] [-Labels $false]
param([string]$Exe, [string]$Size = "1280x800", [bool]$Labels = $true, [int]$Seconds = 30)

$env:MEMBRANE_PROTO_SIZE = $Size
$env:MEMBRANE_PROTO_SECONDS = "$Seconds"
if ($Labels) { Remove-Item env:SWARM_NO_LABELS -ErrorAction SilentlyContinue } else { $env:SWARM_NO_LABELS = "1" }
$log = [System.IO.Path]::GetTempFileName()
$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardOutput $log
Start-Sleep -Seconds 5
$p.Refresh(); $cpu0 = $p.TotalProcessorTime; $t0 = Get-Date
$ws = @()
for ($i = 0; $i -lt 20; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); $ws += $p.WorkingSet64 }
$p.Refresh(); $cpu1 = $p.TotalProcessorTime; $t1 = Get-Date
$cores = [Environment]::ProcessorCount
$oneCore = 100 * ($cpu1 - $cpu0).TotalSeconds / ($t1 - $t0).TotalSeconds
$p.WaitForExit()
"size $Size, labels $Labels"
Get-Content $log
"CPU: {0:N1} % of one core ({1:N2} % of all {2} threads)" -f $oneCore, ($oneCore / $cores), $cores
"Working set: avg {0:N1} MB, max {1:N1} MB" -f (($ws | Measure-Object -Average).Average / 1MB), (($ws | Measure-Object -Maximum).Maximum / 1MB)
Remove-Item $log
