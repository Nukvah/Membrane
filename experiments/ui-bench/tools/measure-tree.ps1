# Memory of a program and every process it starts (for Tauri: the WebView2 browser, renderer,
# GPU and utility processes), idle and while its list scrolls.
# Usage: powershell -File tools\measure-tree.ps1 -Label tauri -Exe target\release\tauri-proto.exe
param([string]$Label, [string]$Exe)

function Tree($rootId) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $ids = @($rootId); $i = 0
    while ($i -lt $ids.Count) {
        $ids += @($all | Where-Object { $_.ParentProcessId -eq $ids[$i] } | ForEach-Object { $_.ProcessId })
        $i++
    }
    $ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
}

function Sample($rootId) {
    $ps = Tree $rootId
    # "Memory" in Task Manager is the private working set; WorkingSet64 includes shared pages.
    $priv = ($ps | ForEach-Object { (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($_.Id)").WorkingSetPrivate } | Measure-Object -Sum).Sum
    @{ count = $ps.Count; ws = ($ps | Measure-Object WorkingSet64 -Sum).Sum; pws = $priv; commit = ($ps | Measure-Object PrivateMemorySize64 -Sum).Sum; cpu = ($ps | Measure-Object -Property { $_.TotalProcessorTime.TotalSeconds } -Sum).Sum }
}

function Run($scroll) {
    if ($scroll) { $env:MEMBRANE_PROTO_SCROLL = "1" } else { Remove-Item env:MEMBRANE_PROTO_SCROLL -ErrorAction SilentlyContinue }
    $p = Start-Process -FilePath $Exe -PassThru
    Start-Sleep -Seconds 8
    $a = Sample $p.Id; $t0 = Get-Date
    Start-Sleep -Seconds 10
    $b = Sample $p.Id; $t1 = Get-Date
    Get-Process -Id ((Tree $p.Id).Id) -ErrorAction SilentlyContinue | Stop-Process -ErrorAction SilentlyContinue
    $cpu = 100 * ($b.cpu - $a.cpu) / ($t1 - $t0).TotalSeconds
    "{0} {1}: {2} processes, Task Manager memory (private working set) {3:N1} MB, working set {4:N1} MB, committed {5:N1} MB, CPU {6:N1} % of one core" -f `
        $Label, $(if ($scroll) { "scrolling" } else { "idle" }), $b.count, ($b.pws / 1MB), ($b.ws / 1MB), ($b.commit / 1MB), $cpu
}

Run $false
Run $true
