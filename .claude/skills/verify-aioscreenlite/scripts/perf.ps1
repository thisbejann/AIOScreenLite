<#
Measures the player's CPU and memory over a window and prints a table to paste into a PR or the README.

  perf.ps1 [-Seconds 60] [-StaticTheme <name>] [-VideoTheme <name>] [-Library <dir>]

Always the real process, measured from outside (Get-Process once a second), on a made-up LCD so
no hardware is touched. CPU% is of the whole machine: CPU seconds / wall seconds / logical processors.
Paused, Stopped and LCD Off rows pin the state with an App Rule on a window this script spawns
(testwin.exe running), so they hold whatever else the PC is doing. 'no signals' is Playing with the
watchers off, to show what watching the PC costs. Writes artifacts/verification/<date>/perf.md.
#>
param([int]$Seconds = 60, [string]$StaticTheme, [string]$VideoTheme, [string]$Library)
. (Join-Path $PSScriptRoot 'common.ps1')

$exe = Join-Path $RepoRoot 'target\release\aioscreen.exe'
if (-not (Test-Path $exe)) { Push-Location $RepoRoot; try { & cargo build --release --locked -p aioscreen | Out-Null } finally { Pop-Location } }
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
