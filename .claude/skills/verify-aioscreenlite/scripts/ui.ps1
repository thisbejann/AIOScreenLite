<#
Drives the tray app's menu and settings window through UI Automation. It only touches windows of
the process named -ProcessName (default aioscreenlite), never the taskbar or other apps.

  ui.ps1 windows                              top-level windows of the app
  ui.ps1 dump <title>                         every element of the app's window whose title contains <title>
  ui.ps1 invoke <title> <name>                press the element called <name> (button, tab, Theme tile, toggle)
  ui.ps1 select <title> <combo> <item>        open the ComboBox named <combo> and pick <item>
  ui.ps1 set <title> <name> <number>          set a slider or spin box
  ui.ps1 value <title> <name>                 print an element's value (or, for a ComboBox, its choice)
  ui.ps1 close <title>                        close the window as its X button does
  ui.ps1 tray-menu                            open the tray menu (needs the app started with --test-ui)
  ui.ps1 menu                                 list the items of the open tray menu
  ui.ps1 menu-invoke <name>                   press an item of the open tray menu (a submenu opens)
  ui.ps1 menu-close                           close the open tray menu

Find controls by name, never by coordinates. Names are the labels the window shows; ComboBoxes are
named after their row (e.g. "Another app is maximized"). For the scenario windows, -ProcessName testwin.
#>
param(
    [Parameter(Mandatory)][ValidateSet('windows', 'dump', 'invoke', 'select', 'set', 'value', 'close', 'tray-menu', 'menu', 'menu-invoke', 'menu-close')][string]$Command,
    [string]$Arg1, [string]$Arg2, [string]$Arg3, [string]$ProcessName = 'aioscreenlite'
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$UIA = [System.Windows.Automation.AutomationElement]
$Scope = [System.Windows.Automation.TreeScope]
$True_ = [System.Windows.Automation.Condition]::TrueCondition
if (-not ('AioUi.Native' -as [type])) {
    Add-Type -Namespace AioUi -Name Native -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr menu);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuStringW(IntPtr menu, uint item, System.Text.StringBuilder text, int max, uint flags);
[DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr menu, uint item, uint flags);
'@
}

function Get-Pids { @(Get-Process $ProcessName -ErrorAction SilentlyContinue | ForEach-Object Id) }

function Get-AppWindows {
    $pids = Get-Pids
    @($UIA::RootElement.FindAll($Scope::Children, $True_) | Where-Object { $pids -contains $_.Current.ProcessId })
}

function Find-Window([string]$title) {
    $hit = @(Get-AppWindows | Where-Object { $_.Current.Name -like "*$title*" })
    if ($hit.Count -ne 1) { throw "expected one $ProcessName window matching '$title', found $($hit.Count)" }
    $hit[0]
}

function Find-Named($root, [string]$name) {
    $cond = New-Object System.Windows.Automation.PropertyCondition($UIA::NameProperty, $name)
    $el = $root.FindFirst($Scope::Descendants, $cond)
    if (-not $el) { throw "no element named '$name'" }
    $el
}

function Try-Pattern($el, $pattern) {
    $p = $null
    if ($el.TryGetCurrentPattern($pattern, [ref]$p)) { $p } else { $null }
}

# Presses an element the way a click would, through whichever pattern it offers.
function Press($el) {
    if ($p = Try-Pattern $el ([System.Windows.Automation.InvokePattern]::Pattern)) { $p.Invoke(); return }
    if ($p = Try-Pattern $el ([System.Windows.Automation.SelectionItemPattern]::Pattern)) { $p.Select(); return }
    if ($p = Try-Pattern $el ([System.Windows.Automation.TogglePattern]::Pattern)) { $p.Toggle(); return }
    if ($p = Try-Pattern $el ([System.Windows.Automation.ExpandCollapsePattern]::Pattern)) { $p.Expand(); return }
    throw "'$($el.Current.Name)' offers no way to press it"
}

# The open popup menus of the app (Win32 class #32768).
function Get-Menus {
    $pids = Get-Pids
    $cond = New-Object System.Windows.Automation.PropertyCondition($UIA::ClassNameProperty, '#32768')
    @($UIA::RootElement.FindAll($Scope::Children, $cond) | Where-Object { $pids -contains $_.Current.ProcessId })
}

function Send-Key([byte]$vk) {
    [AioUi.Native]::keybd_event($vk, 0, 0, [IntPtr]::Zero); [AioUi.Native]::keybd_event($vk, 0, 2, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 120
}

# The items of an open popup menu, read from the menu itself (MN_GETHMENU).
function Get-MenuItems($menuElement) {
    $hwnd = [IntPtr]$menuElement.Current.NativeWindowHandle
    $hmenu = [AioUi.Native]::SendMessageW($hwnd, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)
    $count = [AioUi.Native]::GetMenuItemCount($hmenu)
    for ($i = 0; $i -lt $count; $i++) {
        $text = New-Object System.Text.StringBuilder 256
        [AioUi.Native]::GetMenuStringW($hmenu, $i, $text, 256, 0x400) | Out-Null
        $state = [AioUi.Native]::GetMenuState($hmenu, $i, 0x400)
        # A submenu's state carries its item count in the high byte; only the low byte is flags.
        $popup = [bool]($state -band 0x10)
        if (-not $popup -and ($state -band 0x800)) { continue }   # separator
        [pscustomobject]@{ Index = [uint32]$i; Name = $text.ToString(); Enabled = -not ($state -band 0x3); Checked = [bool]($state -band 0x8); Submenu = $popup }
    }
}

switch ($Command) {
    'windows' {
        $mine = Get-AppWindows
        if (-not $mine) { "no windows for '$ProcessName'" }
        $mine | ForEach-Object { "pid=$($_.Current.ProcessId) title=`"$($_.Current.Name)`" offscreen=$($_.Current.IsOffscreen)" }
    }
    'dump' {
        $w = Find-Window $Arg1
        $i = 0
        $w.FindAll($Scope::Descendants, $True_) | ForEach-Object { "[{0}] {1} `"{2}`"" -f $i++, $_.Current.ControlType.ProgrammaticName, $_.Current.Name }
    }
    'invoke' {
        Press (Find-Named (Find-Window $Arg1) $Arg2)
        "pressed $Arg2"
    }
    'select' {
        $w = Find-Window $Arg1
        $combo = Find-Named $w $Arg2
        Press $combo
        Start-Sleep -Milliseconds 300
        # The list opens inside the window or as a popup of the app.
        $item = $null
        foreach ($root in @($w) + (Get-AppWindows)) {
            $cond = New-Object System.Windows.Automation.AndCondition(
                (New-Object System.Windows.Automation.PropertyCondition($UIA::NameProperty, $Arg3)),
                (New-Object System.Windows.Automation.PropertyCondition($UIA::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)))
            $item = $root.FindFirst($Scope::Descendants, $cond)
            if ($item) { break }
        }
        if (-not $item) { throw "the '$Arg2' list has no item '$Arg3'" }
        Press $item
        "selected $Arg3 in $Arg2"
    }
    'set' {
        $el = Find-Named (Find-Window $Arg1) $Arg2
        $p = Try-Pattern $el ([System.Windows.Automation.RangeValuePattern]::Pattern)
        if (-not $p) { throw "'$Arg2' is not a slider or spin box" }
        $p.SetValue([double]$Arg3)
        "set $Arg2 to $Arg3"
    }
    'value' {
        $el = Find-Named (Find-Window $Arg1) $Arg2
        if ($p = Try-Pattern $el ([System.Windows.Automation.RangeValuePattern]::Pattern)) { $p.Current.Value; return }
        if ($p = Try-Pattern $el ([System.Windows.Automation.ValuePattern]::Pattern)) { $p.Current.Value; return }
        if ($p = Try-Pattern $el ([System.Windows.Automation.TogglePattern]::Pattern)) { $p.Current.ToggleState; return }
        $el.Current.Name
    }
    'close' {
        $w = Find-Window $Arg1
        (Try-Pattern $w ([System.Windows.Automation.WindowPattern]::Pattern)).Close()
        "closed $Arg1"
    }
    'tray-menu' {
        $hook = [AioUi.Native]::FindWindowW([NullString]::Value, 'AIOScreenLite test hook')
        if ($hook -eq [IntPtr]::Zero) { throw 'no test hook window: start aioscreenlite with --test-ui' }
        # WM_APP + 1: the app opens its tray menu, as a right-click on the icon does.
        [AioUi.Native]::PostMessageW($hook, 0x8001, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        for ($i = 0; $i -lt 30 -and -not (Get-Menus); $i++) { Start-Sleep -Milliseconds 100 }
        if (-not (Get-Menus)) { throw 'the tray menu did not open' }
        'tray menu open'
    }
    'menu' {
        $menus = Get-Menus
        if (-not $menus) { throw 'no tray menu is open' }
        foreach ($m in $menus) { Get-MenuItems $m | ForEach-Object { "{0} `"{1}`" enabled={2} checked={3} submenu={4}" -f $_.Index, $_.Name, $_.Enabled, $_.Checked, $_.Submenu } }
    }
    'menu-invoke' {
        # Win32 menus show UI Automation no items, so the item is found in the menu's own data and
        # chosen with the keyboard, which goes to the open menu only (it holds the keyboard while open).
        $menus = @(Get-Menus)
        if (-not $menus) { throw 'no tray menu is open' }
        $m = $null; $item = $null
        foreach ($candidate in $menus) {
            $item = @(Get-MenuItems $candidate | Where-Object Name -EQ $Arg1) + @(Get-MenuItems $candidate | Where-Object Name -Like "$Arg1*") | Select-Object -First 1
            if ($item) { $m = $candidate; break }
        }
        if (-not $item) { throw "the open menu has no item '$Arg1'" }
        if (-not $item.Enabled) { throw "'$Arg1' is disabled" }
        $hwnd = [IntPtr]$m.Current.NativeWindowHandle
        $hmenu = [AioUi.Native]::SendMessageW($hwnd, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)
        $count = [AioUi.Native]::GetMenuItemCount($hmenu)
        for ($step = 0; $step -le $count; $step++) {
            if (([AioUi.Native]::GetMenuState($hmenu, $item.Index, 0x400) -band 0x80) -ne 0) { break }
            Send-Key 0x28   # Down
        }
        if (([AioUi.Native]::GetMenuState($hmenu, $item.Index, 0x400) -band 0x80) -eq 0) { throw "could not highlight '$Arg1'" }
        if ($item.Submenu) { Send-Key 0x27; Start-Sleep -Milliseconds 300; "opened $Arg1"; return }   # Right
        Send-Key 0x0D   # Enter
        "pressed $Arg1"
    }
    'menu-close' {
        if (Get-Menus) {
            # Escape closes one level; the tray menu has at most two.
            foreach ($i in 1..2) { if (Get-Menus) { Send-Key 0x1B } }
        }
        'menu closed'
    }
}
