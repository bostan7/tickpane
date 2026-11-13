# Tries every way into and out of a peek and reports where the widget is
# afterwards. A window of this script's own stands in for the program the user
# is working in: it is brought to the front first, so a peek has to take the
# keyboard from another program, and that program should get it back.
#
#   tools\peek-tests.ps1 -Steps "front;peek;expect:peeking;esc;expect:pinned;expect:target-focused"
#
# Steps, separated by ';'. After each one a line says where the widget is.
# Without touching the real keyboard or mouse:
#   front            bring the stand-in window to the front
#   peek             "Show in front" from the tray menu (the item's command, posted)
#   peek-message     the peek hotkey's message, posted to the app's hotkey window
#                    (a message-only window, which a sandboxed shell cannot see)
#   esc              Esc in the widget's page (through the DevTools port)
#   activate         give the keyboard to the stand-in window, as a click on it does
#   quickadd         "Add a task…" from the tray menu, which does what the quick
#                    add hotkey does
#   quickadd-message the quick add hotkey's message, posted, like peek-message
#   popup-esc        Esc in the quick-add popup's page
#   settings         "Settings…" from the tray menu (the item's command, posted)
#   settings-close   close the settings window (through its page)
#   lock-message     the message Windows sends when the screen is being locked
#   unlock-message   the one it sends when it is unlocked again
#   wait:<ms>
#   widget:<js>      print the value of an expression in the widget's page
#   page:<step>      one step of tools/cdp.mjs in the widget's page, such as
#                    page:key:ArrowDown or page:click:Add a task (keys sent this
#                    way go to the page only, not to the real keyboard)
#   row              print which task the keyboard is on in the widget's page
#   tray:<number>    run a tray menu item by muda's number for it (1000 shows or
#                    hides the widget)
#   state            print the state line on its own
#   expect:<state>   peeking (in front of the other windows, with the keyboard),
#                    pinned (directly above the desktop, not topmost, no peek),
#                    target-focused, hidden (not on screen), shown (on screen),
#                    tall:<px> / short:<px> (the widget's height in physical
#                    pixels at least / at most that)
# With -RealInput only, because they press real keys or click the real mouse,
# which reaches whatever the user is doing:
#   hotkey:<keys>    press a combination, such as hotkey:Ctrl+Alt+W
#   key:<name>       Escape, Enter, Space, Up, Down, Left, Right, Tab
#   click            click with the real mouse on the stand-in window
# With -Disruptive only, because they change the user's screen:
#   desktop          "Show desktop", as Win+D; run it again to take it back
#   explorer         restart Explorer: the taskbar and the desktop go and come
#                    back, and folder windows Explorer shows are closed
#
# Only use this with a debug build that talks to the mock API, started with the
# DevTools port open (see tools/cdp.mjs). Exits with 1 if a step or an
# expectation fails.
param(
    [int]$ProcessId = 0,      # which tickpane process; default: this checkout's debug build
    [string]$Steps = '',
    [switch]$RealInput,
    [switch]$Disruptive,
    # muda's numbers for the tray items (see the top of src-tauri/src/tray.rs).
    [int]$PeekCommand = 1008,
    [int]$SettingsCommand = 1004,
    [int]$AddCommand = 1002
)

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class P {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int val, int size);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] public struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public INPUTUNION u; }

    public static string Cls(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, 256); return sb.ToString(); }
    public static string Txt(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static bool Topmost(IntPtr h) { return ((long)GetWindowLongPtr(h, -20) & 0x8) != 0; }
    public static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0; }
    public static bool Shown(IntPtr h) { return IsWindowVisible(h) && !IsIconic(h) && !Cloaked(h); }
    public static List<IntPtr> Order() {
        var l = new List<IntPtr>(); var h = GetTopWindow(IntPtr.Zero); int guard = 0;
        while (h != IntPtr.Zero && guard++ < 20000) { l.Add(h); h = GetWindow(h, 2); }
        return l;
    }
    public static IntPtr Host() {
        var shell = GetShellWindow();
        if (shell != IntPtr.Zero && FindWindowEx(shell, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) return shell;
        foreach (var h in Order()) { if (Cls(h) == "WorkerW" && FindWindowEx(h, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) return h; }
        return IntPtr.Zero;
    }
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
    static void Send(INPUT input) { SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))); }
    // The Windows keys, the arrows and the keys above them are extended keys.
    // Sent without saying so, a Windows key can stay down for the rest of the
    // session once Explorer has acted on it, as it did here after Win+D.
    static bool Extended(ushort vk) { return vk == 0x5B || vk == 0x5C || (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E; }
    public static void Key(ushort vk, bool up) {
        var input = new INPUT { type = 1 };
        input.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = (up ? 2u : 0u) | (Extended(vk) ? 1u : 0u) };
        Send(input);
    }
    public static bool Down(int vk) { return (GetAsyncKeyState(vk) & 0x8000) != 0; }
    public static void Click() {
        foreach (var flags in new[] { 2u, 4u }) { var input = new INPUT { type = 0 }; input.u.mi = new MOUSEINPUT { dwFlags = flags }; Send(input); }
    }
    // Brings one of this process's windows to the front although another program
    // has the keyboard, and says what it took.
    public static string Front(IntPtr h) {
        if (GetForegroundWindow() == h) return "was in front already";
        SetForegroundWindow(h);
        if (GetForegroundWindow() == h) return "plain request";
        Send(new INPUT { type = 0 });
        SetForegroundWindow(h);
        if (GetForegroundWindow() == h) return "after empty input";
        uint ignored;
        uint other = GetWindowThreadProcessId(GetForegroundWindow(), out ignored);
        uint me = GetCurrentThreadId();
        AttachThreadInput(me, other, true);
        BringWindowToTop(h);
        SetForegroundWindow(h);
        AttachThreadInput(me, other, false);
        return GetForegroundWindow() == h ? "after attaching to the front thread" : "FAILED";
    }
}
'@

# Physical pixels everywhere, so rectangles line up.
[void][P]::SetThreadDpiAwarenessContext([IntPtr](-4))

$WM_COMMAND = 0x0111; $WM_HOTKEY = 0x0312; $WM_WTSSESSION_CHANGE = 0x02B1
$QUICK_ADD_ID = 1; $PEEK_ID = 3; $LOCK = 7; $UNLOCK = 8

# Which copy to drive: -ProcessId; else the copy running from this checkout's
# debug build (tools\rig.ps1 start); otherwise it stops.
$checkoutExe = [System.IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $PSScriptRoot) 'src-tauri\target\debug\tickpane.exe'))
$proc = $null
if ($ProcessId) {
    $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if (-not $proc) { 'there is no process with id ' + $ProcessId; exit 1 }
} else {
    $mine = @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'" | Where-Object { $_.ExecutablePath -and [string]::Equals($_.ExecutablePath, $checkoutExe, 'OrdinalIgnoreCase') })
    if ($mine.Count -gt 0) { $proc = Get-Process -Id $mine[0].ProcessId }
}
if (-not $proc) { 'no copy of this checkout is running (tools\rig.ps1 start); or pass -ProcessId'; exit 1 }
if ($proc.Path -notlike '*\target\debug\*') { "this runs only against a debug build; the running copy is $($proc.Path)"; exit 1 }

function Find-Own([string]$class, [string]$title) {
    foreach ($h in [P]::Order()) {
        if ([P]::Pid($h) -ne $proc.Id) { continue }
        if ($class -and [P]::Cls($h) -ne $class) { continue }
        if ($title -and [P]::Txt($h) -ne $title) { continue }
        return $h
    }
    return [IntPtr]::Zero
}
$widget = [IntPtr]::Zero
foreach ($h in [P]::Order()) {
    if ([P]::Pid($h) -eq $proc.Id -and [P]::Txt($h) -eq 'Tickpane' -and [P]::Cls($h) -ne 'TickpaneDesktopSentinel') { $widget = $h; break }
}
$tray = Find-Own 'tray_icon_app' $null
$sentinel = Find-Own 'TickpaneDesktopSentinel' $null
$hotkeys = [P]::FindWindowEx([IntPtr](-3), [IntPtr]::Zero, 'TickpaneHotkey', $null)
if ($widget -eq [IntPtr]::Zero -or $tray -eq [IntPtr]::Zero -or $sentinel -eq [IntPtr]::Zero) {
    "could not find the app's windows: widget=$widget tray=$tray sentinel=$sentinel"; exit 1
}
function Post-Hotkey([int]$id) {
    if ($hotkeys -eq [IntPtr]::Zero) { throw "the app's hotkey window cannot be seen from here; use the tray steps or hotkey:<keys>" }
    [void][P]::PostMessage($hotkeys, $WM_HOTKEY, [IntPtr]$id, [IntPtr]::Zero)
}

$screen = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Tickpane peek test target'
$form.StartPosition = 'Manual'
$form.AutoScaleMode = 'None'
$form.BackColor = [System.Drawing.Color]::White
# Over the whole work area, so that it covers the widget wherever that is.
$form.SetBounds($screen.Left, $screen.Top, $screen.Width, $screen.Height)
$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = 'Fill'
$box.BorderStyle = 'None'
$form.Controls.Add($box)
$form.Show()

function Pump([int]$ms) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    do { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 3 } while ($watch.ElapsedMilliseconds -lt $ms)
}

function Name-Window([IntPtr]$window) {
    if ($window -eq [IntPtr]::Zero) { return 'nothing' }
    if ($window -eq $widget) { return 'widget' }
    if ($window -eq $form.Handle) { return 'stand-in' }
    if ($window -eq [P]::Host()) { return 'desktop' }
    if ([P]::Pid($window) -eq $proc.Id) { return "app:$([P]::Txt($window))" }
    return "other ($([P]::Cls($window)))"
}

# How many shown, ordinary (not topmost) windows lie over the widget.
function Covering {
    $r = New-Object P+RECT
    [void][P]::GetWindowRect($widget, [ref]$r)
    $count = 0
    foreach ($h in [P]::Order()) {
        if ($h -eq $widget) { break }
        if (-not [P]::Shown($h) -or [P]::Topmost($h)) { continue }
        $o = New-Object P+RECT
        [void][P]::GetWindowRect($h, [ref]$o)
        if ($o.L -lt $r.R -and $o.R -gt $r.L -and $o.T -lt $r.B -and $o.B -gt $r.T) { $count++ }
    }
    return $count
}

function Facts {
    $r = New-Object P+RECT
    [void][P]::GetWindowRect($widget, [ref]$r)
    [pscustomobject]@{
        keyboard = Name-Window ([P]::GetForegroundWindow())
        aboveHost = ([P]::GetWindow($widget, 2) -eq [P]::Host())
        topmost = [P]::Topmost($widget)
        shown = [P]::Shown($widget)
        covering = Covering
        height = $r.B - $r.T
    }
}

function State {
    $f = Facts
    "keyboard=$($f.keyboard) directly-above-host=$($f.aboveHost) topmost=$($f.topmost) shown=$($f.shown) windows-over-it=$($f.covering) height=$($f.height) stand-in-text='$($box.Text)'"
}

function Page([string]$page, [string[]]$steps) {
    $env:CDP_PAGE = $page
    try { (& node "$PSScriptRoot\cdp.mjs" @steps 2>&1) -join ' ' } finally { Remove-Item Env:CDP_PAGE }
}

function Peeking { (Page 'widget' @('eval:window.__TAURI_INTERNALS__.invoke("get_ui_state").then((ui) => ui.peeking)')) -match 'true' }

function Needs([switch]$allowed, [string]$why) { if (-not $allowed) { throw "this step $why; run with the switch that allows it" } }

$keys = @{ escape = 0x1B; enter = 0x0D; space = 0x20; up = 0x26; down = 0x28; left = 0x25; right = 0x27; tab = 0x09 }
$modifierKeys = @{ ctrl = 0x11; alt = 0x12; shift = 0x10; win = 0x5B }
function Press([string]$text) {
    $held = @(); $key = $null
    foreach ($part in ($text -split '\+')) {
        $name = $part.Trim().ToLower()
        if ($modifierKeys.ContainsKey($name)) { $held += $name }
        elseif ($keys.ContainsKey($name)) { $key = $keys[$name] }
        elseif ($name -match '^f(\d{1,2})$') { $key = 0x70 + [int]$Matches[1] - 1 }
        elseif ($name.Length -eq 1) { $key = [int][char]$name.ToUpper() }
        else { throw "cannot read '$text'" }
    }
    $down = @()
    try {
        foreach ($name in $held) { [P]::Key($modifierKeys[$name], $false); $down += $name }
        [P]::Key($key, $false); [P]::Key($key, $true)
    } finally {
        [array]::Reverse($down)
        foreach ($name in $down) { [P]::Key($modifierKeys[$name], $true) }
        Release-Modifiers
    }
}

# Never leave a modifier key down for the rest of the session: whatever
# Windows still counts as down is let go of, and said.
function Release-Modifiers {
    Pump 60
    foreach ($vk in 0x5B, 0x5C, 0x11, 0x12, 0x10, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5) {
        if ([P]::Down($vk)) { [P]::Key([uint16]$vk, $true); "(released key 0x$('{0:X2}' -f $vk), which was still down)" }
    }
}

$failed = $false
"stand-in window in front: $([P]::Front($form.Handle))"
Pump 200
$box.Focus() | Out-Null

try {
    foreach ($step in ($Steps -split ';')) {
        $step = $step.Trim()
        if ($step -eq '') { continue }
        $verb, $arg = $step -split ':', 2
        $said = ''
        switch ($verb) {
            'front' { $said = "($([P]::Front($form.Handle))) "; Pump 200 }
            'peek' { [void][P]::PostMessage($tray, $WM_COMMAND, [IntPtr]$PeekCommand, [IntPtr]::Zero); Pump 400 }
            'peek-message' { Post-Hotkey $PEEK_ID; Pump 400 }
            'quickadd' { [void][P]::PostMessage($tray, $WM_COMMAND, [IntPtr]$AddCommand, [IntPtr]::Zero); Pump 500 }
            'quickadd-message' { Post-Hotkey $QUICK_ADD_ID; Pump 500 }
            'esc' { $said = "$(Page 'widget' @('key:Escape')) "; Pump 300 }
            'popup-esc' { $said = "$(Page 'quick-add' @('key:Escape')) "; Pump 300 }
            'activate' { $said = "($([P]::Front($form.Handle))) "; Pump 300 }
            'settings' { [void][P]::PostMessage($tray, $WM_COMMAND, [IntPtr]$SettingsCommand, [IntPtr]::Zero); Pump 1800 }
            'settings-close' { $said = "$(Page 'settings' @('eval:window.__TAURI_INTERNALS__.invoke("settings_close")')) "; Pump 600 }
            'lock-message' { [void][P]::PostMessage($sentinel, $WM_WTSSESSION_CHANGE, [IntPtr]$LOCK, [IntPtr]::Zero); Pump 300 }
            'unlock-message' { [void][P]::PostMessage($sentinel, $WM_WTSSESSION_CHANGE, [IntPtr]$UNLOCK, [IntPtr]::Zero); Pump 300 }
            'wait' { Pump ([int]$arg) }
            'widget' { $said = "$(Page 'widget' @("eval:$arg")) " }
            'page' { $said = "$(Page 'widget' @($arg)) "; Pump 250 }
            'tray' { [void][P]::PostMessage($tray, $WM_COMMAND, [IntPtr][int]$arg, [IntPtr]::Zero); Pump 500 }
            'row' {
                $js = '(() => { const a = document.activeElement; const row = a && a.closest ? a.closest("[data-row]") : null; return (row ? row.dataset.taskId + " " + (row === a ? "(row)" : "(" + a.tagName.toLowerCase() + " " + (a.getAttribute("aria-label") || a.textContent.trim()).slice(0, 40) + ")") : "none: " + (a ? a.tagName : "-")) + " details=" + [...document.querySelectorAll(".details")].length + " undo=" + !!document.querySelector(".toast:not(.problem)"); })()'
                $said = "$(Page 'widget' @("eval:$js")) "
            }
            'state' { }
            'hotkey' { Needs -allowed:$RealInput 'presses real keys'; Press $arg; Pump 400 }
            'key' { Needs -allowed:$RealInput 'presses real keys'; Press $arg; Pump 300 }
            'click' {
                Needs -allowed:$RealInput 'clicks the real mouse'
                $was = New-Object P+POINT
                [void][P]::GetCursorPos([ref]$was)
                $rect = New-Object P+RECT
                [void][P]::GetWindowRect($form.Handle, [ref]$rect)
                # Low in the middle of the stand-in, away from a widget in a corner.
                [void][P]::SetCursorPos([int](($rect.L + $rect.R) / 2), ($rect.B - 80))
                Pump 60
                [P]::Click()
                Pump 300
                [void][P]::SetCursorPos($was.X, $was.Y)
            }
            'desktop' {
                Needs -allowed:$Disruptive 'changes the screen'
                # From a process of its own: asked from this one, which owns the
                # stand-in window, Explorer sometimes does not carry it out.
                Start-Process powershell -ArgumentList '-NoProfile', '-Command', '(New-Object -ComObject Shell.Application).ToggleDesktop()' -WindowStyle Hidden -Wait
                Pump 900
            }
            'explorer' {
                Needs -allowed:$Disruptive 'restarts Explorer'
                $before = [P]::Host()
                Get-Process -Name explorer -ErrorAction SilentlyContinue | Stop-Process -Force
                # Windows starts it again by itself; wait for a desktop that is a new one.
                $watch = [System.Diagnostics.Stopwatch]::StartNew()
                do { Pump 200 } while (([P]::Host() -eq [IntPtr]::Zero -or [P]::Host() -eq $before) -and $watch.ElapsedMilliseconds -lt 20000)
                if ([P]::Host() -eq [IntPtr]::Zero) { Start-Process explorer.exe; Pump 4000 }
                Pump 1500
                $said = "(desktop back after $($watch.ElapsedMilliseconds) ms) "
            }
            'expect' {
                $f = Facts
                $what, $value = $arg -split ':', 2
                $met = switch ($what) {
                    'peeking' { $f.keyboard -eq 'widget' -and $f.shown -and -not $f.topmost -and $f.covering -eq 0 -and (Peeking) }
                    'pinned' { $f.aboveHost -and -not $f.topmost -and -not (Peeking) }
                    'target-focused' { $f.keyboard -eq 'stand-in' }
                    'hidden' { -not $f.shown }
                    'shown' { $f.shown }
                    'tall' { $f.height -ge [int]$value }
                    'short' { $f.height -le [int]$value }
                    default { throw "unknown expectation '$arg'" }
                }
                if (-not $met) { $failed = $true }
                $said = "$(if ($met) { 'PASS' } else { 'FAIL' }) "
            }
            default { throw "unknown step '$step'" }
        }
        '{0,-24} {1}{2}' -f $step, $said, (State)
    }
} catch {
    "STOPPED: $($_.Exception.Message)"
    $failed = $true
} finally {
    if ($RealInput) { Release-Modifiers }
    $form.Close()
}
exit $(if ($failed) { 1 } else { 0 })
