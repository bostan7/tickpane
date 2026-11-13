# Takes the README's pictures, docs/screenshots/*.png, from a debug build that
# talks to tools/mock-todoist.mjs with its demo tasks, never from an account.
#
#   tools\screenshots.ps1                    needs no Tickpane running
#   tools\screenshots.ps1 -CloseRunningCopy  first closes a running Tickpane
#                                            the way Quit does; start it again
#                                            from the Start menu afterwards
#
# The glass of Tickpane's windows is Windows' own blur of whatever lies behind
# them, so they are photographed on screen. For about a minute this script
# covers every monitor with a plain gradient, keeps that and the copy's windows
# on top, and before each picture checks that no window of another program
# lies over the area, so nothing of the user's can get into a picture. Quick
# add and the settings window take the keyboard, as they do in use: leave the
# keyboard and the mouse alone while it runs.
#
# A test run differs from a release build in two places, both in the settings
# window: a "mock API" tag after the title, and the mock's token entry under
# Account. Before that picture both are set to what a release build shows. Its
# notifications would say "[Test]"; TICKPANE_PLAIN_TOASTS=1 makes them look as
# a release build's (they stay silent).
#
# The last picture is a real reminder: Windows shows it, under the installed
# Tickpane's name and icon, in the corner of the main screen, and this script
# takes it away again afterwards. Only what changed in that corner after the
# reminder was asked for is kept; look at the picture before using it, since
# another program's notification could come at the same moment.
#
# The README's skins picture puts the widget in three skins side by side,
# each a picture of its own on the screen, and goes back to Default after.
#
# Needs the debug build (npx tauri build --debug --no-bundle), Node and
# PowerShell 7. Afterwards it closes the copy, the backdrop and the mock, and
# removes the mock's token entry and its folders. Exits with 1 on a failure.
# Needs a debug build WITHOUT a test identity (the reminder picture uses the
# installed app's app ID, and the mock folders and entries are the old
# com.bostan7.tickpane\mock and "Tickpane (mock API)" ones). Build one with:
#   $env:TICKPANE_TEST_IDENTITY='off'; npx tauri build --debug --no-bundle
# (a normal build afterwards brings the identity back). It stops at the start if
# the build has an identity.
param(
    [switch]$CloseRunningCopy,
    [int]$CdpPort = 9222
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'src-tauri\target\debug\tickpane.exe'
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

$builtIdentity = Get-ExeTestIdentity $exe
if ($builtIdentity -and $null -ne $builtIdentity.name) {
    Write-Host ("This build has the test identity '" + $builtIdentity.name + "'; this tool needs one without. Build without one first: `$env:TICKPANE_TEST_IDENTITY='off'; npx tauri build --debug --no-bundle (a normal build afterwards brings the identity back).")
    exit 1
}
$out = Join-Path $root 'docs\screenshots'
$work = Join-Path ([IO.Path]::GetTempPath()) 'tickpane-screenshots'
$mockBase = 'http://127.0.0.1:8787'
$tokenEntry = 'Tickpane (mock API): Todoist API token'
$releaseTokenEntry = 'Tickpane: Todoist API token'
$mockDirs = @((Join-Path $env:APPDATA 'com.bostan7.tickpane\mock'), (Join-Path $env:LOCALAPPDATA 'com.bostan7.tickpane\mock'))
# Around each window, as much of the backdrop as the widget keeps from the
# screen's edges (24 logical pixels at 150%).
$padding = 36
$env:CDP_PORT = "$CdpPort"

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Shots {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct MONITORINFO { public int Size; public RECT Monitor; public RECT Work; public uint Flags; }
    [StructLayout(LayoutKind.Sequential)] struct POWER { public byte AC, Battery, Percent, Saver; public uint Life, Full; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct CREDENTIAL {
        public uint Flags; public uint Type; public string TargetName; public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint CredentialBlobSize; public IntPtr CredentialBlob; public uint Persist;
        public uint AttributeCount; public IntPtr Attributes; public string TargetAlias; public string UserName;
    }

    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr window, uint relation);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr window, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT point);
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out POWER status);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref CREDENTIAL credential, uint flags);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredDeleteW(string target, uint type, uint flags);

    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, 256); return s.ToString(); }
    public static uint Process(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static bool Shown(IntPtr h) {
        int cloaked;
        return IsWindowVisible(h) && !IsIconic(h) && !(DwmGetWindowAttribute(h, 14, out cloaked, 4) == 0 && cloaked != 0);
    }
    // Top-level windows from the front to the back.
    public static List<IntPtr> Order() {
        var list = new List<IntPtr>();
        var h = GetTopWindow(IntPtr.Zero);
        for (int guard = 0; h != IntPtr.Zero && guard < 20000; guard++) { list.Add(h); h = GetWindow(h, 2); }
        return list;
    }
    public static IntPtr Find(uint process, string title) {
        foreach (var h in Order()) if (Process(h) == process && Title(h) == title && Shown(h)) return h;
        return IntPtr.Zero;
    }
    public static IntPtr FindClass(uint process, string name) {
        foreach (var h in Order()) if (Process(h) == process && Class(h) == name) return h;
        return IntPtr.Zero;
    }
    // On top of everything that is not kept on top, without taking the keyboard.
    public static void Raise(IntPtr h) { SetWindowPos(h, (IntPtr)(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); }
    // The window with a margin around it, kept on its monitor's work area.
    public static RECT Around(IntPtr h, int margin) {
        RECT r; GetWindowRect(h, out r);
        var info = new MONITORINFO { Size = Marshal.SizeOf(typeof(MONITORINFO)) };
        GetMonitorInfo(MonitorFromWindow(h, 2), ref info);
        return new RECT {
            L = Math.Max(r.L - margin, info.Work.L), T = Math.Max(r.T - margin, info.Work.T),
            R = Math.Min(r.R + margin, info.Work.R), B = Math.Min(r.B + margin, info.Work.B),
        };
    }
    // The first window of another program found over the area before the
    // backdrop, or null when there is none. Only the copy's windows may lie
    // between the backdrop and the camera.
    public static string Intruder(RECT area, uint copy, uint backdrop) {
        foreach (var h in Order()) {
            if (!Shown(h)) continue;
            RECT w; GetWindowRect(h, out w);
            if (w.R <= area.L || w.L >= area.R || w.B <= area.T || w.T >= area.B) continue;
            uint p = Process(h);
            if (p == backdrop) return null;
            if (p == copy) continue;
            return "\"" + Title(h) + "\" (" + Class(h) + ", process " + p + ")";
        }
        return "no backdrop under the area";
    }
    // The work area of the monitor a window is on.
    public static RECT WorkOf(IntPtr h) {
        var info = new MONITORINFO { Size = Marshal.SizeOf(typeof(MONITORINFO)) };
        GetMonitorInfo(MonitorFromWindow(h, 2), ref info);
        return info.Work;
    }
    // The smallest rectangle (left, top, right, bottom) holding every pixel of
    // two pictures of 32-bit pixels that differs by more than `threshold` in a
    // colour; null when none does.
    public static int[] Changed(byte[] a, byte[] b, int width, int height, int stride, int threshold) {
        int left = width, top = height, right = -1, bottom = -1;
        for (int y = 0; y < height; y++) {
            for (int x = 0; x < width; x++) {
                int i = y * stride + x * 4;
                if (Math.Abs(a[i] - b[i]) > threshold || Math.Abs(a[i + 1] - b[i + 1]) > threshold || Math.Abs(a[i + 2] - b[i + 2]) > threshold) {
                    if (x < left) left = x;
                    if (x > right) right = x;
                    if (y < top) top = y;
                    if (y > bottom) bottom = y;
                }
            }
        }
        return right < 0 ? null : new[] { left, top, right + 1, bottom + 1 };
    }
    public static bool CursorIn(RECT area) {
        POINT p; GetCursorPos(out p);
        return p.X >= area.L && p.X < area.R && p.Y >= area.T && p.Y < area.B;
    }
    // Why the glass would come out solid, or null.
    public static string SolidGlass() {
        POWER power;
        if (GetSystemPowerStatus(out power) && power.Saver == 1) return "energy saver is on";
        return null;
    }
    public static void SaveCredential(string target, string secret) {
        byte[] bytes = Encoding.UTF8.GetBytes(secret);
        IntPtr blob = Marshal.AllocHGlobal(bytes.Length);
        try {
            Marshal.Copy(bytes, 0, blob, bytes.Length);
            var c = new CREDENTIAL { Type = 1, TargetName = target, UserName = "Todoist", CredentialBlobSize = (uint)bytes.Length, CredentialBlob = blob, Persist = 2 };
            if (!CredWriteW(ref c, 0)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        } finally { Marshal.FreeHGlobal(blob); }
    }
    public static void DeleteCredential(string target) {
        if (CredDeleteW(target, 1, 0)) return;
        int code = Marshal.GetLastWin32Error();
        if (code != 1168) throw new System.ComponentModel.Win32Exception(code);
    }
}
'@

# Physical pixels everywhere, so that window rectangles and the screen agree.
[void][Shots]::SetThreadDpiAwarenessContext([IntPtr](-4))

# The block runs inside this function and sees its variables before the
# caller's, so they have names no caller uses.
function Wait-Until([scriptblock]$waitTest, [double]$waitSeconds = 20) {
    $waitEnd = (Get-Date).AddSeconds($waitSeconds)
    while ((Get-Date) -lt $waitEnd) {
        if (& $waitTest) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return [bool](& $waitTest)
}

function Step([string]$text) { Write-Host "-- $text" }

function Page([string[]]$steps, [string]$page = 'widget') {
    $env:CDP_PAGE = $page
    try {
        $output = & node (Join-Path $PSScriptRoot 'cdp.mjs') @steps 2>&1
        if ($LASTEXITCODE -ne 0) { throw "The $page page did not do `"$($steps -join '", "')`": $($output -join ' ')" }
        $output
    } finally {
        Remove-Item Env:\CDP_PAGE -ErrorAction SilentlyContinue
    }
}

function Invoke-Backend([string]$command, [string]$arguments = '{}', [string]$page = 'widget') {
    Page @("eval:window.__TAURI_INTERNALS__.invoke('$command', $arguments)") $page | Out-Null
}

function Copies { @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'") }

# `--quit` reaches the running copy, but with none running it starts a full
# copy; with the mock's address in its environment that one cannot reach an
# account.
function Quit-Copy {
    $env:TICKPANE_API_BASE = $mockBase
    try { & $exe --quit | Out-Null } finally { Remove-Item Env:\TICKPANE_API_BASE -ErrorAction SilentlyContinue }
}

# Takes the picture's reminder away from the screen and the notification
# centre, by its tag, through Windows PowerShell, which can call WinRT.
function Remove-Reminder([string]$tag) {
    $script = @"
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
[Windows.UI.Notifications.ToastNotificationManager]::History.Remove('$tag', 'reminders', 'com.bostan7.tickpane')
"@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
    & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -EncodedCommand $encoded | Out-Null
}

# A part of the screen as a picture, and its pixels.
function Get-Screen([Shots+RECT]$area) {
    $bitmap = [System.Drawing.Bitmap]::new($area.R - $area.L, $area.B - $area.T, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($area.L, $area.T, 0, 0, $bitmap.Size)
    $graphics.Dispose()
    $bitmap
}

function Get-Pixels([System.Drawing.Bitmap]$bitmap) {
    $all = [System.Drawing.Rectangle]::new(0, 0, $bitmap.Width, $bitmap.Height)
    $data = $bitmap.LockBits($all, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $bytes = [byte[]]::new($data.Stride * $bitmap.Height)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $bytes, 0, $bytes.Length)
    $stride = $data.Stride
    $bitmap.UnlockBits($data)
    @{ Bytes = $bytes; Stride = $stride }
}

# Photographs a window with the backdrop around it. Windows redraws the glass
# for the new order in the pause. With -keep the picture is handed back
# instead of saved.
function Save-Shot([IntPtr]$window, [string]$name, [int]$settle = 700, [switch]$keep) {
    [Shots]::Raise($window)
    Start-Sleep -Milliseconds $settle
    $area = [Shots]::Around($window, $padding)
    $intruder = [Shots]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id)
    if ($intruder) {
        # Some programs put a window over everything for a moment (seen twice
        # with the Claude app's on 2026-11-11): give it a few seconds to go.
        Write-Host "   $intruder lies over $name; waiting for it to go"
        [void](Wait-Until { [Shots]::Raise($window); -not [Shots]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id) } 8)
        Start-Sleep -Milliseconds $settle
        $intruder = [Shots]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id)
    }
    if ($intruder) { throw "Not taken, ${name}: a window of another program lies over it: $intruder." }
    if ([Shots]::CursorIn($area)) {
        Write-Host "   the mouse pointer is over $name; waiting for it to move away"
        if (-not (Wait-Until { -not [Shots]::CursorIn($area) } 20)) { Write-Host '   it did not; the picture may show what the pointer is over' }
    }
    $bitmap = [System.Drawing.Bitmap]::new($area.R - $area.L, $area.B - $area.T)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($area.L, $area.T, 0, 0, $bitmap.Size)
    $graphics.Dispose()
    if ($keep) { return $bitmap }
    $file = Join-Path $out "$name.png"
    $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Host "   saved $file"
}

# Pictures side by side on a transparent ground, `gap` pixels apart, saved as
# one; each keeps its own backdrop margin.
function Save-SideBySide([System.Drawing.Bitmap[]]$pictures, [string]$name, [int]$gap) {
    $width = ($pictures | Measure-Object -Property Width -Sum).Sum + $gap * ($pictures.Count - 1)
    $height = ($pictures | Measure-Object -Property Height -Maximum).Maximum
    $sheet = [System.Drawing.Bitmap]::new($width, $height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($sheet)
    $graphics.Clear([System.Drawing.Color]::Transparent)
    $x = 0
    foreach ($picture in $pictures) {
        $graphics.DrawImageUnscaled($picture, $x, 0)
        $x += $picture.Width + $gap
    }
    $graphics.Dispose()
    $file = Join-Path $out "$name.png"
    $sheet.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $sheet.Dispose()
    Write-Host "   saved $file"
}

# A gradient over every monitor, with no window of the user's in it. It runs in
# a PowerShell of its own, so that it keeps painting while this one waits, and
# ends when this one does.
$backdropScript = @'
$parentId = __PARENT__
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[void][System.Windows.Forms.Application]::SetHighDpiMode([System.Windows.Forms.HighDpiMode]::PerMonitorV2)
$forms = foreach ($screen in [System.Windows.Forms.Screen]::AllScreens) {
    $area = $screen.WorkingArea
    $bitmap = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $all = [System.Drawing.Rectangle]::new(0, 0, $area.Width, $area.Height)
    $base = [System.Drawing.Drawing2D.LinearGradientBrush]::new($all, [System.Drawing.Color]::FromArgb(255, 22, 40, 68), [System.Drawing.Color]::FromArgb(255, 52, 98, 106), [single]35)
    $g.FillRectangle($base, $all)
    foreach ($blob in @(@(0.80, 0.22, 0.70, 222, 144, 92), @(0.22, 0.70, 0.80, 118, 92, 178), @(0.58, 0.95, 0.60, 64, 152, 140))) {
        $radius = [Math]::Max($area.Width, $area.Height) * $blob[2] / 2
        $cx = $area.Width * $blob[0]
        $cy = $area.Height * $blob[1]
        $path = [System.Drawing.Drawing2D.GraphicsPath]::new()
        $path.AddEllipse([single]($cx - $radius), [single]($cy - $radius), [single](2 * $radius), [single](2 * $radius))
        $brush = [System.Drawing.Drawing2D.PathGradientBrush]::new($path)
        $brush.CenterColor = [System.Drawing.Color]::FromArgb(170, $blob[3], $blob[4], $blob[5])
        $brush.SurroundColors = [System.Drawing.Color[]]@([System.Drawing.Color]::FromArgb(0, $blob[3], $blob[4], $blob[5]))
        $g.FillPath($brush, $path)
    }
    $g.Dispose()
    $form = [System.Windows.Forms.Form]::new()
    $form.FormBorderStyle = 'None'
    $form.ShowInTaskbar = $false
    $form.TopMost = $true
    $form.StartPosition = 'Manual'
    $form.Bounds = $area
    $form.Text = 'Tickpane screenshot backdrop'
    $form.BackgroundImage = $bitmap
    $form.BackgroundImageLayout = 'None'
    $form
}
foreach ($form in $forms) { $form.Show() }
$started = Get-Date
$timer = [System.Windows.Forms.Timer]::new()
$timer.Interval = 500
$timer.Add_Tick({
    if (-not (Get-Process -Id $parentId -ErrorAction SilentlyContinue) -or ((Get-Date) - $started).TotalMinutes -gt 5) {
        [System.Windows.Forms.Application]::Exit()
    }
})
$timer.Start()
[System.Windows.Forms.Application]::Run()
'@

# ------------------------------------------------------------------ before

if (-not (Test-Path -LiteralPath $exe)) { throw "No debug build at $exe; run npx tauri build --debug --no-bundle first." }
$solid = [Shots]::SolidGlass()
if ($solid) { throw "Windows would draw the glass solid ($solid); try again without it." }
$answering = try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false }
if ($answering) { throw "Something already answers at $mockBase; stop it first." }

# One copy runs at a time: a running Tickpane would take the test copy's place.
$running = Copies
if ($running.Count -gt 0) {
    if (-not $CloseRunningCopy) {
        throw "Tickpane is running ($($running[0].ExecutablePath)). Quit it from its tray menu, or run this with -CloseRunningCopy."
    }
    Step "closing the running Tickpane, as Quit does"
    Quit-Copy
    if (-not (Wait-Until { (Copies).Count -eq 0 } 20)) { throw 'The running Tickpane did not quit.' }
}

New-Item -ItemType Directory -Force -Path $out, $work | Out-Null
$script:mock = $null
$script:backdrop = $null
$script:copy = $null
$failed = $false

try {
    Step 'starting the mock API with the demo tasks'
    $script:mock = Start-Process -FilePath node -NoNewWindow -PassThru `
        -ArgumentList @("`"$(Join-Path $PSScriptRoot 'mock-todoist.mjs')`"", ([uri]$mockBase).Port, 'demo') `
        -RedirectStandardOutput (Join-Path $work 'mock.out.txt') -RedirectStandardError (Join-Path $work 'mock.err.txt')
    if (-not (Wait-Until { try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false } } 15)) { throw 'The mock API did not start.' }
    [Shots]::SaveCredential($tokenEntry, 'test-token')
    # Default settings: the widget where a first start puts it.
    foreach ($dir in $mockDirs) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }

    Step 'putting up the backdrop'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($backdropScript.Replace('__PARENT__', "$PID")))
    $script:backdrop = Start-Process -FilePath (Get-Process -Id $PID).Path -PassThru -WindowStyle Hidden `
        -ArgumentList '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded
    if (-not (Wait-Until { [Shots]::Find($script:backdrop.Id, 'Tickpane screenshot backdrop') -ne [IntPtr]::Zero } 30)) { throw 'The backdrop did not show.' }

    Step 'starting a debug copy against the mock, unpinned so that it can sit on the backdrop'
    $start = [System.Diagnostics.ProcessStartInfo]::new('cmd.exe')
    $start.Arguments = "/c `"`"$exe`" > `"$(Join-Path $work 'copy.out.txt')`" 2> `"$(Join-Path $work 'copy.err.txt')`"`""
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.Environment['TICKPANE_API_BASE'] = $mockBase
    $start.Environment['TICKPANE_PIN'] = 'off'
    $start.Environment['TICKPANE_PLAIN_TOASTS'] = '1'
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=$CdpPort"
    [void][System.Diagnostics.Process]::Start($start)
    if (-not (Wait-Until { (Copies).Count -gt 0 } 20)) { throw 'The debug copy did not start.' }
    $script:copy = (Copies)[0]
    $ready = Wait-Until { try { (Page @("eval:typeof window.__TAURI_INTERNALS__?.invoke")) -match 'function' } catch { $false } } 40
    if (-not $ready) { throw "The copy's page did not load." }
    $ui = (Page @("eval:window.__TAURI_INTERNALS__.invoke('get_ui_state')")) -join "`n" | ConvertFrom-Json
    if (-not $ui.mockApi) { throw 'The copy does not use the mock API; stopping before anything else.' }
    Invoke-Backend 'set_locked' '{ locked: true }'
    # The demo has three tasks done earlier today, which the footer counts.
    Page @('waitfor:Plan the product launch', 'waitfor:3 done today', 'wait:1500') | Out-Null
    $widget = [Shots]::Find($script:copy.ProcessId, 'Tickpane')
    $tray = [Shots]::FindClass($script:copy.ProcessId, 'tray_icon_app')
    if ($widget -eq [IntPtr]::Zero -or $tray -eq [IntPtr]::Zero) { throw "The copy's widget or tray window was not found." }

    Step 'the widget'
    Save-Shot $widget 'widget'

    Step 'what was done today'
    Page @('click:3 done today', 'waitfor:Done today', 'unhover', 'eval:document.activeElement?.blur?.()', 'wait:500') | Out-Null
    Save-Shot $widget 'done-today'
    Page @('click:Back to the tasks', 'unhover', 'wait:300') | Out-Null

    Step 'an opened task, in its project'
    # Its project's view, where it comes first, so that it opens without the
    # list scrolling. After the click the pointer is moved off the page and
    # the button lets go of the keyboard, or the rows would show their hover
    # styles and buttons.
    Invoke-Backend 'set_view' "{ view: { kind: 'project', projectId: 'launch' } }"
    Page @('waitfor:This week', 'click:Open Plan the product launch', 'waitfor:Open in Todoist', 'unhover', 'eval:document.activeElement?.blur?.()', 'wait:600') | Out-Null
    Save-Shot $widget 'opened-task'
    Page @('click:Close Plan the product launch', 'unhover', 'wait:300') | Out-Null
    Invoke-Backend 'set_view' "{ view: { kind: 'today' } }"
    Page @('waitfor:Water the plants', 'wait:400') | Out-Null

    Step 'compact'
    Invoke-Backend 'set_compact' '{ compact: true }'
    Start-Sleep -Milliseconds 900
    Save-Shot $widget 'compact'
    Invoke-Backend 'set_compact' '{ compact: false }'
    Start-Sleep -Milliseconds 600

    Step 'three skins side by side'
    # The same view in each, the skin chosen as Settings does; the glass takes
    # the skin's tint, so each is photographed on the screen.
    $skinShots = @()
    try {
        foreach ($skin in 'midnight', 'paper', 'contrast') {
            Invoke-Backend 'set_skin' "{ id: 'builtin:$skin' }"
            Page @('waitfor:Water the plants', 'unhover', 'wait:1200') | Out-Null
            $skinShots += Save-Shot $widget "skin-$skin" 700 -keep
        }
        Save-SideBySide $skinShots 'skins' 24
    } finally {
        foreach ($each in $skinShots) { $each.Dispose() }
        Invoke-Backend 'set_skin' "{ id: 'builtin:default' }"
        Start-Sleep -Milliseconds 800
    }

    Step 'quick add, just after a task was added'
    # "Add a task…" in the tray menu (muda numbers the items from 1000 in the
    # order src-tauri/src/tray.rs makes them).
    [void][Shots]::PostMessageW($tray, 0x0111, [IntPtr]1002, [IntPtr]::Zero)
    if (-not (Wait-Until { [Shots]::Find($script:copy.ProcessId, 'Tickpane quick add') -ne [IntPtr]::Zero } 10)) { throw 'Quick add did not open.' }
    $popup = [Shots]::Find($script:copy.ProcessId, 'Tickpane quick add')
    Page @('fill:New task=Call the plumber tomorrow 10am #Home p2', 'key:Enter', 'waitfor:Added to') 'quick-add' | Out-Null
    # The line shows for 1.6 seconds before the box closes, and the box is
    # kept on top already.
    Save-Shot $popup 'quick-add' 150
    [void](Wait-Until { [Shots]::Find($script:copy.ProcessId, 'Tickpane quick add') -eq [IntPtr]::Zero } 10)

    Step 'the settings window'
    [void][Shots]::PostMessageW($tray, 0x0111, [IntPtr]1004, [IntPtr]::Zero)
    if (-not (Wait-Until { [Shots]::Find($script:copy.ProcessId, 'Tickpane settings') -ne [IntPtr]::Zero } 15)) { throw 'The settings window did not open.' }
    $settings = [Shots]::Find($script:copy.ProcessId, 'Tickpane settings')
    Page @('waitfor:Start with Windows', 'wait:800') 'settings' | Out-Null
    # What a release build shows in the two places where a test run differs.
    $release = "(() => { document.querySelectorAll('.tag').forEach((tag) => tag.remove()); for (const note of document.querySelectorAll('p.note')) note.textContent = note.textContent.replace('$tokenEntry', '$releaseTokenEntry'); return true; })()"
    Page @("eval:$release", 'wait:300') 'settings' | Out-Null
    Save-Shot $settings 'settings'
    # From the widget's page: asked from its own page, the window closes
    # before the call can answer, and the call is taken for a failure.
    Invoke-Backend 'settings_close'
    [void](Wait-Until { [Shots]::Find($script:copy.ProcessId, 'Tickpane settings') -eq [IntPtr]::Zero } 10)

    Step 'a reminder, as Windows shows it'
    # Last, since it stays on the screen until it is answered. Windows draws
    # notifications in the corner of the main screen, in no window this can
    # find, so the corner is photographed before and after it comes, and the
    # part that changed is the notification. The corner lies below the widget.
    $work = [Shots]::WorkOf($widget)
    $corner = New-Object Shots+RECT
    $corner.L = $work.R - 720; $corner.T = $work.B - 520; $corner.R = $work.R; $corner.B = $work.B
    $intruder = [Shots]::Intruder($corner, $script:copy.ProcessId, $script:backdrop.Id)
    if ($intruder) { throw "Not taken, reminder: a window of another program lies over the corner: $intruder." }
    $plain = Get-Screen $corner
    $script:reminderTag = 'd9'
    Invoke-RestMethod "$mockBase/control/due-soon?seconds=6&id=$($script:reminderTag)" | Out-Null
    Invoke-Backend 'refresh'
    # Due in six seconds; then it slides in.
    Start-Sleep -Seconds 10
    $shown = Get-Screen $corner
    $before = Get-Pixels $plain
    $after = Get-Pixels $shown
    $bounds = [Shots]::Changed($before.Bytes, $after.Bytes, $shown.Width, $shown.Height, $after.Stride, 24)
    if ($null -eq $bounds) { throw 'No notification appeared in the corner for the reminder.' }
    $crop = [System.Drawing.Rectangle]::FromLTRB(
        [Math]::Max(0, $bounds[0] - $padding), [Math]::Max(0, $bounds[1] - $padding),
        [Math]::Min($shown.Width, $bounds[2] + $padding), [Math]::Min($shown.Height, $bounds[3] + $padding))
    $picture = $shown.Clone($crop, $shown.PixelFormat)
    $file = Join-Path $out 'reminder.png'
    $picture.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    foreach ($each in $picture, $plain, $shown) { $each.Dispose() }
    Write-Host "   saved $file (the notification took $($bounds[2] - $bounds[0]) by $($bounds[3] - $bounds[1]) pixels; look at it before using it)"
} catch {
    $failed = $true
    Write-Host "FAILED: $($_.Exception.Message)"
} finally {
    Step 'cleaning up'
    if ($script:reminderTag) { Remove-Reminder $script:reminderTag }
    if ((Copies | Where-Object { $_.ExecutablePath -eq $exe }).Count -gt 0) {
        Quit-Copy
        [void](Wait-Until { (Copies | Where-Object { $_.ExecutablePath -eq $exe }).Count -eq 0 } 20)
    }
    if ($script:backdrop -and -not $script:backdrop.HasExited) { Stop-Process -Id $script:backdrop.Id -Force -ErrorAction SilentlyContinue }
    if ($script:mock -and -not $script:mock.HasExited) { Stop-Process -Id $script:mock.Id -Force -ErrorAction SilentlyContinue }
    [Shots]::DeleteCredential($tokenEntry)
    foreach ($dir in $mockDirs) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
    if ($running.Count -gt 0) { Write-Host 'Tickpane was closed for this; start it again from the Start menu.' }
}
if ($failed) { exit 1 }
Write-Host "Pictures in $out"
exit 0
