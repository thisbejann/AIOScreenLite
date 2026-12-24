<#
.SYNOPSIS
Installs AIOScreenLite: copies the player and ffmpeg, installs PawnIO for CPU temperature, and
registers a logon task that starts the player elevated without a UAC prompt.

.DESCRIPTION
Run it from an elevated PowerShell. Every step checks first and does nothing when it is already
done, so running it again is safe (and is how you update: build, then run it again).

  .\install.ps1                          install or update
  .\install.ps1 -WhatIf                  show what it would do, change nothing (no elevation needed)
  .\install.ps1 -DisableVendorAutostart  also stop both vendor apps starting at sign-in
  .\install.ps1 -Uninstall               remove the logon task and the installed files
  .\install.ps1 -RestoreVendorAutostart  let both vendor apps start at sign-in again

The vendor apps are LOVINGCOOL MONITOR and Jungle Leopard Display; neither needs to be installed.

The settings file (%APPDATA%\AIOScreenLite\settings.toml) is never touched. PawnIO is left
installed by -Uninstall; remove it with `winget uninstall namazso.PawnIO` if nothing else uses it.

.PARAMETER Exe
The aioscreenlite.exe to install. Default: the one beside this script, else target\release.

.PARAMETER Ffmpeg
The ffmpeg.exe to install beside the player, which runs it elevated to prepare video Themes and
trusts no copy on PATH. Default: the one already installed, else LOVINGCOOL MONITOR's, else the
one on PATH now. Give it to replace the installed one.

.PARAMETER InstallDir
Where the player is copied. Default: %ProgramFiles%\AIOScreenLite. The logon task runs the player
elevated, so the folder must be one only administrators can write: the script refuses a folder
that anyone else can write to (a user-writable copy would let any program become administrator at
the next sign-in by replacing the exe or planting a DLL beside it).

.PARAMETER TaskName
The logon task's name. Default: AIOScreenLite.

.PARAMETER SkipPawnIO
Do not install PawnIO or its module (CPU temperature and power then show "--").
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Exe,
    [string]$Ffmpeg,
    [string]$InstallDir = (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'AIOScreenLite'),
    [string]$TaskName = 'AIOScreenLite',
    [switch]$SkipPawnIO,
    [switch]$DisableVendorAutostart,
    [switch]$RestoreVendorAutostart,
    [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'

$VendorTasks = [ordered]@{ 'LOVINGCOOL MONITOR' = 'LOVINGCOOL_MONITOR_INTERNAL'; 'Jungle Leopard Display' = 'Jungle_Leopard_Display' }
$VendorFfmpeg = 'LOVINGCOOL MONITOR\resources\app.asar.unpacked\node_modules\@ffmpeg-installer\win32-x64\ffmpeg.exe'
$PawnIODir = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'PawnIO'
$ModuleName = 'AMDFamily17.bin'

function Step([string]$text) { Write-Host "- $text" }

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# Who may write a folder an elevated task runs from: SYSTEM, Administrators, TrustedInstaller,
# and CREATOR OWNER (whose rights go to whoever creates a file there, which only they can).
$TrustedSids = @('S-1-5-18', 'S-1-5-32-544', 'S-1-3-0',
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
# WriteData, AppendData, WriteExtendedAttributes, DeleteSubdirectoriesAndFiles, WriteAttributes,
# Delete, ChangePermissions, TakeOwnership, GENERIC_ALL, GENERIC_WRITE.
$WriteRights = 0x2 -bor 0x4 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000

function Get-Sid($identity) {
    try { $identity.Translate([Security.Principal.SecurityIdentifier]).Value } catch { "$identity" }
}

# The principals other than the trusted ones that can write $path or own it; empty when it is safe.
function Get-UntrustedWriters([string]$path) {
    $acl = Get-Acl -LiteralPath $path
    $writers = @($acl.Access | Where-Object {
            $_.AccessControlType -eq 'Allow' -and ([int64]$_.FileSystemRights -band $WriteRights) -and
            $TrustedSids -notcontains (Get-Sid $_.IdentityReference)
        } | ForEach-Object { "$($_.IdentityReference)" })
    $owner = New-Object Security.Principal.NTAccount $acl.Owner
    if ($TrustedSids -notcontains (Get-Sid $owner)) { $writers += "$($acl.Owner) (owner)" }
    $writers | Select-Object -Unique
}

function Assert-AdminOnly([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return }
    $writers = @(Get-UntrustedWriters $path)
    if (-not $writers) { Step "$path is writable only by administrators"; return }
    $why = "$path can be written by $($writers -join ', '): an elevated logon task must not run from it. Use the default folder under Program Files, or pass an -InstallDir only administrators can write."
    if ($WhatIfPreference) { Write-Warning "the install would stop here: $why" } else { throw $why }
}

# SHA-256 of a file, through .NET: Get-FileHash is missing when Windows PowerShell is started from
# PowerShell 7 (its module path points at 7's modules).
function Get-Sha256([string]$path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($path)
    try { [BitConverter]::ToString($sha.ComputeHash($stream)) } finally { $stream.Dispose(); $sha.Dispose() }
}

function Get-Task([string]$name) {
    Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue | Select-Object -First 1
}

function Set-VendorAutostart([bool]$enabled) {
    foreach ($app in $VendorTasks.Keys) {
        $name = $VendorTasks[$app]
        $task = Get-Task $name
        if (-not $task) { Step "$app has no logon task (${name}): nothing to change"; continue }
        $isOn = $task.State -ne 'Disabled'
        if ($isOn -eq $enabled) { Step "$app autostart is already $(if ($enabled) { 'on' } else { 'off' })"; continue }
        if ($PSCmdlet.ShouldProcess("scheduled task $name", $(if ($enabled) { 'Enable' } else { 'Disable' }))) {
            if ($enabled) { Enable-ScheduledTask -TaskName $name | Out-Null } else { Disable-ScheduledTask -TaskName $name | Out-Null }
            Step "$app autostart turned $(if ($enabled) { 'on' } else { 'off' })"
        }
    }
}

if (-not $WhatIfPreference -and -not (Test-Admin)) {
    throw 'Run this from an elevated PowerShell (Run as administrator): the logon task starts the player elevated, and PawnIO installs a driver. Use -WhatIf to preview without elevation.'
}

$target = Join-Path $InstallDir 'aioscreenlite.exe'

if ($Uninstall) {
    if (Get-Task $TaskName) {
        if ($PSCmdlet.ShouldProcess("scheduled task $TaskName", 'Unregister')) {
            Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
            Step "logon task $TaskName removed"
        }
    } else { Step "no logon task ${TaskName}: nothing to remove" }
    $running = @(Get-Process aioscreenlite -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target })
    foreach ($p in $running) {
        if ($PSCmdlet.ShouldProcess("aioscreenlite pid $($p.Id)", 'Stop')) { Stop-Process -Id $p.Id -Force; Step "stopped the running player (pid $($p.Id))" }
    }
    if (Test-Path $InstallDir) {
        if ($PSCmdlet.ShouldProcess($InstallDir, 'Remove folder')) { Remove-Item $InstallDir -Recurse -Force; Step "removed $InstallDir" }
    } else { Step "$InstallDir is already gone" }
    if ($RestoreVendorAutostart) { Set-VendorAutostart $true }
    Step 'settings are kept in %APPDATA%\AIOScreenLite; PawnIO stays installed (winget uninstall namazso.PawnIO removes it)'
    return
}

# 1. The player.
if (-not $Exe) {
    $Exe = @((Join-Path $PSScriptRoot 'aioscreenlite.exe'), (Join-Path $PSScriptRoot 'target\release\aioscreenlite.exe')) |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $Exe) { throw 'aioscreenlite.exe not found beside this script or in target\release: build it with `cargo build --release -p aioscreenlite`, or pass -Exe.' }
}
$Exe = (Resolve-Path $Exe).Path
if (-not (Test-Path -LiteralPath $InstallDir) -and $PSCmdlet.ShouldProcess($InstallDir, 'Create folder')) {
    New-Item -ItemType Directory -Force $InstallDir | Out-Null
}
Assert-AdminOnly $InstallDir
Assert-AdminOnly $target
if ((Test-Path $target) -and (Get-Sha256 $target) -eq (Get-Sha256 $Exe)) {
    Step "player at $target is up to date"
} else {
    if ($PSCmdlet.ShouldProcess($target, "Copy $Exe")) {
        # A running copy holds the file: stop it, and start the new one at the end.
        $stopped = @(Get-Process aioscreenlite -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target })
        $stopped | Stop-Process -Force
        Copy-Item $Exe $target -Force
        Step "copied the player to $target"
    }
}

# 2. ffmpeg, for video Themes. The elevated player runs only a copy that needs an administrator to replace.
$ffmpegTarget = Join-Path $InstallDir 'ffmpeg.exe'
Assert-AdminOnly $ffmpegTarget
if (-not $Ffmpeg -and (Test-Path -LiteralPath $ffmpegTarget)) {
    Step "ffmpeg is installed ($ffmpegTarget)"
} else {
    if (-not $Ffmpeg) {
        $Ffmpeg = @((Join-Path ([Environment]::GetFolderPath('ProgramFiles')) $VendorFfmpeg),
            (Get-Command ffmpeg.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source) |
            Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
    }
    if (-not $Ffmpeg) {
        Write-Warning 'no ffmpeg found: a video Theme cannot be prepared without it. Run `winget install Gyan.FFmpeg`, open a new elevated PowerShell and run this again.'
    } elseif ($PSCmdlet.ShouldProcess($ffmpegTarget, "Copy $Ffmpeg")) {
        Copy-Item -LiteralPath $Ffmpeg $ffmpegTarget -Force
        Step "copied ffmpeg from $Ffmpeg"
    }
}

# 3. PawnIO and its AMD module, for CPU temperature and power.
if ($SkipPawnIO) {
    Step 'PawnIO skipped (-SkipPawnIO): CPU temperature and power will show "--"'
} else {
    if (Test-Path (Join-Path $PawnIODir 'PawnIOLib.dll')) {
        Step "PawnIO is installed ($PawnIODir)"
    } elseif ($PSCmdlet.ShouldProcess('PawnIO (winget namazso.PawnIO)', 'Install')) {
        & winget install --id namazso.PawnIO -e --silent --accept-package-agreements --accept-source-agreements
        if ($LASTEXITCODE -ne 0) { throw "winget could not install PawnIO (exit $LASTEXITCODE); install it from https://pawnio.eu and run this again." }
        Step 'PawnIO installed'
    }
    $module = Join-Path $PawnIODir "modules\$ModuleName"
    if (Test-Path $module) {
        Step "PawnIO module $ModuleName is in place"
    } elseif ($PSCmdlet.ShouldProcess($module, 'Download from the latest namazso/PawnIO.Modules release')) {
        $release = Invoke-RestMethod 'https://api.github.com/repos/namazso/PawnIO.Modules/releases/latest' -Headers @{ 'User-Agent' = 'aioscreenlite-install' }
        $asset = $release.assets | Where-Object name -Like '*.zip' | Select-Object -First 1
        if (-not $asset) { throw 'the PawnIO.Modules release has no zip; copy AMDFamily17.bin to the modules folder by hand (docs/sensors.md).' }
        $zip = Join-Path $env:TEMP $asset.name
        Invoke-WebRequest $asset.browser_download_url -OutFile $zip -UseBasicParsing
        $unpacked = Join-Path $env:TEMP 'aioscreenlite-pawnio-modules'
        Remove-Item $unpacked -Recurse -Force -ErrorAction SilentlyContinue
        Expand-Archive $zip $unpacked
        $found = Get-ChildItem $unpacked -Recurse -Filter $ModuleName | Select-Object -First 1
        if (-not $found) { throw "the release $($release.tag_name) has no $ModuleName" }
        New-Item -ItemType Directory -Force (Split-Path $module) | Out-Null
        Copy-Item $found.FullName $module -Force
        Remove-Item $zip, $unpacked -Recurse -Force
        Step "PawnIO module $ModuleName installed from release $($release.tag_name)"
    }
}

# 4. The logon task: starts the player elevated (sensors need it) with no UAC prompt.
$user = "$env:USERDOMAIN\$env:USERNAME"
$existing = Get-Task $TaskName
# Current means: runs this exe, elevated, at this user's sign-in; anything else is re-registered.
$current = $existing -and $existing.Actions[0].Execute -eq $target -and $existing.Principal.RunLevel -eq 'Highest' -and
    ($existing.Principal.UserId -replace '^.*\\', '') -eq $env:USERNAME -and
    @($existing.Triggers | Where-Object { $_.CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger' }).Count -gt 0
if ($current) {
    Step "logon task $TaskName is registered"
} elseif ($PSCmdlet.ShouldProcess("scheduled task $TaskName", "Register: run $target at sign-in of $user, elevated")) {
    $action = New-ScheduledTaskAction -Execute $target
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
    Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
    Step "logon task $TaskName registered"
}

# 5. The vendor apps' own autostart, only when asked (the player also offers this once).
if ($DisableVendorAutostart) { Set-VendorAutostart $false }
if ($RestoreVendorAutostart) { Set-VendorAutostart $true }

if ($stopped -and $PSCmdlet.ShouldProcess("scheduled task $TaskName", 'Start the updated player')) {
    Start-ScheduledTask -TaskName $TaskName
    Step 'started the updated player'
} else { Step "done. Start it now with: Start-ScheduledTask -TaskName $TaskName" }
