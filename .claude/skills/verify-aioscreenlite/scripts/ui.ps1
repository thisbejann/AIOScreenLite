<#
Drives the player's tray icon and settings window through UI Automation.

  ui.ps1 windows [-ProcessName aioscreen]   top-level windows of the player (or any process name)
  ui.ps1 dump <title>                       every element of the window whose title contains <title>
  ui.ps1 invoke <title> <name>              press the button/menu item called <name> in that window

The tray and settings window land with #7; until then the player has no windows of its own, so this
script is exercised against the scenario test windows (`ui.ps1 windows -ProcessName testwin`).
Find controls by name, never by coordinates. Extend this file as #7 adds controls: `tray`, `menu`,
`select`, `toggle`, `slide`, following verify-periphery's ui.ps1.
#>
param([Parameter(Mandatory)][ValidateSet('windows', 'dump', 'invoke')][string]$Command, [string]$Arg1, [string]$Arg2, [string]$ProcessName = 'aioscreen')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$UIA = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]

function Find-Window([string]$title) {
    $all = $UIA::RootElement.FindAll($Scope::Children, [System.Windows.Automation.Condition]::TrueCondition)
    $hit = @($all | Where-Object { $_.Current.Name -like "*$title*" })
    if ($hit.Count -ne 1) { throw "expected one window matching '$title', found $($hit.Count)" }
    $hit[0]
}

switch ($Command) {
    'windows' {
        $pids = @(Get-Process $ProcessName -ErrorAction SilentlyContinue | % Id)
        $all = $UIA::RootElement.FindAll($Scope::Children, [System.Windows.Automation.Condition]::TrueCondition)
        $mine = @($all | Where-Object { $pids -contains $_.Current.ProcessId })
        if (-not $mine) { "no windows for '$ProcessName'" }
        $mine | % { "pid=$($_.Current.ProcessId) title=`"$($_.Current.Name)`" offscreen=$($_.Current.IsOffscreen)" }
    }
    'dump' {
        $w = Find-Window $Arg1
        $i = 0
        $w.FindAll($Scope::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | % { "[{0}] {1} `"{2}`"" -f $i++, $_.Current.ControlType.ProgrammaticName, $_.Current.Name }
    }
    'invoke' {
        $w = Find-Window $Arg1
        $cond = New-Object System.Windows.Automation.PropertyCondition($UIA::NameProperty, $Arg2)
        $el = $w.FindFirst($Scope::Descendants, $cond)
        if (-not $el) { throw "no element named '$Arg2' in '$Arg1'" }
        $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        "invoked $Arg2"
    }
}
