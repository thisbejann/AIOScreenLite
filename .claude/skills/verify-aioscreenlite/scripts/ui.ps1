<#
Drives the tray app's menu and settings window through UI Automation. It only touches windows of
the process named -ProcessName (default aioscreenlite), never the taskbar or other apps.

  ui.ps1 windows                              top-level windows of the app
  ui.ps1 dump <title>                         every element of the app's window whose title contains <title>
  ui.ps1 invoke <title> <name>                press the element called <name> (button, tab, Theme tile, toggle)
  ui.ps1 select <title> <combo> <item>        open the ComboBox named <combo> and pick <item>
  ui.ps1 set <title> <name> <value>           set a slider or spin box to a number, or a text box to text
  ui.ps1 value <title> <name>                 print an element's value (or, for a ComboBox, its choice)
  ui.ps1 key <title> <keys>                   send keys to the window, e.g. "Right", "Shift+Down", "Ctrl+S" (several: "Right Right")
  ui.ps1 drag <title> <name> <x1> <y1> <x2> <y2>
                                              drag the mouse across the element <name> from one point to another,
                                              each a fraction (0 to 1) of its width and height
  ui.ps1 close <title>                        close the window as its X button does
  ui.ps1 tray-menu                            open the tray menu (needs the app started with --test-ui)
  ui.ps1 menu                                 list the items of the open tray menu
  ui.ps1 menu-invoke <name>                   press an item of the open tray menu (a submenu opens)
  ui.ps1 menu-close                           close the open tray menu

Find controls by name, never by coordinates. Names are the labels the window shows; ComboBoxes are
named after their row (e.g. "Another app is maximized"). For the scenario windows, -ProcessName testwin.
#>
param(
    [Parameter(Mandatory)][ValidateSet('windows', 'dump', 'invoke', 'select', 'set', 'value', 'key', 'drag', 'close', 'tray-menu', 'menu', 'menu-invoke', 'menu-close')][string]$Command,
    [string]$Arg1, [string]$Arg2, [string]$Arg3, [string]$Arg4, [string]$Arg5, [string]$Arg6, [string]$ProcessName = 'aioscreenlite'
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
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr menu);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuStringW(IntPtr menu, uint item, System.Text.StringBuilder text, int max, uint flags);
[DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr menu, uint item, uint flags);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool GetMenuItemRect(IntPtr hwnd, IntPtr menu, uint item, out RECT rect);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
[DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, IntPtr extra);
[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
[DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint type);
'@
}

# Menu rectangles and the cursor in the same (physical) pixels.
[AioUi.Native]::SetProcessDpiAwarenessContext([IntPtr]-4) | Out-Null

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
    # A row's label and its control share the name: the control wins.
    $all = @($root.FindAll($Scope::Descendants, $cond))
    if (-not $all) { throw "no element named '$name'" }
    $control = @($all | Where-Object { $_.Current.ControlType -ne [System.Windows.Automation.ControlType]::Text })
    if ($control) { $control[0] } else { $all[0] }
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
        # Slint's ComboBox takes no UI Automation selection, so it is focused and stepped with the
        # arrow keys, reading its value after each step. Keys are sent only while the app's own
        # window has the foreground.
        $w = Find-Window $Arg1
        $combo = Find-Named $w $Arg2
        $value = (Try-Pattern $combo ([System.Windows.Automation.ValuePattern]::Pattern))
        if (-not $value) { throw "'$Arg2' is not a ComboBox" }
        $combo.SetFocus()
        Start-Sleep -Milliseconds 200
        $fg = [AioUi.Native]::GetForegroundWindow(); $fgPid = 0
        [AioUi.Native]::GetWindowThreadProcessId($fg, [ref]$fgPid) | Out-Null
        if ((Get-Pids) -notcontains $fgPid) { throw "the settings window is not in the foreground; not sending keys" }
        foreach ($key in 0x26, 0x28) {   # Up to the top, then Down to the item
            for ($i = 0; $i -lt 12 -and $value.Current.Value -ne $Arg3; $i++) {
                $before = $value.Current.Value
                Send-Key $key
                # A row the app redraws is a new element: find it again.
                $combo = Find-Named (Find-Window $Arg1) $Arg2
                $value = Try-Pattern $combo ([System.Windows.Automation.ValuePattern]::Pattern)
                # The accessibility tree follows a moment later.
                for ($t = 0; $t -lt 10 -and $value.Current.Value -eq $before; $t++) { Start-Sleep -Milliseconds 50 }
                if ($value.Current.Value -eq $before) { break }   # an end of the list
            }
        }
        if ($value.Current.Value -ne $Arg3) { throw "'$Arg2' has no item '$Arg3' (it shows '$($value.Current.Value)')" }
        "selected $Arg3 in $Arg2"
    }
    'set' {
        $el = Find-Named (Find-Window $Arg1) $Arg2
        if ($p = Try-Pattern $el ([System.Windows.Automation.RangeValuePattern]::Pattern)) { $p.SetValue([double]$Arg3) }
        elseif ($p = Try-Pattern $el ([System.Windows.Automation.ValuePattern]::Pattern)) { $p.SetValue($Arg3) }
        else { throw "'$Arg2' is not a slider, spin box or text box" }
        "set $Arg2 to $Arg3"
    }
    'value' {
        $el = Find-Named (Find-Window $Arg1) $Arg2
        if ($p = Try-Pattern $el ([System.Windows.Automation.RangeValuePattern]::Pattern)) { $p.Current.Value; return }
        if ($p = Try-Pattern $el ([System.Windows.Automation.ValuePattern]::Pattern)) { $p.Current.Value; return }
        if ($p = Try-Pattern $el ([System.Windows.Automation.TogglePattern]::Pattern)) { $p.Current.ToggleState; return }
        $el.Current.Name
    }
    'key' {
        # Keys go to whatever has the foreground, so only while the app's own window does.
        $w = Find-Window $Arg1
        # Refused while a text field in the window has the focus; the check below still guards the keys.
        try { $w.SetFocus() } catch { }
        Start-Sleep -Milliseconds 200
        $fg = [AioUi.Native]::GetForegroundWindow(); $fgPid = 0
        [AioUi.Native]::GetWindowThreadProcessId($fg, [ref]$fgPid) | Out-Null
        if ((Get-Pids) -notcontains $fgPid) { throw "the window is not in the foreground; not sending keys" }
        $named = @{ Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Delete = 0x2E; Enter = 0x0D; Escape = 0x1B; Tab = 0x09 }
        foreach ($chord in ($Arg2 -split ' ' | Where-Object { $_ })) {
            $parts = $chord -split '[+]'
            $mods = @(); if ($parts.Count -gt 1) { $mods = @($parts[0..($parts.Count - 2)] | ForEach-Object { @{ Ctrl = 0xA2; Shift = 0xA0; Alt = 0xA4 }[$_] }) }
            $name = $parts[-1]
            $vk = if ($named.ContainsKey($name)) { $named[$name] } else { [byte][char]$name.ToUpper() }
            # With scan codes, as a keyboard sends them: the toolkit reads the modifiers from them.
            $scan = { param($k) [byte][AioUi.Native]::MapVirtualKeyW([uint32]$k, 0) }
            foreach ($m in $mods) { [AioUi.Native]::keybd_event([byte]$m, (& $scan $m), 0, [IntPtr]::Zero) }
            if ($mods) { Start-Sleep -Milliseconds 100 }
            # The arrow and Delete keys are "extended": without the flag their scan codes are the numpad's, and
            # Windows then drops the Shift that is held (Shift + numpad with NumLock on).
            $ext = if ($vk -in 0x25, 0x26, 0x27, 0x28, 0x2E) { 1 } else { 0 }
            [AioUi.Native]::keybd_event([byte]$vk, (& $scan $vk), $ext, [IntPtr]::Zero); [AioUi.Native]::keybd_event([byte]$vk, (& $scan $vk), (2 -bor $ext), [IntPtr]::Zero)
            Start-Sleep -Milliseconds 120
            foreach ($m in $mods) { [AioUi.Native]::keybd_event([byte]$m, (& $scan $m), 2, [IntPtr]::Zero) }
            Start-Sleep -Milliseconds 80
        }
        "sent $Arg2"
    }
    'drag' {
        $el = Find-Named (Find-Window $Arg1) $Arg2
        $r = $el.Current.BoundingRectangle
        $point = { param($fx, $fy) New-Object System.Windows.Point(($r.Left + $r.Width * [double]$fx), ($r.Top + $r.Height * [double]$fy)) }
        $from = & $point $Arg3 $Arg4
        $to = & $point $Arg5 $Arg6
        [AioUi.Native]::SetCursorPos([int]$from.X, [int]$from.Y) | Out-Null
        Start-Sleep -Milliseconds 150
        # Press only on the app's own window: another one over it must not get the drag.
        $pt = New-Object AioUi.Native+POINT
        $pt.X = [int]$from.X; $pt.Y = [int]$from.Y
        $under = 0
        [AioUi.Native]::GetWindowThreadProcessId([AioUi.Native]::WindowFromPoint($pt), [ref]$under) | Out-Null
        if ((Get-Pids) -notcontains $under) { throw "'$Arg2' is covered by another window; not dragging" }
        [AioUi.Native]::mouse_event(0x2, 0, 0, 0, [IntPtr]::Zero)
        $steps = 12
        for ($i = 1; $i -le $steps; $i++) {
            [AioUi.Native]::SetCursorPos([int]($from.X + ($to.X - $from.X) * $i / $steps), [int]($from.Y + ($to.Y - $from.Y) * $i / $steps)) | Out-Null
            Start-Sleep -Milliseconds 40
        }
        Start-Sleep -Milliseconds 100
        [AioUi.Native]::mouse_event(0x4, 0, 0, 0, [IntPtr]::Zero)
        "dragged $Arg2"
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
        # Win32 menus show UI Automation no items, and an app started in the background may not
        # get the keyboard. So the item is found by name in the menu's own data and clicked where
        # the menu says it is: an open menu takes the click whatever has the foreground.
        $menus = @(Get-Menus)
        if (-not $menus) { throw 'no tray menu is open' }
        $m = $null; $item = $null
        foreach ($candidate in $menus) {
            $item = @(Get-MenuItems $candidate | Where-Object Name -EQ $Arg1) + @(Get-MenuItems $candidate | Where-Object Name -Like "$Arg1*") | Select-Object -First 1
            if ($item) { $m = $candidate; break }
        }
        if (-not $item) { throw "the open menu has no item '$Arg1'" }
        if (-not $item.Enabled) { throw "'$Arg1' is disabled" }
        $hmenu = [AioUi.Native]::SendMessageW([IntPtr]$m.Current.NativeWindowHandle, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)
        $r = New-Object AioUi.Native+RECT
        if (-not [AioUi.Native]::GetMenuItemRect([IntPtr]::Zero, $hmenu, $item.Index, [ref]$r)) { throw "no rectangle for '$Arg1'" }
        $pt = New-Object AioUi.Native+POINT
        $pt.X = [int](($r.Left + $r.Right) / 2); $pt.Y = [int](($r.Top + $r.Bottom) / 2)
        [AioUi.Native]::SetCursorPos($pt.X, $pt.Y) | Out-Null
        Start-Sleep -Milliseconds 150
        # Click only if the point is still on that menu: a closed menu must not pass the click to another app.
        if ([AioUi.Native]::WindowFromPoint($pt) -ne [IntPtr]$m.Current.NativeWindowHandle) { throw "the menu with '$Arg1' is no longer under the cursor" }
        [AioUi.Native]::mouse_event(0x2, 0, 0, 0, [IntPtr]::Zero); [AioUi.Native]::mouse_event(0x4, 0, 0, 0, [IntPtr]::Zero)
        if ($item.Submenu) {
            for ($i = 0; $i -lt 20 -and @(Get-Menus).Count -lt 2; $i++) { Start-Sleep -Milliseconds 100 }
            "opened $Arg1"; return
        }
        "pressed $Arg1"
    }
    'menu-close' {
        if (Get-Menus) {
            # Escape closes one level; the tray menu has at most two.
            # Escape, posted to each menu window: no keyboard focus needed.
            foreach ($m in @(Get-Menus)) {
                $h = [IntPtr]$m.Current.NativeWindowHandle
                [AioUi.Native]::PostMessageW($h, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero) | Out-Null
                [AioUi.Native]::PostMessageW($h, 0x0101, [IntPtr]0x1B, [IntPtr]::Zero) | Out-Null
                Start-Sleep -Milliseconds 150
            }
        }
        'menu closed'
    }
}
