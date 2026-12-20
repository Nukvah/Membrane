<#
Window memory leak test for Windows.

Starts the installed Membrane with a fresh, separate profile, adds the latest official
Ubuntu desktop and server torrents (more than 30 minutes of data at the default cap),
caps the speed, and samples the memory of membrane.exe and of the window's WebView2
processes until the time is up. Then it quits that Membrane and writes a summary.

A leak shows as memory that keeps climbing after the first minutes. A window leak shows in
the WebView2 group, an engine leak in membrane.exe.

  powershell -ExecutionPolicy Bypass -File window-leak-test.ps1
  powershell -ExecutionPolicy Bypass -File window-leak-test.ps1 -Minutes 120

Your own Membrane, its torrents and settings are not touched. Quit it before the test, so
both don't share the connection.
#>
param(
    [double]$Minutes = 30,
    # Download cap in megabytes per second.
    [double]$DownMBps = 2,
    # Upload cap in kilobits per second (256 kbit/s = 32 kB/s).
    [double]$UpKbps = 256,
    [int]$EverySeconds = 15,
    # Minutes at the start left out of the trend: the window and caches settle first.
    [double]$WarmupMinutes = 5,
    # Where the test profile, the downloads and the results go.
    [string]$Folder = (Join-Path $env:TEMP ("membrane-leak-test-" + (Get-Date -Format "yyyyMMdd-HHmmss"))),
    [string]$Exe = (Join-Path $env:LOCALAPPDATA "Programs\Membrane\membrane.exe")
)

$ErrorActionPreference = "Stop"

function Say($text) { Write-Host $text }

if (-not (Test-Path $Exe)) {
    throw "Membrane not found at $Exe. Pass -Exe with the path to membrane.exe."
}
$version = (Get-Item $Exe).VersionInfo.ProductVersion
if (-not $version) { $version = "unknown" }

while (Get-Process -Name membrane -ErrorAction SilentlyContinue) {
    Say "Membrane is running. Quit it first (tray icon > Quit), then press Enter."
    [void](Read-Host)
}

$state = Join-Path $Folder "profile"
$downloads = Join-Path $Folder "downloads"
$torrents = Join-Path $Folder "torrents"
New-Item -ItemType Directory -Force -Path $state, $downloads, $torrents | Out-Null
# An empty settings file: defaults, and no welcome page.
Set-Content -Path (Join-Path $state "settings.toml") -Value "" -Encoding Ascii

# The newest Ubuntu LTS desktop and server torrents, from the official release page.
$base = "https://releases.ubuntu.com/noble/"
Say "Fetching the Ubuntu torrent list from $base"
$page = (Invoke-WebRequest -Uri $base -UseBasicParsing).Content
$names = [regex]::Matches($page, 'href="(ubuntu-([0-9.]+)-(desktop|live-server)-amd64\.iso\.torrent)"') |
    ForEach-Object { [pscustomobject]@{ Name = $_.Groups[1].Value; Version = [version]$_.Groups[2].Value; Kind = $_.Groups[3].Value } } |
    Group-Object Kind |
    ForEach-Object { $_.Group | Sort-Object Version -Descending | Select-Object -First 1 }
if (-not $names) { throw "No Ubuntu torrents found on $base" }
$files = @()
foreach ($n in $names) {
    $path = Join-Path $torrents $n.Name
    Invoke-WebRequest -Uri ($base + $n.Name) -OutFile $path -UseBasicParsing
    $files += $path
    Say "  $($n.Name)"
}

$downLimit = [int]($DownMBps * 1024 * 1024)
$upLimit = [int]($UpKbps * 1000 / 8)
$env:MEMBRANE_DOWN_LIMIT = "$downLimit"
$env:MEMBRANE_UP_LIMIT = "$upLimit"

# Two sources are added at once, without the add dialog.
$argList = @("--state", "`"$state`"", "--dir", "`"$downloads`"") + ($files | ForEach-Object { "`"$_`"" })
$app = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru
Say ""
Say "Membrane $version started (process $($app.Id)), capped at $DownMBps MB/s down, $UpKbps kbit/s up."
Say "Leave the window open and visible, as you normally use it (opening a torrent's details is fine)."
Say "Sampling every $EverySeconds s for $Minutes minutes. Ctrl+C stops early (the summary is then skipped)."
Say ""

# membrane.exe and everything it started (WebView2's browser, GPU and renderer processes).
function Get-Tree([int]$root) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, WriteTransferCount
    $ids = @($root)
    $added = $true
    while ($added) {
        $added = $false
        foreach ($p in $all) {
            if (($ids -contains [int]$p.ParentProcessId) -and -not ($ids -contains [int]$p.ProcessId)) {
                $ids += [int]$p.ProcessId
                $added = $true
            }
        }
    }
    $all | Where-Object { $ids -contains [int]$_.ProcessId }
}

$csv = Join-Path $Folder "memory.csv"
"seconds,group,processes,private_mb,private_ws_mb,working_set_mb,handles,written_mb" | Set-Content -Path $csv -Encoding Ascii

$samples = New-Object System.Collections.Generic.List[object]
$start = Get-Date
$end = $start.AddMinutes($Minutes)
try {
while ((Get-Date) -lt $end) {
    if ($app.HasExited) { Say "Membrane exited (code $($app.ExitCode)). Stopping."; break }
    $t = [int]((Get-Date) - $start).TotalSeconds
    $tree = Get-Tree $app.Id
    $ids = @($tree | ForEach-Object { [int]$_.ProcessId })
    # Private working set is Task Manager's "Memory" column.
    $ws = @{}
    Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property IDProcess, WorkingSetPrivate -ErrorAction SilentlyContinue |
        Where-Object { $ids -contains [int]$_.IDProcess } |
        ForEach-Object { $ws[[int]$_.IDProcess] = [double]$_.WorkingSetPrivate }
    # What membrane.exe has written so far (the downloads), to see the download moving.
    # File sizes would not tell: the files are full size from the start.
    $written = ($tree | Where-Object { $_.ProcessId -eq $app.Id } | Select-Object -First 1).WriteTransferCount
    $gotMb = [math]::Round(([double]$written) / 1MB, 0)
    $line = @()
    foreach ($group in @("membrane", "webview2")) {
        $members = @(if ($group -eq "membrane") { $tree | Where-Object { $_.ProcessId -eq $app.Id } }
                     else { $tree | Where-Object { $_.ProcessId -ne $app.Id } })
        $priv = 0.0; $pws = 0.0; $set = 0.0; $handles = 0
        foreach ($m in $members) {
            $p = Get-Process -Id $m.ProcessId -ErrorAction SilentlyContinue
            if (-not $p) { continue }
            $priv += $p.PrivateMemorySize64; $set += $p.WorkingSet64; $handles += $p.HandleCount
            if ($ws.ContainsKey([int]$m.ProcessId)) { $pws += $ws[[int]$m.ProcessId] }
        }
        $row = [pscustomobject]@{
            Seconds = $t; Group = $group; Count = $members.Count
            Private = [math]::Round($priv / 1MB, 1); PrivateWs = [math]::Round($pws / 1MB, 1)
            WorkingSet = [math]::Round($set / 1MB, 1); Handles = $handles
        }
        $samples.Add($row)
        "$t,$group,$($row.Count),$($row.Private),$($row.PrivateWs),$($row.WorkingSet),$handles,$gotMb" | Add-Content -Path $csv -Encoding Ascii
        $line += "{0} {1} MB ({2} proc)" -f $group, $row.PrivateWs, $row.Count
    }
    Say ("{0,5} min  {1}  |  written {2} MB" -f [math]::Round($t / 60, 1), ($line -join "  |  "), $gotMb)
    Start-Sleep -Seconds $EverySeconds
}
} finally {
    # Also on Ctrl+C: the test Membrane never outlives the test.
    if (-not $app.HasExited) {
        Say ""
        Say "Quitting the test Membrane..."
        & $Exe --state $state --quit
        if (-not $app.WaitForExit(35000)) { Stop-Process -Id $app.Id -ErrorAction SilentlyContinue }
    }
}

# Least squares slope, in MB per hour.
function Get-Slope($points, $field) {
    $n = $points.Count
    if ($n -lt 3) { return 0 }
    $mx = ($points | Measure-Object Seconds -Average).Average
    $my = ($points | Measure-Object $field -Average).Average
    $num = 0.0; $den = 0.0
    foreach ($p in $points) { $num += ($p.Seconds - $mx) * ($p.$field - $my); $den += [math]::Pow($p.Seconds - $mx, 2) }
    if ($den -eq 0) { return 0 }
    return $num / $den * 3600
}

$report = @()
$report += "Membrane $version, $Minutes min, $DownMBps MB/s down, $UpKbps kbit/s up, sample every $EverySeconds s."
$report += "Trend left out the first $WarmupMinutes min. Memory = private working set (Task Manager's Memory column)."
$report += ""
foreach ($group in @("membrane", "webview2")) {
    $all = @($samples | Where-Object { $_.Group -eq $group })
    $steady = @($all | Where-Object { $_.Seconds -ge $WarmupMinutes * 60 })
    if ($all.Count -eq 0) { continue }
    if ($steady.Count -lt 3) { $steady = $all }
    $field = "PrivateWs"
    if (($all | Measure-Object PrivateWs -Maximum).Maximum -eq 0) { $field = "Private" }
    $slope = Get-Slope $steady $field
    $commitSlope = Get-Slope $steady "Private"
    $handleSlope = Get-Slope $steady "Handles"
    $first = $steady[0].$field; $last = $all[-1].$field
    $peak = ($all | Measure-Object $field -Maximum).Maximum
    $verdict = if ($slope -lt 10) { "flat, no sign of a leak" }
               elseif ($slope -lt 50) { "slow climb, run -Minutes 120 to tell a leak from a cache filling up" }
               else { "climbing steadily, looks like a leak" }
    $report += ("{0,-9} start {1:0} MB, end {2:0} MB, peak {3:0} MB, trend {4:+0;-0} MB/h (private bytes {5:+0;-0} MB/h, handles {6:+0;-0}/h): {7}" -f `
        $group, $first, $last, $peak, $slope, $commitSlope, $handleSlope, $verdict)
}
$report += ""
$report += "Samples: $csv"
$summary = Join-Path $Folder "summary.txt"
$report | Set-Content -Path $summary -Encoding Ascii
Say ""
$report | ForEach-Object { Say $_ }
Say ""
Say "Downloads and the test profile are in $Folder. Delete that folder when done."
