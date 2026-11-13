# Drives the running Tickpane widget for testing, without touching the mouse.
#   lock    - presses the lock button twice through UI Automation
#   move    - moves and resizes the window, then reports "the user finished dragging"
#   display - shoves the window aside, then reports "displays changed"; it should return
#   blur    - puts a striped pattern behind the widget and screenshots it (needs TICKPANE_PIN=off)
#   endsession - sends the app the two messages Windows sends every window when
#             the PC shuts down or the user signs out, and reports how long the
#             app took to answer. The app does what it does at a real shutdown
#             and is then stopped, as Windows stops it. Use it with a debug
#             build on the mock API only: with the real widget it sends any
#             ticked task to Todoist and closes the widget.
param(
    [Parameter(Mandatory = $true)][ValidateSet('lock', 'move', 'display', 'blur', 'ui', 'endsession')][string]$Mode,
    [int]$ProcessId = 0,      # which tickpane process; default: this checkout's debug build
    [string]$Shot = '',
    # For -Mode ui: steps separated by ';' -
    #   invoke:<name>  press the button or menu item with that accessible name
    #   set:<name>=<value>  type into the text field with that name
    #   wait:<ms>  dump  shot:<png path>
    [string]$Steps = ''
)

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class U {
    [DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }

    public static string Cls(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, 256); return sb.ToString(); }
    public static string Txt(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static List<IntPtr> Order() {
        var l = new List<IntPtr>(); var h = GetTopWindow(IntPtr.Zero); int guard = 0;
        while (h != IntPtr.Zero && guard++ < 20000) { l.Add(h); h = GetWindow(h, 2); }
        return l;
    }
}
'@

[void][U]::SetThreadDpiAwarenessContext([IntPtr](-4))

# Reads the test identity baked into a debug build (see tools\rig.ps1). A build
# that does not contain "--test-identity" is never run with it (an old build
# would start a full copy on the user's real token): $null. One that does is run
# with closed mock addresses in its environment and stopped after 10 s.
function Get-ExeTestIdentity([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($Path))
    if (-not $text.Contains('--test-identity', [StringComparison]::Ordinal)) { return $null }
    $psi = [System.Diagnostics.ProcessStartInfo]::new($Path)
    $psi.ArgumentList.Add('--test-identity')
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    foreach ($v in 'TICKPANE_API_BASE', 'TICKPANE_NOTION_API_BASE', 'TICKPANE_GOOGLE_API_BASE') { $psi.Environment[$v] = 'http://127.0.0.1:9' }
    $proc0 = [System.Diagnostics.Process]::Start($psi)
    $out0 = $proc0.StandardOutput.ReadToEndAsync()
    [void]$proc0.StandardError.ReadToEndAsync()
    if (-not $proc0.WaitForExit(10000)) { try { $proc0.Kill($true) } catch {}; return $null }
    $line0 = ($out0.GetAwaiter().GetResult() -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 1)
    try { return ($line0 | ConvertFrom-Json) } catch { return $null }
}
# Which copy to drive: -ProcessId; else the copy running from this checkout's
# debug build (tools\rig.ps1 start); otherwise it stops.
$checkoutExe = [System.IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $PSScriptRoot) 'src-tauri\target\debug\tickpane.exe'))
$proc = $null
if ($ProcessId) {
    $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if (-not $proc) { 'there is no process with id ' + $ProcessId; return }
} else {
    $mine = @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'" | Where-Object { $_.ExecutablePath -and [string]::Equals($_.ExecutablePath, $checkoutExe, 'OrdinalIgnoreCase') })
    if ($mine.Count -gt 0) { $proc = Get-Process -Id $mine[0].ProcessId }
}
if (-not $proc) { 'no copy of this checkout is running (tools\rig.ps1 start); or pass -ProcessId'; return }

$widget = [IntPtr]::Zero
$sentinel = [IntPtr]::Zero
foreach ($h in [U]::Order()) {
    if ([U]::Pid($h) -ne $proc.Id) { continue }
    if ([U]::Cls($h) -eq 'TickpaneDesktopSentinel') { $sentinel = $h }
    elseif ([U]::Txt($h) -eq 'Tickpane') { $widget = $h }
}
if ($widget -eq [IntPtr]::Zero) { 'widget window not found'; return }

# This checkout's debug build keeps its mock settings in the test identity's
# folder (rig.json from tools\rig.ps1, else the exe's own --test-identity).
# Any other copy gets the old guess: debug builds 'com.bostan7.tickpane\mock'.
$mockConfig = $null
if ([string]::Equals($proc.Path, $checkoutExe, 'OrdinalIgnoreCase')) {
    $rigFile = Join-Path (Split-Path -Parent $PSScriptRoot) '.tickpane-test\rig.json'
    if (Test-Path -LiteralPath $rigFile) { try { $mockConfig = (Get-Content -LiteralPath $rigFile -Raw | ConvertFrom-Json).identity.mockConfigFolder } catch {} }
    if (-not $mockConfig) { $idn = Get-ExeTestIdentity $proc.Path; if ($idn) { $mockConfig = $idn.mockConfigFolder } }
}
if ($mockConfig) { $settingsPath = Join-Path $mockConfig 'settings.json' }
else {
    $settingsFolder = if ($proc.Path -like '*\target\debug\*') { 'com.bostan7.tickpane\mock' } else { 'com.bostan7.tickpane' }
    $settingsPath = "$env:APPDATA\$settingsFolder\settings.json"
}
$noZ = 0x0004 -bor 0x0010          # SWP_NOZORDER | SWP_NOACTIVATE

function Get-Rect {
    $r = New-Object U+RECT
    [void][U]::GetWindowRect($widget, [ref]$r)
    return $r
}

function State([string]$label) {
    $r = Get-Rect
    $style = [long][U]::GetWindowLongPtr($widget, -16)
    $saved = if (Test-Path $settingsPath) { (Get-Content $settingsPath -Raw | ConvertFrom-Json | ConvertTo-Json -Compress -Depth 5) } else { '(no settings file)' }
    "$label rect=$($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T) sizebox=$(($style -band 0x40000) -ne 0)"
    "   settings: $saved"
}

switch ($Mode) {
    'lock' {
        Add-Type -AssemblyName UIAutomationClient
        Add-Type -AssemblyName UIAutomationTypes
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($widget)
        $isButton = New-Object System.Windows.Automation.PropertyCondition -ArgumentList ([System.Windows.Automation.AutomationElement]::ControlTypeProperty), ([System.Windows.Automation.ControlType]::Button)

        function Find-LockButton {
            # Chromium builds its accessibility tree on first request, so allow a few tries.
            for ($try = 0; $try -lt 12; $try++) {
                $found = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $isButton)
                foreach ($b in $found) { if ($b.Current.Name -match 'Lock position|Unlock to move') { return $b } }
                Start-Sleep -Milliseconds 300
            }
            return $null
        }

        State 'before:'
        foreach ($round in 1, 2) {
            $button = Find-LockButton
            if (-not $button) { 'lock button not found through UI Automation'; return }
            "pressing button named '$($button.Current.Name)'"
            # A button with a pressed state is exposed as a toggle rather than a plain click.
            $pattern = $null
            if ($button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { $pattern.Toggle() }
            elseif ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) { $pattern.Invoke() }
            else { 'the button supports neither toggle nor invoke'; return }
            Start-Sleep -Milliseconds 700
            State "after press ${round}:"
        }
    }
    'move' {
        State 'before:'
        $r = Get-Rect
        [void][U]::SetWindowPos($widget, [IntPtr]::Zero, ($r.L - 300), ($r.T + 150), (($r.R - $r.L) + 60), (($r.B - $r.T) + 45), $noZ)
        [void][U]::PostMessage($widget, 0x0232, [IntPtr]::Zero, [IntPtr]::Zero)     # WM_EXITSIZEMOVE
        Start-Sleep -Milliseconds 700
        State 'after move:'
    }
    'display' {
        State 'before:'
        $r = Get-Rect
        [void][U]::SetWindowPos($widget, [IntPtr]::Zero, ($r.L - 400), ($r.T + 300), 0, 0, ($noZ -bor 0x0001))   # + SWP_NOSIZE
        State 'shoved aside (app not told):'
        [void][U]::PostMessage($sentinel, 0x007E, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_DISPLAYCHANGE
        Start-Sleep -Milliseconds 1600
        State 'after display change:'
        $n = Get-Rect
        "returned to the saved placement: $($n.L -eq $r.L -and $n.T -eq $r.T)"
    }
    'ui' {
        Add-Type -AssemblyName UIAutomationClient
        Add-Type -AssemblyName UIAutomationTypes
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($widget)
        $everything = [System.Windows.Automation.Condition]::TrueCondition
        $below = [System.Windows.Automation.TreeScope]::Descendants

        function Find-Named([string]$name) {
            # The page's accessibility tree is built on first request and changes as the page does.
            for ($try = 0; $try -lt 12; $try++) {
                foreach ($el in $root.FindAll($below, $everything)) { if ($el.Current.Name -eq $name) { return $el } }
                Start-Sleep -Milliseconds 250
            }
            return $null
        }

        foreach ($step in ($Steps -split ';')) {
            $step = $step.Trim()
            if ($step -eq '') { continue }
            $verb, $arg = $step -split ':', 2
            switch ($verb) {
                'wait' { Start-Sleep -Milliseconds ([int]$arg) }
                'invoke' {
                    $el = Find-Named $arg
                    if (-not $el) { "invoke: '$arg' NOT FOUND"; continue }
                    $p = $null
                    if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke() }
                    elseif ($el.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { $p.Toggle() }
                    elseif ($el.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $p.Select() }
                    elseif ($el.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$p)) {
                        # Menu buttons and foldable headings expose expand/collapse instead of a plain press.
                        if ($p.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) { $p.Expand() } else { $p.Collapse() }
                    }
                    else { "invoke: '$arg' has no usable action"; continue }
                    "invoked '$arg'"
                }
                'set' {
                    $name, $value = $arg -split '=', 2
                    $el = Find-Named $name
                    if (-not $el) { "set: '$name' NOT FOUND"; continue }
                    $p = $null
                    if ($el.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$p)) { $p.SetValue($value); "set '$name'" }
                    else { "set: '$name' is not a text field" }
                }
                'dump' {
                    $kinds = 'Text', 'Button', 'Edit', 'MenuItem', 'RadioButton', 'Image'
                    $last = ''
                    foreach ($el in $root.FindAll($below, $everything)) {
                        $name = $el.Current.Name
                        $kind = $el.Current.ControlType.ProgrammaticName -replace 'ControlType\.', ''
                        if (-not $name -or $kinds -notcontains $kind) { continue }
                        $line = if ($kind -eq 'Text') { "  $name" } else { "  [$kind] $name" }
                        if ($line -ne $last) { $line }
                        $last = $line
                    }
                }
                'shot' {
                    # Draws the window's own pixels, so it works even while other windows cover the widget.
                    # The blurred backdrop is drawn by Windows and is not part of this picture.
                    $r = Get-Rect
                    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
                    $g = [System.Drawing.Graphics]::FromImage($bmp)
                    $hdc = $g.GetHdc()
                    [void][U]::PrintWindow($widget, $hdc, 2)
                    $g.ReleaseHdc($hdc)
                    $g.Dispose()
                    $bmp.Save($arg, [System.Drawing.Imaging.ImageFormat]::Png)
                    $bmp.Dispose()
                    "screenshot saved: $arg"
                }
                default { "unknown step '$step'" }
            }
        }
    }
    'endsession' {
        # What Windows does at shutdown and sign-out: every top-level window is
        # asked whether the session may end (WM_QUERYENDSESSION) and, if none
        # objects, told that it is ending (WM_ENDSESSION). Windows waits about
        # five seconds for each answer before it calls the program unresponsive.
        $all = @()
        foreach ($h in [U]::Order()) { if ([U]::Pid($h) -eq $proc.Id) { $all += $h } }
        "process $($proc.Id): asking its $($all.Count) top-level windows whether the session may end"
        $answer = [IntPtr]::Zero
        $objected = $false
        $total = [System.Diagnostics.Stopwatch]::StartNew()
        foreach ($h in $all) {
            $sent = [U]::SendMessageTimeout($h, 0x0011, [IntPtr]::Zero, [IntPtr]::Zero, 0, 15000, [ref]$answer)
            if ($sent -ne [IntPtr]::Zero -and $answer -eq [IntPtr]::Zero) { $objected = $true; "   window '$([U]::Cls($h))' objects" }
        }
        "asked: $($total.ElapsedMilliseconds) ms"
        if ($objected) { 'a window objected, so Windows would not end the session; nothing more is sent'; return }

        $slowest = 0
        foreach ($h in $all) {
            $one = [System.Diagnostics.Stopwatch]::StartNew()
            # wParam 1: the session is ending.
            [void][U]::SendMessageTimeout($h, 0x0016, [IntPtr]1, [IntPtr]::Zero, 0, 15000, [ref]$answer)
            $took = $one.ElapsedMilliseconds
            if ($took -gt $slowest) { $slowest = $took }
            if ($took -ge 20) { "   window '$([U]::Cls($h))' '$([U]::Txt($h))' answered after $took ms" }
        }
        "told every window that the session is ending: $($total.ElapsedMilliseconds) ms in all, the slowest answer $slowest ms (Windows allows about 5000)"
        # Once every window has answered, Windows ends the program.
        Start-Sleep -Milliseconds 200
        if ($proc.HasExited) { 'the app had exited by itself' }
        else { Stop-Process -Id $proc.Id -Force; 'the app was stopped, as Windows stops it' }
    }
    'blur' {
        $r = Get-Rect
        $pad = 28
        $form = New-Object System.Windows.Forms.Form
        $form.FormBorderStyle = 'None'
        $form.StartPosition = 'Manual'
        $form.ShowInTaskbar = $false
        $form.AutoScaleMode = 'None'
        $form.BackColor = [System.Drawing.Color]::Magenta      # makes any unpainted area obvious
        $form.Add_Paint({
            param($sender, $e)
            $colors = @([System.Drawing.Color]::White, [System.Drawing.Color]::Black, [System.Drawing.Color]::Red,
                [System.Drawing.Color]::Lime, [System.Drawing.Color]::Blue, [System.Drawing.Color]::Yellow)
            $x = 0; $i = 0
            while ($x -lt $sender.ClientSize.Width) {
                $brush = New-Object System.Drawing.SolidBrush $colors[$i % $colors.Count]
                $e.Graphics.FillRectangle($brush, $x, 0, 30, $sender.ClientSize.Height)
                $brush.Dispose()
                $x += 30; $i++
            }
        })
        $form.Show()
        # Size the pattern and slide it directly underneath the widget. Lowering our own
        # window is always allowed; raising another process's window is not.
        [void][U]::SetWindowPos($form.Handle, $widget, ($r.L - $pad), ($r.T - $pad), (($r.R - $r.L) + 2 * $pad), (($r.B - $r.T) + 2 * $pad), 0x0010)
        $w = ($r.R - $r.L) + 2 * $pad
        $h = ($r.B - $r.T) + 2 * $pad
        # Two captures: shortly after the pattern appears, and a few seconds later.
        foreach ($step in @(@{ wait = 70; suffix = '' }, @{ wait = 300; suffix = '-late' })) {
            for ($i = 0; $i -lt $step.wait; $i++) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10 }
            $path = $Shot -replace '\.png$', "$($step.suffix).png"
            $bmp = New-Object System.Drawing.Bitmap $w, $h
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            $g.CopyFromScreen(($r.L - $pad), ($r.T - $pad), 0, 0, (New-Object System.Drawing.Size $w, $h))
            $g.Dispose()
            $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
            $bmp.Dispose()
            "screenshot saved: $path ($w x $h)"
        }
        $form.Close()
    }
}
