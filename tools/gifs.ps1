# Records the README's animated pictures, docs/gifs/*.gif, from a debug build
# that talks to the three mocks with their demo data, never to an account.
#
#   tools\gifs.ps1                     needs no Tickpane running
#   tools\gifs.ps1 -CloseRunningCopy   first closes a running Tickpane the way
#                                      Quit does; start it again from the Start
#                                      menu afterwards
#   tools\gifs.ps1 -Only hero,skins    records only those clips
#
# Like tools\screenshots.ps1, it covers every monitor with a plain gradient for
# a few minutes (the glass is Windows' blur of what lies behind it) and keeps
# the copy's windows on top of it. Every action is sent to the pages through
# the DevTools port (tools\cdp.mjs) or as a window message: no real key or
# mouse input is made, and the real pointer is not in the frames. A drawn
# pointer inside the widget shows where each click goes. Leave the keyboard
# and the mouse alone while it runs all the same, since quick add takes the
# keyboard as it does in use.
#
# Frames are taken from the screen at 15 a second and turned into GIFs with
# ffmpeg (palettegen/paletteuse). Needs the debug build (npx tauri build
# --debug --no-bundle), Node, ffmpeg on PATH and PowerShell 7. Afterwards it
# closes the copy, the backdrop and the mocks, and removes the mock's token
# entry and its folders. Exits with 1 on a failure.
# Needs a debug build WITHOUT a test identity (the reminder picture uses the
# installed app's app ID, and the mock folders and entries are the old
# com.bostan7.tickpane\mock and "Tickpane (mock API)" ones). Build one with:
#   $env:TICKPANE_TEST_IDENTITY='off'; npx tauri build --debug --no-bundle
# (a normal build afterwards brings the identity back). It stops at the start if
# the build has an identity.
param(
    [switch]$CloseRunningCopy,
    [string[]]$Only = @(),
    [int]$CdpPort = 9222,
    [int]$Fps = 15,
    [int]$Width = 560,
    # Another debug build to use, for example one built with its own
    # CARGO_TARGET_DIR while something else uses src-tauri\target.
    [string]$Exe = ''
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$exe = if ($Exe) { $Exe } else { Join-Path $root 'src-tauri\target\debug\tickpane.exe' }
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
$out = Join-Path $root 'docs\gifs'
$work = Join-Path ([IO.Path]::GetTempPath()) 'tickpane-gifs'
$mocks = @(
    @{ File = 'mock-todoist.mjs'; Port = 8787; Env = 'TICKPANE_API_BASE' },
    @{ File = 'mock-notion.mjs'; Port = 8788; Env = 'TICKPANE_NOTION_API_BASE' },
    @{ File = 'mock-google.mjs'; Port = 8789; Env = 'TICKPANE_GOOGLE_API_BASE' }
)
$tokenEntry = 'Tickpane (mock API): Todoist API token'
$mockDirs = @((Join-Path $env:APPDATA 'com.bostan7.tickpane\mock'), (Join-Path $env:LOCALAPPDATA 'com.bostan7.tickpane\mock'))
$padding = 36
$env:CDP_PORT = "$CdpPort"

Add-Type -AssemblyName System.Drawing
$references = @('System.Drawing.Common', 'System.Drawing.Primitives', 'System.Threading.Thread', 'System.Runtime.InteropServices', 'System.Collections', 'System.ComponentModel.Primitives', 'Microsoft.Win32.Primitives')
# .NET 9 and later keep part of System.Drawing's types in this assembly, which
# lies beside System.Drawing.Common.
foreach ($private in 'System.Private.Windows.Core.dll', 'System.Private.Windows.GdiPlus.dll') {
    $path = Join-Path (Split-Path ([System.Drawing.Bitmap].Assembly.Location)) $private
    if (Test-Path -LiteralPath $path) { $references += $path }
}
Add-Type -ReferencedAssemblies $references -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class Gif {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] struct MONITORINFO { public int Size; public RECT Monitor; public RECT Work; public uint Flags; }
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
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr window, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref CREDENTIAL credential, uint flags);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredDeleteW(string target, uint type, uint flags);

    static string Title(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, 256); return s.ToString(); }
    static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    static uint Process(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    static List<IntPtr> Order() {
        var list = new List<IntPtr>();
        var h = GetTopWindow(IntPtr.Zero);
        for (int guard = 0; h != IntPtr.Zero && guard < 20000; guard++) { list.Add(h); h = GetWindow(h, 2); }
        return list;
    }
    public static IntPtr Find(uint process, string title) {
        foreach (var h in Order()) if (Process(h) == process && Title(h) == title && IsWindowVisible(h) && !IsIconic(h)) return h;
        return IntPtr.Zero;
    }
    public static IntPtr FindClass(uint process, string name) {
        foreach (var h in Order()) if (Process(h) == process && Class(h) == name) return h;
        return IntPtr.Zero;
    }
    public static void Raise(IntPtr h) { SetWindowPos(h, (IntPtr)(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); }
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
    // backdrop, or null when there is none.
    public static string Intruder(RECT area, uint copy, uint backdrop) {
        foreach (var h in Order()) {
            if (!IsWindowVisible(h) || IsIconic(h)) continue;
            RECT w; GetWindowRect(h, out w);
            if (w.R <= area.L || w.L >= area.R || w.B <= area.T || w.T >= area.B) continue;
            uint p = Process(h);
            if (p == backdrop) return null;
            if (p == copy) continue;
            return "\"" + Title(h) + "\" (" + Class(h) + ", process " + p + ")";
        }
        return "no backdrop under the area";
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

    // Frames of one part of the screen, numbered by when they were due, so
    // that a slow frame repeats the one before rather than speeding time up.
    static Thread recorder;
    static volatile bool stopping;
    public static int Frames;
    public static void Start(RECT area, string folder, int fps) {
        stopping = false;
        Frames = 0;
        recorder = new Thread(() => {
            SetThreadDpiAwarenessContext((IntPtr)(-4));
            int width = area.R - area.L, height = area.B - area.T;
            var clock = Stopwatch.StartNew();
            string last = null;
            int next = 0;
            using (var bitmap = new Bitmap(width, height, PixelFormat.Format32bppArgb))
            using (var graphics = Graphics.FromImage(bitmap)) {
                while (!stopping) {
                    graphics.CopyFromScreen(area.L, area.T, 0, 0, new Size(width, height));
                    int index = (int)(clock.ElapsedMilliseconds * fps / 1000);
                    if (index < next) index = next;
                    string file = Path.Combine(folder, index.ToString("D5") + ".png");
                    bitmap.Save(file, ImageFormat.Png);
                    if (last != null) for (int k = next; k < index; k++) File.Copy(last, Path.Combine(folder, k.ToString("D5") + ".png"), true);
                    last = file;
                    next = index + 1;
                    Frames = next;
                    int wait = (int)((long)next * 1000 / fps - clock.ElapsedMilliseconds);
                    if (wait > 0) Thread.Sleep(wait);
                }
            }
        });
        recorder.IsBackground = true;
        recorder.Start();
    }
    public static void Stop() { stopping = true; if (recorder != null) recorder.Join(); }
}
'@

[void][Gif]::SetThreadDpiAwarenessContext([IntPtr](-4))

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

# Script for a page, sent as base64 so that no quoting gets in the way.
function Run-Script([string]$js, [string]$page = 'widget') {
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($js))
    Page @("eval:(0, eval)(new TextDecoder().decode(Uint8Array.from(atob('$b64'), (c) => c.charCodeAt(0))))") $page
}

# A drawn pointer in the widget's page, since the real one is not in the
# frames and is never moved. to(name) glides to the element with that
# accessible name or exact text.
$pointerJs = @'
(() => {
  if (window.__gif) return "ok";
  const arrow = document.createElement("div");
  arrow.innerHTML = '<svg width="22" height="24" viewBox="0 0 22 24"><path d="M3 2 L3 19.5 L7.8 15.2 L11.2 22.4 L14.4 21 L11 13.8 L17.6 13.8 Z" fill="#ffffff" stroke="#111111" stroke-width="1.6" stroke-linejoin="round"/></svg>';
  Object.assign(arrow.style, { position: "fixed", left: "70%", top: "55%", zIndex: "2147483647", pointerEvents: "none",
    transition: "left .55s cubic-bezier(.3,.7,.3,1), top .55s cubic-bezier(.3,.7,.3,1)", filter: "drop-shadow(0 1px 1.5px rgba(0,0,0,.45))" });
  document.body.appendChild(arrow);
  const find = (name) => [...document.querySelectorAll("[aria-label]")].find((e) => e.getAttribute("aria-label") === name)
    || [...document.querySelectorAll("button, a, span, p, li, div")].find((e) => e.children.length === 0 && e.textContent.trim() === name);
  window.__gif = {
    to(name) {
      const e = find(name);
      if (!e) return "missing " + name;
      const r = e.getBoundingClientRect();
      arrow.style.left = (r.left + Math.min(r.width / 2, 18) - 3) + "px";
      arrow.style.top = (r.top + r.height / 2 - 3) + "px";
      return "ok";
    },
    park() { arrow.style.left = "78%"; arrow.style.top = "62%"; return "ok"; },
  };
  return "ok";
})()
'@

function Pointer([string]$name) {
    $result = Page @("eval:window.__gif.to($(ConvertTo-Json $name))")
    if (($result -join '') -notmatch 'ok') { throw "The pointer did not find `"$name`": $result" }
    Start-Sleep -Milliseconds 650
}

# Types text into a field one letter at a time, as a person would.
function Type-Into([string]$field, [string]$text, [string]$page = 'widget', [int]$gap = 45) {
    $steps = for ($i = 1; $i -le $text.Length; $i++) { "fill:$field=$($text.Substring(0, $i))"; "wait:$gap" }
    Page $steps $page | Out-Null
}

function Copies { @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'") }

function Quit-Copy {
    foreach ($mock in $mocks) { Set-Item "Env:\$($mock.Env)" "http://127.0.0.1:$($mock.Port)" }
    try { & $exe --quit | Out-Null } finally { foreach ($mock in $mocks) { Remove-Item "Env:\$($mock.Env)" -ErrorAction SilentlyContinue } }
}

# Records a clip of the area around a window while the block runs, then makes
# the GIF.
function Record-Clip([string]$name, [IntPtr]$window, [scriptblock]$actions, [int]$lead = 600, [int]$tail = 900) {
    if ($Only.Count -gt 0 -and $Only -notcontains $name) { return }
    Step $name
    [Gif]::Raise($window)
    Start-Sleep -Milliseconds 700
    $area = [Gif]::Around($window, $padding)
    $intruder = [Gif]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id)
    if ($intruder) {
        Write-Host "   $intruder lies over $name; waiting for it to go"
        [void](Wait-Until { [Gif]::Raise($window); -not [Gif]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id) } 8)
        $intruder = [Gif]::Intruder($area, $script:copy.ProcessId, $script:backdrop.Id)
        if ($intruder) { throw "Not recorded, ${name}: a window of another program lies over it: $intruder." }
    }
    $frames = Join-Path $work $name
    Remove-Item -LiteralPath $frames -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $frames | Out-Null
    [Gif]::Start($area, $frames, $Fps)
    try {
        Start-Sleep -Milliseconds $lead
        & $actions
        Start-Sleep -Milliseconds $tail
    } finally {
        [Gif]::Stop()
    }
    $file = Join-Path $out "$name.gif"
    $filter = "scale=${Width}:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=160:stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle"
    & ffmpeg -hide_banner -loglevel error -y -framerate $Fps -i (Join-Path $frames '%05d.png') -vf $filter -loop 0 $file
    if ($LASTEXITCODE -ne 0) { throw "ffmpeg could not make $file." }
    Write-Host ("   saved {0} ({1} frames, {2:N1} MB)" -f $file, [Gif]::Frames, ((Get-Item $file).Length / 1MB))
}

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
    $form.Text = 'Tickpane GIF backdrop'
    $form.BackgroundImage = $bitmap
    $form.BackgroundImageLayout = 'None'
    $form
}
foreach ($form in $forms) { $form.Show() }
$started = Get-Date
$timer = [System.Windows.Forms.Timer]::new()
$timer.Interval = 500
$timer.Add_Tick({
    if (-not (Get-Process -Id $parentId -ErrorAction SilentlyContinue) -or ((Get-Date) - $started).TotalMinutes -gt 8) {
        [System.Windows.Forms.Application]::Exit()
    }
})
$timer.Start()
[System.Windows.Forms.Application]::Run()
'@

# ------------------------------------------------------------------ before

if (-not (Test-Path -LiteralPath $exe)) { throw "No debug build at $exe; run npx tauri build --debug --no-bundle first." }
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) { throw 'ffmpeg is not on PATH.' }
foreach ($mock in $mocks) {
    $busy = try { Invoke-WebRequest "http://127.0.0.1:$($mock.Port)/" -TimeoutSec 2 -SkipHttpErrorCheck | Out-Null; $true } catch { $false }
    if ($busy) { throw "Something already answers on port $($mock.Port); stop it first." }
}

$running = Copies
if ($running.Count -gt 0) {
    if (-not $CloseRunningCopy) {
        throw "Tickpane is running ($($running[0].ExecutablePath)). Quit it from its tray menu, or run this with -CloseRunningCopy."
    }
    Step 'closing the running Tickpane, as Quit does'
    Quit-Copy
    if (-not (Wait-Until { (Copies).Count -eq 0 } 20)) { throw 'The running Tickpane did not quit.' }
}

New-Item -ItemType Directory -Force -Path $out, $work | Out-Null
$script:mockProcs = @()
$script:backdrop = $null
$script:copy = $null
$failed = $false

try {
    Step 'starting the three mocks with their demo data'
    foreach ($mock in $mocks) {
        $script:mockProcs += Start-Process -FilePath node -NoNewWindow -PassThru `
            -ArgumentList @("`"$(Join-Path $PSScriptRoot $mock.File)`"", $mock.Port, 'demo') `
            -RedirectStandardOutput (Join-Path $work "$($mock.File).out.txt") -RedirectStandardError (Join-Path $work "$($mock.File).err.txt")
    }
    if (-not (Wait-Until { try { Invoke-RestMethod 'http://127.0.0.1:8787/control/state' -TimeoutSec 2 | Out-Null; $true } catch { $false } } 15)) { throw 'The Todoist mock did not start.' }
    [Gif]::SaveCredential($tokenEntry, 'test-token')
    foreach ($dir in $mockDirs) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }

    Step 'putting up the backdrop'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($backdropScript.Replace('__PARENT__', "$PID")))
    $script:backdrop = Start-Process -FilePath (Get-Process -Id $PID).Path -PassThru -WindowStyle Hidden `
        -ArgumentList '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded
    if (-not (Wait-Until { [Gif]::Find($script:backdrop.Id, 'Tickpane GIF backdrop') -ne [IntPtr]::Zero } 30)) { throw 'The backdrop did not show.' }

    Step 'starting a debug copy against the mocks, unpinned so that it can sit on the backdrop'
    $start = [System.Diagnostics.ProcessStartInfo]::new('cmd.exe')
    $start.Arguments = "/c `"`"$exe`" > `"$(Join-Path $work 'copy.out.txt')`" 2> `"$(Join-Path $work 'copy.err.txt')`"`""
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($mock in $mocks) { $start.Environment[$mock.Env] = "http://127.0.0.1:$($mock.Port)" }
    $start.Environment['TICKPANE_PIN'] = 'off'
    $start.Environment['TICKPANE_PLAIN_TOASTS'] = '1'
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=$CdpPort"
    [void][System.Diagnostics.Process]::Start($start)
    if (-not (Wait-Until { (Copies).Count -gt 0 } 20)) { throw 'The debug copy did not start.' }
    $script:copy = (Copies)[0]
    $ready = Wait-Until { try { (Page @("eval:typeof window.__TAURI_INTERNALS__?.invoke")) -match 'function' } catch { $false } } 40
    if (-not $ready) { throw "The copy's page did not load." }
    # The page can be up before the backend answers; ask until it does.
    $script:uiText = ''
    $answered = Wait-Until {
        $script:uiText = (Page @("eval:window.__TAURI_INTERNALS__.invoke('get_ui_state').then((s) => JSON.stringify(s), (e) => 'ERR ' + JSON.stringify(e))")) -join "`n"
        $script:uiText -notmatch 'ERR '
    } 30
    if (-not $answered) {
        $targets = (Invoke-RestMethod "http://127.0.0.1:$CdpPort/json/list" | ForEach-Object { "$($_.type) $($_.url)" }) -join '; '
        throw "The copy did not answer get_ui_state: $($script:uiText). Pages: $targets"
    }
    $ui = $script:uiText | ConvertFrom-Json
    if ($ui -is [string]) { $ui = $ui | ConvertFrom-Json }
    if (-not $ui.mockApi) { throw 'The copy does not use the mocks; stopping before anything else.' }
    # Hotkeys out of the way of anything the user might press.
    Invoke-Backend 'set_hotkey' "{ action: 'quickAdd', combination: 'Ctrl+Alt+Shift+F17' }"
    Invoke-Backend 'set_hotkey' "{ action: 'peek', combination: 'Ctrl+Alt+Shift+F16' }"
    Invoke-Backend 'set_locked' '{ locked: true }'
    Page @('waitfor:Plan the product launch', 'waitfor:3 done today', 'wait:1500') | Out-Null
    $widget = [Gif]::Find($script:copy.ProcessId, 'Tickpane')
    $tray = [Gif]::FindClass($script:copy.ProcessId, 'tray_icon_app')
    if ($widget -eq [IntPtr]::Zero -or $tray -eq [IntPtr]::Zero) { throw "The copy's widget or tray window was not found." }
    Run-Script $pointerJs | Out-Null

    Record-Clip 'hero' $widget {
        Pointer 'Complete Review the quarterly report'
        Page @('click:Complete Review the quarterly report') | Out-Null
        Start-Sleep -Milliseconds 1600
        Pointer 'Add a task'
        Page @('click:Add a task', 'wait:500') | Out-Null
        Page @('eval:window.__gif.park()') | Out-Null
        Start-Sleep -Milliseconds 400
        Type-Into 'New task' 'Call Ana about the weekend today 6pm #Personal p2'
        Start-Sleep -Milliseconds 500
        Page @('key:Enter') | Out-Null
        Start-Sleep -Milliseconds 2600
    } -tail 600
    Page @('unhover', 'wait:5500') | Out-Null

    # Its project's view, where it comes first.
    Invoke-Backend 'set_view' "{ view: { kind: 'project', projectId: 'launch' } }"
    Page @('waitfor:This week', 'unhover', 'wait:800') | Out-Null
    Record-Clip 'open-task' $widget {
        Pointer 'Open Plan the product launch'
        Page @('hover:Plan the product launch', 'click:Open Plan the product launch', 'waitfor:Open in Todoist') | Out-Null
        Page @('eval:window.__gif.park()') | Out-Null
        Start-Sleep -Milliseconds 2200
        Pointer 'Complete Draft the announcement'
        Page @('click:Complete Draft the announcement') | Out-Null
        Start-Sleep -Milliseconds 1800
    }
    Page @('unhover', 'wait:5500') | Out-Null
    Invoke-Backend 'set_view' "{ view: { kind: 'today' } }"
    Page @('waitfor:Water the plants', 'wait:600') | Out-Null

    # The count has grown by the task ticked in the first clip.
    $doneLabel = ((Page @("eval:[...document.querySelectorAll('button')].map((b) => b.textContent.trim()).find((t) => /^\d+ done today$/.test(t))")) -join '').Trim('"', ' ')
    if ($doneLabel -notmatch 'done today') { throw "The done-today count was not found: $doneLabel" }
    Record-Clip 'done-today' $widget {
        Pointer $doneLabel
        Page @("click:$doneLabel", 'waitfor:Done today') | Out-Null
        Start-Sleep -Milliseconds 1500
        Pointer 'Restore'
        Page @('click:Restore') | Out-Null
        Start-Sleep -Milliseconds 1800
        Pointer 'Back to the tasks'
        Page @('click:Back to the tasks', 'unhover') | Out-Null
        Start-Sleep -Milliseconds 1200
    }

    Record-Clip 'skins' $widget {
        Page @('eval:window.__gif.park()', 'unhover') | Out-Null
        foreach ($skin in 'midnight', 'paper', 'contrast', 'default') {
            Start-Sleep -Milliseconds 1100
            Invoke-Backend 'set_skin' "{ id: 'builtin:$skin' }"
        }
    } -tail 1300

    if ($Only.Count -eq 0 -or $Only -contains 'quick-add') {
        [void][Gif]::PostMessageW($tray, 0x0111, [IntPtr]1002, [IntPtr]::Zero)
        if (-not (Wait-Until { [Gif]::Find($script:copy.ProcessId, 'Tickpane quick add') -ne [IntPtr]::Zero } 10)) { throw 'Quick add did not open.' }
        $popup = [Gif]::Find($script:copy.ProcessId, 'Tickpane quick add')
        Record-Clip 'quick-add' $popup {
            Type-Into 'New task' 'Call the plumber tomorrow 10am #Home p2' 'quick-add'
            Start-Sleep -Milliseconds 500
            Page @('key:Enter', 'waitfor:Added to') 'quick-add' | Out-Null
            Start-Sleep -Milliseconds 1200
        } -lead 500 -tail 200
    }
} catch {
    $failed = $true
    Write-Host "FAILED: $($_.Exception.Message)"
} finally {
    Step 'cleaning up'
    [Gif]::Stop()
    if ((Copies | Where-Object { $_.ExecutablePath -eq $exe }).Count -gt 0) {
        Quit-Copy
        [void](Wait-Until { (Copies | Where-Object { $_.ExecutablePath -eq $exe }).Count -eq 0 } 20)
    }
    if ($script:backdrop -and -not $script:backdrop.HasExited) { Stop-Process -Id $script:backdrop.Id -Force -ErrorAction SilentlyContinue }
    foreach ($proc in $script:mockProcs) { if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue } }
    [Gif]::DeleteCredential($tokenEntry)
    foreach ($dir in $mockDirs) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
    if ($running.Count -gt 0) { Write-Host 'Tickpane was closed for this; start it again from the Start menu.' }
}
if ($failed) { exit 1 }
Write-Host "GIFs in $out"
exit 0
