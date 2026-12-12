<#
Measures the player's CPU and memory over a window and prints a table to paste into a PR or the README.

  perf.ps1 [-Seconds 60] [-StaticTheme <name>] [-VideoTheme <name>] [-Library <dir>]
  perf.ps1 -TrayApp [-Seconds 60] -StaticTheme <name> -VideoTheme <name>
        the tray app (aioscreenlite.exe), as installed: Playing static, Playing video, Paused
  perf.ps1 -SettingsWindow [-Seconds 20]
        the tray app's working set before the settings window opens, while it is open, and after
        it is closed (opened from the tray menu, closed with its X, through ui.ps1)

Always the real process, measured from outside (Get-Process once a second), on a made-up LCD so
no hardware is touched. CPU% is of the whole machine: CPU seconds / wall seconds / logical processors.
Paused, Stopped and LCD Off rows pin the state with an App Rule on a window this script spawns
(testwin.exe running), so they hold whatever else the PC is doing. 'no signals' is Playing with the
watchers off, to show what watching the PC costs. Writes artifacts/verification/<date>/perf.md.
#>
param([int]$Seconds = 60, [string]$StaticTheme, [string]$VideoTheme, [string]$Library, [switch]$TrayApp, [switch]$SettingsWindow)
. (Join-Path $PSScriptRoot 'common.ps1')

$exe = Join-Path $RepoRoot 'target\release\aioscreen.exe'
$app = Join-Path $RepoRoot 'target\release\aioscreenlite.exe'
if (-not (Test-Path $exe) -or -not (Test-Path $app)) { Push-Location $RepoRoot; try { & cargo build --release --locked -p aioscreen -p aioscreenlite | Out-Null } finally { Pop-Location } }
$cpus = [Environment]::ProcessorCount
$libArgs = @(if ($Library) { '--library'; (Resolve-Path $Library).Path })
$cacheArgs = @('--cache', (Join-Path $env:TEMP 'aioscreen-perf-cache'))
if (-not $StaticTheme) {
    $line = & $exe themes --dry-run @libArgs 2>$null | Where-Object { $_ -match '^\s{2}.+?\s{2,}image\s' } | Select-Object -First 1
    $StaticTheme = ($line -replace '^\s{2}(.+?)\s{2,}image\s.*$', '$1')
}

$testwin = Join-Path (Split-Path $exe) 'testwin.exe'
function Measure-Play([string]$theme, [string]$action, [switch]$NoSignals) {
    $extra = @()
    $holder = $null
    if ($action) {
        # Pin the state: while testwin.exe runs, take $action.
        $file = Join-Path $env:TEMP "aioscreen-perf-$action.toml"
        "[[app_rule]]`nprogram = `"testwin.exe`"`nwhen = `"running`"`naction = `"$action`"`n" | Set-Content $file
        $extra = @('--settings', $file)
        $holder = Start-Process -FilePath $testwin -ArgumentList @('--mode', 'normal', '--seconds', ($Seconds + 30)) -PassThru -WindowStyle Minimized
    } elseif ($NoSignals) { $extra = @('--no-signals') }
    else {
        # Watching the PC, but with every Trigger on keep running: a maximized window of the
        # user's own must not turn a Playing row into a Paused one.
        $file = Join-Path $env:TEMP 'aioscreen-perf-quiet.toml'
        "[triggers]`nfocused = `"keep`"`nmaximized = `"keep`"`nfullscreen = `"keep`"`naudio = `"keep`"`ndisplay_asleep = `"keep`"`n" | Set-Content $file
        $extra = @('--settings', $file)
    }
    $p = Start-Process -FilePath $exe -ArgumentList (@('play', "`"$theme`"", '--dry-run', '--seconds', ($Seconds + 20)) + $libArgs + $cacheArgs + $extra) -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 3   # startup is not steady state
    $p.Refresh(); $cpu0 = $p.TotalProcessorTime.TotalSeconds; $t0 = Get-Date
    $ws = @()
    try {
        for ($i = 0; $i -lt $Seconds; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); if ($p.HasExited) { throw "the player exited early" }; $ws += $p.WorkingSet64 }
        $cpu = ($p.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds / $cpus * 100
    } finally {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        if ($holder) { Stop-Process -Id $holder.Id -Force -ErrorAction SilentlyContinue }
    }
    [pscustomobject]@{ Cpu = $cpu; Mean = ($ws | Measure-Object -Average).Average / 1MB; Max = ($ws | Measure-Object -Maximum).Maximum / 1MB }
}

function Theme-Id([string]$name) {
    $line = & $exe themes --dry-run @libArgs 2>$null | Where-Object { $_ -match "^\s{2}$([regex]::Escape($name))\s" } | Select-Object -First 1
    if (-not $line) { throw "no Theme '$name'" }
    ($line -replace '^.*\((.+)\)\s*$', '$1')
}

# The tray app on a made-up LCD, with its own settings file; waits for its first frame.
function Start-App([string]$settingsText, [string[]]$extra = @()) {
    $file = Join-Path $env:TEMP "aioscreen-perf-app-$PID.toml"
    $settingsText | Set-Content $file
    $pipe = "aioscreen-perf-$PID"
    $p = Start-Process -FilePath $app -ArgumentList (@('--dry-run', '--settings', "`"$file`"", '--diag-pipe', $pipe) + $libArgs + $cacheArgs + $extra) -PassThru
    $deadline = (Get-Date).AddSeconds(600)   # a first Frame Cache build takes a while
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        if ($p.HasExited) { throw 'the tray app exited during startup' }
        $d = Get-Diag $exe $pipe
        if ($d -and [int]$d.frames_sent -ge 1) { return $p }
    }
    throw 'the tray app sent no frame'
}

function Sample($p, [int]$secs) {
    $p.Refresh(); $cpu0 = $p.TotalProcessorTime.TotalSeconds; $t0 = Get-Date; $ws = @()
    for ($i = 0; $i -lt $secs; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); if ($p.HasExited) { throw 'the tray app exited early' }; $ws += $p.WorkingSet64 }
    [pscustomobject]@{ Cpu = ($p.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds / $cpus * 100; Mean = ($ws | Measure-Object -Average).Average / 1MB; Max = ($ws | Measure-Object -Maximum).Maximum / 1MB }
}

if ($SettingsWindow) {
    $ui = Join-Path $PSScriptRoot 'ui.ps1'
    $p = Start-App "debounce_ms = 500`n" @('--test-ui')
    try {
        Start-Sleep -Seconds 5
        $before = Sample $p $Seconds
        & $ui tray-menu | Out-Null; & $ui menu-invoke 'Settings' | Out-Null
        for ($i = 0; $i -lt 40 -and -not ((& $ui windows) -match 'AIOScreenLite settings'); $i++) { Start-Sleep -Milliseconds 250 }
        Start-Sleep -Seconds 3
        $open = Sample $p $Seconds
        & $ui close 'AIOScreenLite settings' | Out-Null
        Start-Sleep -Seconds 3
        $after = Sample $p $Seconds
    } finally { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    $t = @('| Tray app | Working set, mean | Working set, max | CPU |', '| --- | --- | --- | --- |')
    $t += '| Before the settings window opens | {0:N1} MB | {1:N1} MB | {2:N2} % |' -f $before.Mean, $before.Max, $before.Cpu
    $t += '| Settings window open | {0:N1} MB | {1:N1} MB | {2:N2} % |' -f $open.Mean, $open.Max, $open.Cpu
    $t += '| After it is closed | {0:N1} MB | {1:N1} MB | {2:N2} % |' -f $after.Mean, $after.Max, $after.Cpu
    $t += ''
    $t += 'The window adds {0:N1} MB while open; {1:N1} MB of it is returned when it closes.' -f ($open.Mean - $before.Mean), ($open.Mean - $after.Mean)
    $table = ($t -join "`n") + "`n`n$Seconds s per row, commit $((& git -C $RepoRoot rev-parse --short HEAD).Trim()), release build, fake LCD."
    $dir = Join-Path $RepoRoot "artifacts\verification\$(Get-Date -Format yyyy-MM-dd)"
    New-Item -ItemType Directory -Force $dir | Out-Null
    $table | Tee-Object (Join-Path $dir 'perf-settings-window.md')
    return
}

if ($TrayApp) {
    if (-not $StaticTheme -or -not $VideoTheme) { throw '-TrayApp needs -StaticTheme and -VideoTheme' }
    $testwin = Join-Path (Split-Path $exe) 'testwin.exe'
    $quiet = "[triggers]`nfocused = `"keep`"`nmaximized = `"keep`"`nfullscreen = `"keep`"`naudio = `"keep`"`ndisplay_asleep = `"keep`"`n"
    $rule = "[[app_rule]]`nprogram = `"testwin.exe`"`nwhen = `"running`"`naction = `"pause`"`n"
    $t = @("| Scenario (tray app) | CPU (of $cpus threads) | Working set, mean | Working set, max |", '| --- | --- | --- | --- |')
    foreach ($row in @(
            @("Playing static (`"$StaticTheme`")", $StaticTheme, $false),
            @("Playing video (`"$VideoTheme`", 30 fps)", $VideoTheme, $false),
            @("Paused (`"$VideoTheme`")", $VideoTheme, $true))) {
        $holder = $null
        if ($row[2]) { $holder = Start-Process -FilePath $testwin -ArgumentList @('--mode', 'normal', '--seconds', ($Seconds + 120)) -PassThru -WindowStyle Minimized }
        $p = Start-App ("theme = `"$(Theme-Id $row[1])`"`n" + $quiet + $(if ($row[2]) { $rule } else { '' }))
        try { Start-Sleep -Seconds 3; $m = Sample $p $Seconds }
        finally { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; if ($holder) { Stop-Process -Id $holder.Id -Force -ErrorAction SilentlyContinue } }
        $t += "| $($row[0]) | {0:N2} % | {1:N1} MB | {2:N1} MB |" -f $m.Cpu, $m.Mean, $m.Max
    }
    $t += "| Vendor App (LOVINGCOOL MONITOR), static image, from #1 | 6.8 % | 520 MB | - |"
    $table = ($t -join "`n") + "`n`n$Seconds s per row, commit $((& git -C $RepoRoot rev-parse --short HEAD).Trim()), release build, fake LCD (the real one adds the serial writes)."
    $dir = Join-Path $RepoRoot "artifacts\verification\$(Get-Date -Format yyyy-MM-dd)"
    New-Item -ItemType Directory -Force $dir | Out-Null
    $table | Tee-Object (Join-Path $dir 'perf-tray-app.md')
    return
}

$rows = @("| Scenario | CPU (of $cpus threads) | Working set, mean | Working set, max |", '| --- | --- | --- | --- |')
function Add-Row([string]$label, $m) { $script:rows += "| $label | {0:N2} % | {1:N1} MB | {2:N1} MB |" -f $m.Cpu, $m.Mean, $m.Max }
Add-Row "Playing static (`"$StaticTheme`"), no signals" (Measure-Play $StaticTheme -NoSignals)
Add-Row "Playing static (`"$StaticTheme`"), watching the PC" (Measure-Play $StaticTheme)
Add-Row 'Paused (static)' (Measure-Play $StaticTheme 'pause')
Add-Row 'Stopped (static)' (Measure-Play $StaticTheme 'stop')
Add-Row 'LCD Off (static)' (Measure-Play $StaticTheme 'lcd-off')
if ($VideoTheme) {
    Add-Row "Playing video (`"$VideoTheme`")" (Measure-Play $VideoTheme)
    Add-Row 'Paused (video)' (Measure-Play $VideoTheme 'pause')
    Add-Row 'Stopped (video)' (Measure-Play $VideoTheme 'stop')
}

$table = ($rows -join "`n") + "`n`n$Seconds s per row, commit $((& git -C $RepoRoot rev-parse --short HEAD).Trim()), release build, fake LCD."
$dir = Join-Path $RepoRoot "artifacts\verification\$(Get-Date -Format yyyy-MM-dd)"
New-Item -ItemType Directory -Force $dir | Out-Null
$table | Tee-Object (Join-Path $dir 'perf.md')
