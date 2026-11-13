# Inspects the running Tickpane widget: styles, z-order relative to the desktop,
# how quickly it follows "Show desktop", and an optional screenshot of its area.
param(
    [int]$ProcessId = 0,     # which tickpane process; default: this checkout's debug build, else the first one
    [switch]$ToggleDesktop,   # toggle "Show desktop", inspect, toggle back
    [string]$Shot = ''        # PNG path; with -ToggleDesktop it is taken while the desktop shows
)

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class T {
    [DllImport("user32.dll")] public static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int val, int size);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }

    public static string Cls(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, 256); return sb.ToString(); }
    public static string Txt(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static long Style(IntPtr h) { return (long)GetWindowLongPtr(h, -16); }
    public static long ExStyle(IntPtr h) { return (long)GetWindowLongPtr(h, -20); }
    public static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0; }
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
}
'@

# Physical pixels everywhere, so rectangles and the screenshot line up.
[void][T]::SetThreadDpiAwarenessContext([IntPtr](-4))

# Which copy to drive: -ProcessId; else the copy running from this checkout's
# debug build (tools\rig.ps1 start); failing that, the first tickpane process (so an installed copy can be checked).
$checkoutExe = [System.IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $PSScriptRoot) 'src-tauri\target\debug\tickpane.exe'))
$proc = $null
if ($ProcessId) {
    $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if (-not $proc) { 'there is no process with id ' + $ProcessId; return }
} else {
    $mine = @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'" | Where-Object { $_.ExecutablePath -and [string]::Equals($_.ExecutablePath, $checkoutExe, 'OrdinalIgnoreCase') })
    if ($mine.Count -gt 0) { $proc = Get-Process -Id $mine[0].ProcessId }
}
if (-not $proc -and $ProcessId -eq 0) { $proc = Get-Process -Name tickpane -ErrorAction SilentlyContinue | Select-Object -First 1 }
if (-not $proc) { 'tickpane is not running'; return }

function Find-Widget {
    foreach ($h in [T]::Order()) {
        if ([T]::Pid($h) -eq $proc.Id -and [T]::Txt($h) -eq 'Tickpane' -and [T]::Cls($h) -ne 'TickpaneDesktopSentinel') { return $h }
    }
    return [IntPtr]::Zero
}

function Find-Sentinel {
    foreach ($h in [T]::Order()) { if ([T]::Cls($h) -eq 'TickpaneDesktopSentinel') { return $h } }
    return [IntPtr]::Zero
}

$widget = Find-Widget
if ($widget -eq [IntPtr]::Zero) { 'widget window not found'; return }
$sentinel = Find-Sentinel

# What lies directly below the widget, once other Tickpane widgets (top-level,
# title "Tickpane", the widget's own window class, another process) are skipped:
# several test copies and the installed one may run together.
function Walk-Below {
    $cls = [T]::Cls($widget); $n = 0
    $h = [T]::GetWindow($widget, 2)
    while ($h -ne [IntPtr]::Zero -and [T]::Txt($h) -eq 'Tickpane' -and [T]::Cls($h) -eq $cls -and [T]::Pid($h) -ne $proc.Id) { $n++; $h = [T]::GetWindow($h, 2) }
    return @{ Next = $h; Between = $n }
}

function Above-Host {
    return ((Walk-Below).Next -eq [T]::Host())
}

function Report([string]$name) {
    $order = [T]::Order()
    $hostWnd = [T]::Host()
    $r = New-Object T+RECT
    [void][T]::GetWindowRect($widget, [ref]$r)
    $style = [T]::Style($widget)
    $ex = [T]::ExStyle($widget)
    $walk = Walk-Below
    $below = $walk.Next
    $wIdx = $order.IndexOf($widget)
    $hIdx = $order.IndexOf($hostWnd)

    # Windows that would be drawn over the widget: shown, not cloaked, not topmost, above it, overlapping it.
    $covering = 0
    for ($i = 0; $i -lt $wIdx; $i++) {
        $h = $order[$i]
        if (-not [T]::IsWindowVisible($h) -or [T]::IsIconic($h) -or [T]::Cloaked($h)) { continue }
        if (([T]::ExStyle($h) -band 0x8) -ne 0) { continue }
        $o = New-Object T+RECT
        [void][T]::GetWindowRect($h, [ref]$o)
        if ($o.L -lt $r.R -and $o.R -gt $r.L -and $o.T -lt $r.B -and $o.B -gt $r.T) { $covering++ }
    }

    "=== $name ==="
    "widget: class='$([T]::Cls($widget))' visible=$([T]::IsWindowVisible($widget)) iconic=$([T]::IsIconic($widget)) rect=$($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T)"
    "styles: toolwindow=$(($ex -band 0x80) -ne 0) appwindow=$(($ex -band 0x40000) -ne 0) topmost=$(($ex -band 0x8) -ne 0) minbox=$(($style -band 0x20000) -ne 0) maxbox=$(($style -band 0x10000) -ne 0) sizebox=$(($style -band 0x40000) -ne 0)"
    "z-order: total=$($order.Count) widget=$wIdx sentinel=$($order.IndexOf($sentinel)) host=$hIdx ($([T]::Cls($hostWnd))) directly-above-host=$($below -eq $hostWnd) widgets-between=$($walk.Between) below-widget='$([T]::Cls($below))'"
    "non-topmost windows drawn over the widget: $covering    foreground='$([T]::Cls([T]::GetForegroundWindow()))'"
    ''
}

function Capture([string]$path) {
    $r = New-Object T+RECT
    [void][T]::GetWindowRect($widget, [ref]$r)
    $pad = 28
    $w = ($r.R - $r.L) + 2 * $pad
    $h = ($r.B - $r.T) + 2 * $pad
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen(($r.L - $pad), ($r.T - $pad), 0, 0, (New-Object System.Drawing.Size $w, $h))
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "screenshot saved: $path ($w x $h)"
}

# Polls until the widget is (or is not) directly above the host; returns elapsed ms or -1.
function Wait-AboveHost([int]$timeoutMs, [int]$hostIndexAtMost, [int]$hostIndexAtLeast) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
        $order = [T]::Order()
        $hIdx = $order.IndexOf([T]::Host())
        if ($hIdx -le $hostIndexAtMost -and $hIdx -ge $hostIndexAtLeast -and (Above-Host)) { return $sw.ElapsedMilliseconds }
        Start-Sleep -Milliseconds 5
    }
    return -1
}

Report 'normal'

if ($ToggleDesktop) {
    $total = ([T]::Order()).Count
    $shellApp = New-Object -ComObject Shell.Application

    $shellApp.ToggleDesktop()
    # Raised means the host has left the bottom of the stack.
    $ms = Wait-AboveHost 2000 ($total - 20) 0
    "widget followed the raised desktop after: $ms ms"
    Start-Sleep -Milliseconds 700
    Report 'show desktop active'
    if ($Shot) { Capture $Shot }

    $shellApp.ToggleDesktop()
    $ms = Wait-AboveHost 2000 99999 ($total - 20)
    "widget back above the lowered desktop after: $ms ms"
    Start-Sleep -Milliseconds 700
    Report 'restored'
} elseif ($Shot) {
    Capture $Shot
}
