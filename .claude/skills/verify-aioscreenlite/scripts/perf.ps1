<#
Measures the player's CPU and memory over a window and prints a table to paste into a PR or the README.

  perf.ps1 [-Seconds 60] [-StaticTheme <name>] [-VideoTheme <name>] [-Library <dir>]

Always the real process, measured from outside (Get-Process once a second), on a made-up LCD so
no hardware is touched. CPU% is of the whole machine: CPU seconds / wall seconds / logical processors.
Rows whose feature has not landed print n/a: Playing video needs the Frame Cache (#5), Paused needs
Playback States (#6). Writes artifacts/verification/<date>/perf.md.
#>
param([int]$Seconds = 60, [string]$StaticTheme, [string]$VideoTheme, [string]$Library)
. (Join-Path $PSScriptRoot 'common.ps1')

$exe = Join-Path $RepoRoot 'target\release\aioscreen.exe'
if (-not (Test-Path $exe)) { Push-Location $RepoRoot; try { & cargo build --release --locked -p aioscreen | Out-Null } finally { Pop-Location } }
$cpus = [Environment]::ProcessorCount
$libArgs = @(if ($Library) { '--library'; (Resolve-Path $Library).Path })
if (-not $StaticTheme) {
    $line = & $exe themes --dry-run @libArgs 2>$null | Where-Object { $_ -match '^\s{2}.+?\s{2,}image\s' } | Select-Object -First 1
    $StaticTheme = ($line -replace '^\s{2}(.+?)\s{2,}image\s.*$', '$1')
}

function Measure-Play([string]$theme) {
    $p = Start-Process -FilePath $exe -ArgumentList (@('play', "`"$theme`"", '--dry-run', '--seconds', ($Seconds + 5)) + $libArgs) -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 3   # startup is not steady state
    $p.Refresh(); $cpu0 = $p.TotalProcessorTime.TotalSeconds; $t0 = Get-Date
    $ws = @()
    try {
        for ($i = 0; $i -lt $Seconds; $i++) { Start-Sleep -Seconds 1; $p.Refresh(); if ($p.HasExited) { throw "the player exited early" }; $ws += $p.WorkingSet64 }
        $cpu = ($p.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds / $cpus * 100
    } finally { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    [pscustomobject]@{ Cpu = $cpu; Mean = ($ws | Measure-Object -Average).Average / 1MB; Max = ($ws | Measure-Object -Maximum).Maximum / 1MB }
}

$rows = @("| Scenario | CPU (of $cpus threads) | Working set, mean | Working set, max |", '| --- | --- | --- | --- |')
$m = Measure-Play $StaticTheme
$rows += "| Playing static (`"$StaticTheme`") | {0:N2} % | {1:N1} MB | {2:N1} MB |" -f $m.Cpu, $m.Mean, $m.Max
$rows += if ($VideoTheme) { $m = Measure-Play $VideoTheme; "| Playing video (`"$VideoTheme`") | {0:N2} % | {1:N1} MB | {2:N1} MB |" -f $m.Cpu, $m.Mean, $m.Max } else { '| Playing video | n/a (Frame Cache, #5) | n/a | n/a |' }
$rows += '| Paused | n/a (Playback States, #6) | n/a | n/a |'

$table = ($rows -join "`n") + "`n`n$Seconds s per row, commit $((& git -C $RepoRoot rev-parse --short HEAD).Trim()), release build, fake LCD."
$dir = Join-Path $RepoRoot "artifacts\verification\$(Get-Date -Format yyyy-MM-dd)"
New-Item -ItemType Directory -Force $dir | Out-Null
$table | Tee-Object (Join-Path $dir 'perf.md')
