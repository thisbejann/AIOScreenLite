<#
Builds the commit under test, then starts, checks and stops the player a verification run drives.

  session.ps1 launch [-Sha <sha>] [-Theme <name>] [-Fake] [-Library <dir>] [-Settings <settings.toml>] [-PreviewFile <path>]
        build <sha> (default HEAD) in its own worktree, refuse while the Vendor App is running
        (unless -Fake), start `aioscreen play` with Frame Tap and Diag on, wait for its first frame
  session.ps1 doctor     read-only: is the player this run started the one that is running?
  session.ps1 cleanup    stop the player; with a real LCD, turn it off; delete the session state

-Fake plays on a made-up LCD (--dry-run): nothing touches COM4, and the Vendor App may run.
-PreviewFile makes the player Edit Preview the Theme document in that file while it exists (see features/edit-preview.md).
State lives in %TEMP%\aioscreenlite-verify\session.json. Evidence (artifacts/) is never touched.
#>
param(
    [Parameter(Mandatory)][ValidateSet('launch', 'doctor', 'cleanup')][string]$Command,
    [string]$Sha, [string]$Theme, [switch]$Fake, [string]$Library, [string]$Settings, [string]$PreviewFile
)
. (Join-Path $PSScriptRoot 'common.ps1')

function Vendor-Message($vendor) {
    "the Vendor App is running (pid $(($vendor | % Id) -join ', ')) and holds COM4. It runs elevated, so an agent cannot close it: " +
    "ask the user to quit LOVINGCOOL MONITOR from its tray icon, or verify with -Fake."
}

switch ($Command) {
    'launch' {
        if (Read-State) { throw "A session is already recorded in $StateFile. Run 'session.ps1 cleanup' first." }
        $vendor = Get-Vendor
        if ($vendor -and -not $Fake) { Write-Output "FAIL $(Vendor-Message $vendor)"; exit 1 }

        $sha = if ($Sha) { (& git -C $RepoRoot rev-parse $Sha).Trim() } else { (& git -C $RepoRoot rev-parse HEAD).Trim() }
        $tree = Join-Path (Split-Path $RepoRoot -Parent) 'AIOScreenLite-verify'
        if (Test-Path $tree) { & git -C $RepoRoot worktree remove --force $tree }
        & git -C $RepoRoot worktree add --detach $tree $sha | Out-Null
        Push-Location $tree
        $ErrorActionPreference = 'Continue'   # cargo reports progress on stderr
        try { & cargo build --release --locked -p aioscreen; if ($LASTEXITCODE) { throw 'cargo build failed' } } finally { Pop-Location; $ErrorActionPreference = 'Stop' }
        $exe = Join-Path $tree 'target\release\aioscreen.exe'

        $libArgs = @(if ($Library) { '--library'; (Resolve-Path $Library).Path })
        $dry = @(if ($Fake) { '--dry-run' })
        if (-not $Theme) {
            # The first Theme with a still image, so the run is a static Theme.
            $line = & $exe themes @dry @libArgs 2>$null | Where-Object { $_ -match '^\s{2}.+?\s{2,}image\s' } | Select-Object -First 1
            if (-not $line) { throw 'no image Theme found; pass -Theme' }
            $Theme = ($line -replace '^\s{2}(.+?)\s{2,}image\s.*$', '$1')
        }

        $tap = Join-Path $StateDir 'tap'
        New-Item -ItemType Directory -Force $StateDir | Out-Null
        if (Test-Path $tap) { Remove-Item $tap -Recurse -Force }
        # -Settings pins the Triggers a run uses; --test-signals lets scenario.ps1 fake a sleeping display.
        $settingsArgs = @(if ($Settings) { '--settings'; (Resolve-Path $Settings).Path })
        $testArgs = @(if ($Fake) { '--test-signals' })
        $previewArgs = @(if ($PreviewFile) { '--preview-file'; [IO.Path]::GetFullPath($PreviewFile) })
        $playArgs = @('play', $Theme) + $dry + $libArgs + $settingsArgs + $testArgs + $previewArgs + @('--tap', $tap, '--diag-pipe', $PipeName)
        $proc = Start-Process -FilePath $exe -ArgumentList ($playArgs | % { if ($_ -match ' ') { "`"$_`"" } else { $_ } }) -PassThru -WindowStyle Hidden
        [pscustomobject]@{ Pid = $proc.Id; Exe = $exe; Tap = $tap; Pipe = $PipeName; Fake = [bool]$Fake; Sha = $sha; Theme = $Theme; Tree = $tree; Since = (Get-Date).ToString('o') } |
            ConvertTo-Json | Set-Content $StateFile -Encoding UTF8

        $deadline = (Get-Date).AddSeconds(30)
        $failure = "aioscreen pid=$($proc.Id) sent no frame within 30 s"
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 500
            if ($proc.HasExited) { $failure = "aioscreen exited with code $($proc.ExitCode) during startup (run it by hand to see why)"; break }
            $d = Get-Diag $exe $PipeName
            if ($d -and [int]$d.frames_sent -ge 1) {
                "ready: pid=$($proc.Id) sha=$($sha.Substring(0, 8)) theme=`"$Theme`" $(if ($Fake) { 'fake LCD' } else { 'real LCD' })"
                "  exe: $exe"
                "  tap: $tap"
                return
            }
        }
        # A failed launch leaves nothing recorded, so the next launch starts clean.
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Remove-Item $StateFile -Force
        throw $failure
    }

    'doctor' {
        $state = Read-State
        if (-not $state) { 'FAIL no session recorded; run session.ps1 launch'; exit 1 }
        $problems = @()
        "session: pid=$($state.Pid) sha=$($state.Sha.Substring(0, 8)) theme=`"$($state.Theme)`" $(if ($state.Fake) { 'fake LCD' } else { 'real LCD' })"

        $ours = Get-Ours $state
        if (-not $ours) { $problems += "our pid $($state.Pid) is not running $($state.Exe)" }
        foreach ($p in @(Get-Process aioscreen -ErrorAction SilentlyContinue) | Where-Object { $_.Id -ne $state.Pid }) {
            $problems += "another aioscreen is running: pid=$($p.Id) $($p.Path)"
        }
        $head = (& git -C $RepoRoot rev-parse HEAD).Trim()
        if ($head -ne $state.Sha) { "note: the repo is at $($head.Substring(0, 8)) now; the player runs $($state.Sha.Substring(0, 8))" }

        $vendor = Get-Vendor
        if ($vendor) {
            if ($state.Fake) { "note: the Vendor App is running and holds COM4; the fake LCD never opens it" }
            else { $problems += Vendor-Message $vendor }
        }

        if ($ours) {
            $d = Get-Diag $state.Exe $state.Pipe
            if (-not $d) { $problems += "Diag pipe '$($state.Pipe)' does not answer" }
            else { "diag: state=$($d.state) reason=$($d.reason) frames=$($d.frames_sent) fps=$($d.fps) cpu=$($d.cpu_percent)% ws=$($d.working_set_mb) MB" }
            $n = @(Get-ChildItem $state.Tap -Filter *.jpg -ErrorAction SilentlyContinue).Count
            if ($n -lt 1) { $problems += "Frame Tap folder $($state.Tap) holds no frame" } else { "tap: $n frame(s) in $($state.Tap)" }
        }
        if ($problems) { $problems | % { "FAIL $_" }; exit 1 }
        'OK the player is ours and worth driving'
    }

    'cleanup' {
        $state = Read-State
        if (-not $state) { 'nothing to clean up'; return }
        $ours = Get-Ours $state
        if ($ours) { Stop-Process -Id $ours.Id -Force; $ours.WaitForExit(5000) | Out-Null; "stopped pid=$($ours.Id)" } else { "pid=$($state.Pid) already gone" }
        # A killed player cannot turn the LCD off itself.
        if (-not $state.Fake -and (Test-Path $state.Exe)) { & $state.Exe off; 'LCD turned off' }
        Remove-Item $StateFile -Force
        "session state removed. The build worktree $($state.Tree) stays; remove it with: git worktree remove --force $($state.Tree)"
    }
}
