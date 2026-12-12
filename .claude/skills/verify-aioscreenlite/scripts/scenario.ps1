<#
Puts the PC into a real Trigger state with windows this script spawns (never the user's own).

  scenario.ps1 focus|maximized|fullscreen [-Monitor N]   a test window in that state on monitor N (default 0)
  scenario.ps1 tone                                       a test window playing a quiet tone (a real audio session)
  scenario.ps1 display-off [-Seconds N]                   turn every monitor off for N seconds (default 8), then on
  scenario.ps1 display-sim -State off|on                  fake the display-asleep signal; no monitor is touched (needs launch -Fake)
  scenario.ps1 clear                                      close every window and tone this script started
  scenario.ps1 list                                       what is running

Each state prints the window's own report (`ready mode=… zoomed=… covers_monitor=… foreground=… tone=…`).
That report says the state is real; whether the player reacted is Diag's to say.
display-off blanks the real monitors: run it only when nobody is at the PC.
#>
param(
    [Parameter(Mandatory)][ValidateSet('focus', 'maximized', 'fullscreen', 'tone', 'display-off', 'display-sim', 'clear', 'list')][string]$Name,
    [int]$Monitor = 0, [int]$Seconds = 8, [ValidateSet('off', 'on')][string]$State = 'off'
)
. (Join-Path $PSScriptRoot 'common.ps1')

$WindowsFile = Join-Path $StateDir 'windows.json'
function Read-Windows { if (Test-Path $WindowsFile) { foreach ($w in (ConvertFrom-Json (Get-Content $WindowsFile -Raw))) { $w } } }

function Start-Window([string[]]$testwinArgs) {
    $state = Read-State
    if (-not $state) { throw 'no session: run session.ps1 launch first (it builds testwin too)' }
    $testwin = Join-Path (Split-Path $state.Exe) 'testwin.exe'
    if (-not (Test-Path $testwin)) { throw "$testwin is missing: the session build predates testwin" }
    $out = Join-Path $StateDir ("testwin-{0}.txt" -f [guid]::NewGuid().ToString('N').Substring(0, 8))
    $p = Start-Process -FilePath $testwin -ArgumentList ($testwinArgs | % { if ("$_" -match ' ') { "`"$_`"" } else { "$_" } }) -PassThru -RedirectStandardOutput $out
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 200
        if ($p.HasExited) { throw "testwin exited with code $($p.ExitCode)" }
        $line = Get-Content $out -ErrorAction SilentlyContinue | Where-Object { $_ -like 'ready*' } | Select-Object -First 1
        if ($line) {
            ConvertTo-Json -InputObject (@(Read-Windows) + [pscustomobject]@{ Pid = $p.Id; Mode = $testwinArgs[1] }) | Set-Content $WindowsFile
            return $line
        }
    }
    Stop-Process -Id $p.Id -Force
    throw 'testwin never reported ready'
}

switch ($Name) {
    { $_ -in 'focus', 'maximized', 'fullscreen' } {
        $mode = if ($_ -eq 'focus') { 'normal' } else { $_ }
        Start-Window @('--mode', $mode, '--monitor', $Monitor, '--title', "AIOScreenLite scenario $_")
    }
    'tone' { Start-Window @('--mode', 'normal', '--tone', '--title', 'AIOScreenLite scenario tone') }
    'display-off' {
        Add-Type -Namespace Win -Name Power -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);'
        $broadcast = [IntPtr]0xFFFF
        [Win.Power]::SendMessage($broadcast, 0x0112, [IntPtr]0xF170, [IntPtr]2) | Out-Null   # WM_SYSCOMMAND, SC_MONITORPOWER, off
        "monitors off for $Seconds s"
        Start-Sleep -Seconds $Seconds
        [Win.Power]::SendMessage($broadcast, 0x0112, [IntPtr]0xF170, [IntPtr]-1) | Out-Null  # on
        'monitors on'
    }
    'display-sim' {
        # The display-asleep path without touching a monitor: posts the player's developer message
        # (the player must run with -Fake, which starts it with --test-signals). `-State off|on`.
        $session = Read-State
        if (-not $session) { throw 'no session: run session.ps1 launch -Fake first' }
        $testwin = Join-Path (Split-Path $session.Exe) 'testwin.exe'
        & $testwin --post-display $State --player $session.Pid
    }
    'list' { Read-Windows | % { $p = Get-Process -Id $_.Pid -ErrorAction SilentlyContinue; "pid=$($_.Pid) mode=$($_.Mode) $(if ($p) { 'running' } else { 'gone' })" } }
    'clear' {
        foreach ($w in Read-Windows) { Stop-Process -Id $w.Pid -Force -ErrorAction SilentlyContinue }
        Remove-Item $WindowsFile -Force -ErrorAction SilentlyContinue
        Get-ChildItem $StateDir -Filter 'testwin-*.txt' -ErrorAction SilentlyContinue | Remove-Item -Force
        'cleared'
    }
}
