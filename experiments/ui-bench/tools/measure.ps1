# Measure a prototype's memory on Windows: idle, then while its list scrolls.
# Usage: powershell -File tools\measure.ps1 -Label slint -Exe target\release\slint-proto.exe [-Env @{ICED_BACKEND="tiny-skia"}]
param([string]$Label, [string]$Exe, [hashtable]$Env = @{})

function Run($scroll, $seconds, $settle) {
    foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
    if ($scroll) { $env:MEMBRANE_PROTO_SCROLL = "1" } else { Remove-Item env:MEMBRANE_PROTO_SCROLL -ErrorAction SilentlyContinue }
    $p = Start-Process -FilePath $Exe -PassThru
    Start-Sleep -Seconds $settle
    $ws = @(); $priv = @()
    for ($i = 0; $i -lt $seconds; $i++) {
        $p.Refresh()
        $ws += $p.WorkingSet64
        $priv += $p.PrivateMemorySize64
        Start-Sleep -Seconds 1
    }
    $p.Refresh()
    $peak = $p.PeakWorkingSet64
    Stop-Process -Id $p.Id
    foreach ($k in $Env.Keys) { Remove-Item "env:$k" }
    return @{ ws = $ws; priv = $priv; peak = $peak }
}

function MB($b) { "{0:N1}" -f ($b / 1MB) }

$idle = Run $false 5 6
$s = Run $true 20 3
"${Label}: idle working set $(MB $idle.ws[-1]) MB, private $(MB $idle.priv[-1]) MB"
"${Label}: scrolling working set avg $(MB (($s.ws | Measure-Object -Average).Average)) MB, max $(MB (($s.ws | Measure-Object -Maximum).Maximum)) MB, private max $(MB (($s.priv | Measure-Object -Maximum).Maximum)) MB, peak $(MB $s.peak) MB"
