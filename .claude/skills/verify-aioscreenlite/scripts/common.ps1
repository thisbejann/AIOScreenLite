# Shared by session.ps1, scenario.ps1, perf.ps1 and ui.ps1 (dot-sourced).
$ErrorActionPreference = 'Stop'
$env:PATH += ";$env:USERPROFILE\.cargo\bin"

$RepoRoot = (& git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
$StateDir = Join-Path $env:TEMP 'aioscreenlite-verify'
$StateFile = Join-Path $StateDir 'session.json'
$PipeName = 'aioscreenlite-verify'
$VendorDir = 'C:\Program Files\LOVINGCOOL MONITOR'

function Read-State { if (Test-Path $StateFile) { Get-Content $StateFile -Raw | ConvertFrom-Json } }

# The player this session launched, or $null if it is gone or the PID was reused.
function Get-Ours($state) {
    if (-not $state) { return $null }
    $p = Get-Process -Id $state.Pid -ErrorAction SilentlyContinue
    if ($p -and $p.Path -eq $state.Exe) { $p }
}

# Processes running from the Vendor App's install folder.
function Get-Vendor {
    @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($VendorDir, 'OrdinalIgnoreCase') })
}

# `aioscreen diag` as a hashtable, or $null when no player answers.
function Get-Diag($exe, $pipe) {
    # No player answering is a normal result: stderr must not become an exception.
    $ErrorActionPreference = 'Continue'
    $out = & $exe diag --pipe $pipe 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $out) { return $null }
    $h = @{}
    foreach ($l in $out) { $k, $v = $l -split '=', 2; if ($v -ne $null) { $h[$k] = $v } }
    $h
}
