# Presses Tickpane's global hotkey for real and reports what the quick-add popup
# does. A window of this script's own stands in for the application the user is
# working in: it is brought to the front first, so the popup has to take the
# keyboard from another program, and that program should get it back.
#
#   tools\hotkey-tests.ps1 -Steps "hotkey;type:Buy milk tomorrow;key:Enter;wait:2500"
#
# Steps, separated by ';'. After each one a line says where the keyboard is.
#   hotkey             press the hotkey (-Hotkey; "Ctrl+Alt+T" unless given)
#   hotkey:<keys>      press another combination
#   type:<text>        type text, one key event per character
#   burst:<text>       press the hotkey and type the text at once, with no pause
#   key:<name>         Enter, Escape, Tab or Backspace
#   clickaway          click on the stand-in window with the real mouse pointer
#   front              bring the stand-in window to the front again
#   wait:<ms>
#   page:<js>          print the value of an expression in the popup's page
#   widget:<js>        the same in the widget's page
#   shot:<png path>    a picture of the popup as it is on screen
#   timing             how long the popup takes to get the keyboard after the hotkey
#   expect:<state>     popup-focused, popup-shown (on screen without the keyboard),
#                      popup-hidden, target-focused, target-clean (nothing was
#                      typed into the stand-in window)
# page: and widget: need a debug build started with the DevTools port open (see
# tools/cdp.mjs). A ';' cannot be part of a step.
#
# Typing goes to whichever window has the keyboard. Every key press therefore
# checks first that this is the popup or the stand-in window, and the run stops
# if it is neither. Exits with 1 if a step or an expectation fails.
#
# -Trail adds to each line every window that was in front during the step, for
# when the keyboard ends up somewhere unexpected.
#
# Only use this with a debug build that talks to the mock API: with a widget
# connected to a real account, "type" followed by "key:Enter" adds a real task.
#
#   tools\hotkey-tests.ps1 -Hold 60
# plays another program that holds the hotkey: registers it and keeps it for
# that many seconds.
param(
    [int]$ProcessId = 0,      # which tickpane process; default: this checkout's debug build
    [string]$Steps = '',
    [string]$Hotkey = 'Ctrl+Alt+T',
    [int]$Hold = 0,
    # Adds to each line every window that was in front during the step.
    [switch]$Trail
)

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class H {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr h, int id, uint modifiers, uint vk);
    [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr h, int id);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] public struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public INPUTUNION u; }

    const uint KEYUP = 0x0002, UNICODE = 0x0004, LEFTDOWN = 0x0002, LEFTUP = 0x0004;

    public static string Cls(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, 256); return sb.ToString(); }
    public static string Txt(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static List<IntPtr> Order() {
        var l = new List<IntPtr>(); var h = GetTopWindow(IntPtr.Zero); int guard = 0;
        while (h != IntPtr.Zero && guard++ < 20000) { l.Add(h); h = GetWindow(h, 2); }
        return l;
    }

    static void Send(INPUT input) { SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))); }

    public static void Key(ushort vk, bool up) {
        var input = new INPUT { type = 1 };
        input.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? KEYUP : 0 };
        Send(input);
    }

    // One character, whatever the keyboard layout.
    public static void Char(char c) {
        foreach (var flags in new[] { UNICODE, UNICODE | KEYUP }) {
            var input = new INPUT { type = 1 };
            input.u.ki = new KEYBDINPUT { wScan = c, dwFlags = flags };
            Send(input);
        }
    }

    public static void Click() {
        foreach (var flags in new[] { LEFTDOWN, LEFTUP }) {
            var input = new INPUT { type = 0 };
            input.u.mi = new MOUSEINPUT { dwFlags = flags };
            Send(input);
        }
    }

    // Brings one of this process's windows to the front although another program
    // has the keyboard, and says what it took. Windows refuses the plain request
    // from a program the user is not working in.
    public static string Front(IntPtr h) {
        if (GetForegroundWindow() == h) return "was in front already";
        SetForegroundWindow(h);
        if (GetForegroundWindow() == h) return "plain request";
        // Input that does nothing, after which this process counts as the one the user last used.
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

# Physical pixels everywhere, so rectangles, the pointer and pictures line up.
[void][H]::SetThreadDpiAwarenessContext([IntPtr](-4))

$named = @{ enter = 0x0D; escape = 0x1B; tab = 0x09; backspace = 0x08; space = 0x20 }
$modifierKeys = @{ ctrl = 0x11; alt = 0x12; shift = 0x10; win = 0x5B }
$modifierBits = @{ alt = 1; ctrl = 2; shift = 4; win = 8 }

function Read-Combination([string]$text) {
    $modifiers = @(); $key = $null
    foreach ($part in ($text -split '\+')) {
        $name = $part.Trim().ToLower()
        if ($modifierKeys.ContainsKey($name)) { $modifiers += $name }
        elseif ($name -match '^f(\d{1,2})$') { $key = 0x70 + [int]$Matches[1] - 1 }
        elseif ($named.ContainsKey($name)) { $key = $named[$name] }
        elseif ($name.Length -eq 1) { $key = [int][char]$name.ToUpper() }
        else { throw "cannot read the key '$part' in '$text'" }
    }
    if ($null -eq $key) { throw "'$text' names no key" }
    return @{ modifiers = $modifiers; key = $key }
}

if ($Hold -gt 0) {
    $combination = Read-Combination $Hotkey
    $bits = 0
    foreach ($name in $combination.modifiers) { $bits = $bits -bor $modifierBits[$name] }
    if (-not [H]::RegisterHotKey([IntPtr]::Zero, 1, $bits, $combination.key)) {
        "could not take $Hotkey (error $([System.Runtime.InteropServices.Marshal]::GetLastWin32Error())); something else holds it"
        exit 1
    }
    "holding $Hotkey for $Hold seconds"
    Start-Sleep -Seconds $Hold
    [void][H]::UnregisterHotKey([IntPtr]::Zero, 1)
    "released $Hotkey"
    exit 0
}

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
$popup = [IntPtr]::Zero
foreach ($h in [H]::Order()) {
    if ([H]::Pid($h) -eq $proc.Id -and [H]::Txt($h) -eq 'Tickpane quick add') { $popup = $h }
}
if ($popup -eq [IntPtr]::Zero) { 'the quick-add window was not found'; exit 1 }

# The stand-in window: white, so that pictures show the popup over a bright
# window, and with a text box that records anything typed into it by mistake.
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Tickpane test target'
$form.StartPosition = 'Manual'
$form.AutoScaleMode = 'None'
$form.BackColor = [System.Drawing.Color]::White
$form.SetBounds(($screen.Left + [int]($screen.Width * 0.2)), ($screen.Top + [int]($screen.Height * 0.08)), [int]($screen.Width * 0.6), [int]($screen.Height * 0.6))
$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = 'Fill'
$box.BorderStyle = 'None'
$form.Controls.Add($box)
$form.Show()

function Name-Window([IntPtr]$window) {
    if ($window -eq $popup) { return 'popup' }
    if ($window -eq $form.Handle) { return 'stand-in' }
    return "other ($([H]::Cls($window)) '$([H]::Txt($window))')"
}

function Where-Keyboard { Name-Window ([H]::GetForegroundWindow()) }

# Keeps the stand-in window alive and, with -Trail, notes every change of the
# window in front, so a step's line can show the way the keyboard went.
$script:lastFront = [IntPtr]::Zero
$script:seenInFront = @()
function Pump([int]$ms) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        [System.Windows.Forms.Application]::DoEvents()
        $now = [H]::GetForegroundWindow()
        if ($now -ne $script:lastFront) { $script:lastFront = $now; $script:seenInFront += Name-Window $now }
        Start-Sleep -Milliseconds 3
    } while ($watch.ElapsedMilliseconds -lt $ms)
}

function State {
    $shown = if ([H]::IsWindowVisible($popup)) { 'on screen' } else { 'hidden' }
    $way = if ($Trail -and $script:seenInFront.Count -gt 0) { "   [in front: $($script:seenInFront -join ' > ')]" } else { '' }
    $script:seenInFront = @()
    "keyboard=$(Where-Keyboard) popup=$shown stand-in-text='$($box.Text)'$way"
}

function Assert-Safe([string]$what) {
    $where = Where-Keyboard
    if ($where -like 'other*') { throw "not going to $what`: the keyboard is with $where" }
}

function Press([string]$text) {
    $combination = Read-Combination $text
    $held = @()
    try {
        foreach ($name in $combination.modifiers) { [H]::Key($modifierKeys[$name], $false); $held += $name }
        [H]::Key($combination.key, $false)
        [H]::Key($combination.key, $true)
    } finally {
        # Never leave a modifier key down for the rest of the session.
        [array]::Reverse($held)
        foreach ($name in $held) { [H]::Key($modifierKeys[$name], $true) }
    }
}

function Ask-Page([string]$page, [string]$js) {
    $env:CDP_PAGE = $page
    $env:CDP_FOCUS = 'off'
    try { (& node "$PSScriptRoot\cdp.mjs" "eval:$js") -join ' ' } finally { Remove-Item Env:CDP_PAGE, Env:CDP_FOCUS }
}

$failed = $false
$front = [H]::Front($form.Handle)
Pump 150
$box.Focus() | Out-Null
"stand-in window in front: $front"
if ($front -eq 'FAILED') { 'cannot go on without it'; $form.Close(); exit 1 }

try {
    foreach ($step in ($Steps -split ';')) {
        $step = $step.Trim()
        if ($step -eq '') { continue }
        $verb, $arg = $step -split ':', 2
        $said = ''
        switch ($verb) {
            'hotkey' {
                Assert-Safe 'press the hotkey'
                Press $(if ($arg) { $arg } else { $Hotkey })
                Pump 250
            }
            'type' {
                foreach ($char in $arg.ToCharArray()) { Assert-Safe 'type'; [H]::Char($char); Pump 12 }
                Pump 150
            }
            'burst' {
                # The hotkey and the text with no pause between them, faster than
                # anyone types: what does not reach the popup shows in the stand-in window.
                Assert-Safe 'press the hotkey'
                Press $Hotkey
                foreach ($char in $arg.ToCharArray()) { Assert-Safe 'type'; [H]::Char($char); Start-Sleep -Milliseconds 4 }
                Pump 300
            }
            'key' {
                Assert-Safe "press $arg"
                Press $arg
                Pump 200
            }
            'clickaway' {
                $was = New-Object H+POINT
                [void][H]::GetCursorPos([ref]$was)
                $rect = New-Object H+RECT
                [void][H]::GetWindowRect($form.Handle, [ref]$rect)
                # Low in the stand-in window, clear of where the popup sits.
                [void][H]::SetCursorPos([int](($rect.L + $rect.R) / 2), ($rect.B - 60))
                Pump 60
                [H]::Click()
                Pump 250
                [void][H]::SetCursorPos($was.X, $was.Y)
            }
            'front' { $said = "($([H]::Front($form.Handle))) "; Pump 150 }
            'wait' { Pump ([int]$arg) }
            'page' { $said = "$(Ask-Page 'quick-add' $arg)   " }
            'widget' { $said = "$(Ask-Page 'widget' $arg)   " }
            'shot' {
                $rect = New-Object H+RECT
                [void][H]::GetWindowRect($popup, [ref]$rect)
                $pad = 60
                $size = New-Object System.Drawing.Size (($rect.R - $rect.L) + 2 * $pad), (($rect.B - $rect.T) + 2 * $pad)
                $bitmap = New-Object System.Drawing.Bitmap $size.Width, $size.Height
                $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
                $graphics.CopyFromScreen(($rect.L - $pad), ($rect.T - $pad), 0, 0, $size)
                $graphics.Dispose()
                $bitmap.Save($arg, [System.Drawing.Imaging.ImageFormat]::Png)
                $bitmap.Dispose()
                $said = "saved $arg   "
            }
            'timing' {
                Assert-Safe 'press the hotkey'
                $watch = [System.Diagnostics.Stopwatch]::StartNew()
                Press $Hotkey
                while ([H]::GetForegroundWindow() -ne $popup -and $watch.ElapsedMilliseconds -lt 2000) { }
                $said = if ([H]::GetForegroundWindow() -eq $popup) { "the popup had the keyboard after $($watch.ElapsedMilliseconds) ms   " } else { 'the popup did NOT get the keyboard within 2 s   ' }
                Pump 100
            }
            'expect' {
                $where = Where-Keyboard
                $shown = [H]::IsWindowVisible($popup)
                $met = switch ($arg) {
                    'popup-focused' { $where -eq 'popup' -and $shown }
                    'popup-shown' { $shown -and $where -ne 'popup' }
                    'popup-hidden' { -not $shown }
                    'target-focused' { $where -eq 'stand-in' }
                    'target-clean' { $box.Text -eq '' }
                    default { throw "unknown expectation '$arg'" }
                }
                if (-not $met) { $failed = $true }
                $said = "$(if ($met) { 'PASS' } else { 'FAIL' })   "
            }
            default { throw "unknown step '$step'" }
        }
        '{0,-34} {1}{2}' -f $step, $said, (State)
    }
} catch {
    "STOPPED: $($_.Exception.Message)"
    $failed = $true
} finally {
    $form.Close()
}
exit $(if ($failed) { 1 } else { 0 })
