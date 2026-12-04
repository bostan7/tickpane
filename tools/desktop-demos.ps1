# Records whole-screen demo clips of Tickpane on the real desktop: the widget
# pinned at the right of the main screen, with the wallpaper, icons and taskbar
# as they are, and the real mouse pointer drawn into the frames. A debug build
# talks to the mocks with their demo data, never to an account.
#
#   tools\desktop-demos.ps1 -DryRun                the checks and the plan only
#   tools\desktop-demos.ps1                         all three clips
#   tools\desktop-demos.ps1 -Only desktop-peek      one clip (or a comma list)
#   tools\desktop-demos.ps1 -StandIn calculator     Calculator in place of the browser
#   tools\desktop-demos.ps1 -PreviewStandIn         only a picture of the browser
#                                                   stand-in, as the clips will show it
#   tools\desktop-demos.ps1 -CleanupOnly            undoes what a run that was
#                                                   killed left behind
#
# The clips, 8 to 14 seconds each, with a stand-in app (a browser on Google's
# front page, or Calculator):
#   desktop-under-windows  The desktop with the widget at the right. The
#                          stand-in opens and is moved over part of the widget,
#                          which stays behind it; Win+D clears the windows and
#                          the widget is still there.
#   desktop-quick-add      The stand-in in front, left of the widget, whose
#                          Today list stays in view. Ctrl+Alt+T, a task for
#                          today is typed and Enter pressed; the popup closes
#                          and the task shows in the widget.
#   desktop-peek           The stand-in maximised over everything. Ctrl+Alt+W
#                          brings the widget in front, the pointer goes to a
#                          task's circle and clicks it (the Undo bar shows), Esc
#                          sends the widget back under the stand-in.
#
# Unlike tools\gifs.ps1 it puts up no backdrop and crops nothing: it records the
# whole main screen at 15 frames a second, as it is. It presses real keys
# (SendInput), moves and clicks the real mouse, minimises the other windows on
# the main screen while it runs (and restores them at the end) and opens the
# stand-in. So it runs only when nobody is at the PC: it waits for 8 s without
# keyboard or mouse input before each clip (its own input counts too), gives up
# if that does not come within 90 s, and stops as soon as it sees input that is
# not its own.
#
# The stand-in (-StandIn):
#   browser (the default)  Google Chrome, or Microsoft Edge if there is no
#                          Chrome, as a separate copy with a brand-new throwaway
#                          profile in .tickpane-test\demo-browser-<random>: no
#                          account, sync, bookmarks, history or extensions, and
#                          never your own browser, profile or windows (it closes
#                          only the processes started with that profile folder,
#                          then deletes the folder). It shows Google's front page
#                          in English, fully loaded. Through the browser's own
#                          DevTools port it answers Google's cookie choice with
#                          "Reject all" (never "Accept all"), a sign-in prompt
#                          with "Stay signed out", hides the two lines that name
#                          the PC's country and its languages, and closes any
#                          bubble of the browser; it signs in to nothing.
#   calculator             Calculator, or, if Calculator cannot be placed, a
#                          plain window of its own called "Notes".
# No File Explorer, Notepad, Paint or terminal: nothing that shows a user name,
# an account or files.
#
# -PreviewStandIn starts only the throwaway browser, sets it up as above and
# saves a picture of that one window (PrintWindow, so also while other windows
# cover it) to .tickpane-test\review\standin-preview.png, then closes it and
# deletes its profile. No demo copy, no mock, no key or mouse input; the window
# opens at the back without taking the keyboard, so it can run while you work.
#
# Before it starts it refuses, with a sentence saying why, unless: this is
# PowerShell 7 and ffmpeg and node are on PATH; the build exists and has no test
# identity (the build is asked only when no Tickpane runs); no tickpane.exe runs
# at all (quit yours from its tray menu); Windows' Do not disturb is on (read on
# a best-effort basis: when it cannot be read, a warning; -SkipDndCheck if it is
# on and read wrong); the keyboard and mouse have been idle for 20 s; the mock
# ports and the DevTools port are free; the stand-in can be used (Chrome or
# Edge is installed; or, with -StandIn calculator, Calculator is not open); the
# screen is not locked.
#
# The build is a debug build WITHOUT a test identity: it registers Ctrl+Alt+T
# and Ctrl+Alt+W like the real app, which is why yours must be quit. Build it in
# a target folder of its own, so that src-tauri\target is left alone (Rust on
# PATH, from the checkout):
#   $env:TICKPANE_TEST_IDENTITY='off'
#   $env:CARGO_TARGET_DIR="$PWD\.tickpane-test\desktop-demos-target"
#   npx tauri build --debug --no-bundle
# That exe is the default; -Exe names another one.
#
# The copy gets all six variables: TICKPANE_API_BASE, TICKPANE_NOTION_API_BASE,
# TICKPANE_GOOGLE_API_BASE and TICKPANE_MICROSOFT_API_BASE point at the four
# mocks with their demo data, TICKPANE_UPDATE_BASE at tools\mock-updates.mjs
# (which offers no update) and TICKPANE_MARKDOWN_ROOT at .tickpane-test\vaults.
# Its settings start locked, on Today, with reminders, the morning summary and
# update checks off, so it shows no notification. It is pinned as usual, in its
# first place at the top right of the main screen.
#
# Output
#   docs\gifs\<clip>.gif                         1280 px wide, 15 or 12 fps,
#                                                palette-optimised, aiming at
#                                                5 MB or less; it says what it got
#   %TEMP%\tickpane-desktop-demos\<clip>.mp4      H.264 at the screen's full size
#   %TEMP%\tickpane-desktop-demos\frames\<clip>\  every frame as a PNG, kept until
#                                                someone has looked at them
#   %TEMP%\tickpane-desktop-demos\<clip>.lossless.mkv   the recording itself, to
#                                                make other GIFs from
#
# Afterwards, also after an error or Ctrl+C, it closes the copy, the throwaway
# browser (and deletes its profile folder), Calculator and the Notes window,
# stops the mocks, removes the mock folders and the mock credential entries,
# restores the windows it minimised and says how to start your own Tickpane
# again: from the Start menu (it never starts it). A watchdog process does the
# same if the run (or a preview) itself is killed; -CleanupOnly does it by hand,
# and also closes and deletes any throwaway browser that no run uses. Nothing it
# prints names the user folder or the user name.
#
# -DryRun runs only the checks and prints the plan: it records nothing, starts
# no mock, copy, browser or window and sends no input (it only asks ffmpeg for
# its list of encoders and, when no Tickpane runs, the build for its identity).
# Exits with 1 on a failure or a refusal.
param(
    # The identity-free debug build; default: .tickpane-test\desktop-demos-target\debug\tickpane.exe
    [string]$Exe = '',
    # Only these clips: desktop-under-windows, desktop-quick-add, desktop-peek.
    [string[]]$Only = @(),
    [switch]$DryRun,
    # Undo what a run that was killed left behind (the state is in %TEMP%\tickpane-desktop-demos).
    [switch]$CleanupOnly,
    # For the watchdog: wait for this process to end, then clean up after it if it did not.
    [int]$AfterExitOf = 0,
    # What the quick-add clip types; default "Pick up the parcel today <in two hours> #Home".
    [string]$QuickAddText = '',
    # The widget's text size in percent (80 to 150), as in Settings.
    [ValidateRange(80, 150)][int]$TextSize = 100,
    [int]$GifWidth = 1280,
    [double]$GifLimitMB = 5,
    # The Todoist mock's port; Notion, Google and Microsoft take the next three, the update mock this + 8.
    [int]$PortBase = 8787,
    [int]$CdpPort = 9222,
    # For when Do not disturb is on and the check reads it wrong.
    [switch]$SkipDndCheck,
    # The app in the clips: a throwaway browser on Google's front page, or Calculator.
    [ValidateSet('browser', 'calculator')][string]$StandIn = 'browser',
    # Only a picture of the browser stand-in, to .tickpane-test\review\standin-preview.png.
    [switch]$PreviewStandIn
)

# Before anything that needs PowerShell 7 (the rest is written so that 5.1 can still read it).
if ($PSVersionTable.PSVersion.Major -lt 7) {
    Write-Host "Not started: this needs PowerShell 7 (pwsh), and this is PowerShell $($PSVersionTable.PSVersion). Run: pwsh -NoProfile -File tools\desktop-demos.ps1"
    exit 1
}
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$clipNames = @('desktop-under-windows', 'desktop-quick-add', 'desktop-peek')
$captureFps = 15
$exePath = if ($Exe) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $root '.tickpane-test\desktop-demos-target\debug\tickpane.exe' }
$work = Join-Path ([IO.Path]::GetTempPath()) 'tickpane-desktop-demos'
$framesRoot = Join-Path $work 'frames'
$logs = Join-Path $work 'logs'
$updatesDir = Join-Path $work 'updates'
$runStateFile = Join-Path $work 'state.json'
# A preview keeps its own, so that it never takes the place of a run's.
$previewStateFile = Join-Path $work 'preview-state.json'
$stateFile = if ($PreviewStandIn) { $previewStateFile } else { $runStateFile }
$gifDir = Join-Path $root 'docs\gifs'
# Google's front page in English: without hl=en Google answers in the language of
# the PC's region. Once it shows, the address bar is set back to "google.com".
$browserHome = 'https://www.google.com/?hl=en'
# Where the throwaway browser profiles go (git-ignored), and the preview's picture.
$testDir = Join-Path $root '.tickpane-test'
$previewPicture = Join-Path $testDir 'review\standin-preview.png'
$vaults = Join-Path $root '.tickpane-test\vaults'
$closedAddress = 'http://127.0.0.1:9'
$mocks = @(
    [pscustomobject]@{ Key = 'todoist'; File = 'mock-todoist.mjs'; Env = 'TICKPANE_API_BASE'; Port = $PortBase }
    [pscustomobject]@{ Key = 'notion'; File = 'mock-notion.mjs'; Env = 'TICKPANE_NOTION_API_BASE'; Port = $PortBase + 1 }
    [pscustomobject]@{ Key = 'google'; File = 'mock-google.mjs'; Env = 'TICKPANE_GOOGLE_API_BASE'; Port = $PortBase + 2 }
    [pscustomobject]@{ Key = 'microsoft'; File = 'mock-microsoft.mjs'; Env = 'TICKPANE_MICROSOFT_API_BASE'; Port = $PortBase + 3 }
    [pscustomobject]@{ Key = 'updates'; File = 'mock-updates.mjs'; Env = 'TICKPANE_UPDATE_BASE'; Port = $PortBase + 8 }
)
# A build without a test identity uses the old mock names and folders (src-tauri/src/identity.rs).
$mockEntryPrefix = 'Tickpane (mock API): '
$todoistEntry = 'Tickpane (mock API): Todoist API token'
$knownMockEntries = @('Todoist API token', 'Notion integration token', 'Google OAuth client', 'Google refresh token', 'Microsoft app registration', 'Microsoft refresh token') | ForEach-Object { $mockEntryPrefix + $_ }
$mockFolderSuffix = '\com.bostan7.tickpane\mock'
$defaultMockFolders = @((Join-Path $env:APPDATA 'com.bostan7.tickpane\mock'), (Join-Path $env:LOCALAPPDATA 'com.bostan7.tickpane\mock'))
# From the first to the last try, until one is at most -GifLimitMB.
$gifLadder = @(
    @{ Fps = 15; Colors = 256; Dither = 'bayer:bayer_scale=3' }
    @{ Fps = 12; Colors = 256; Dither = 'bayer:bayer_scale=3' }
    @{ Fps = 12; Colors = 192; Dither = 'bayer:bayer_scale=4' }
    @{ Fps = 12; Colors = 128; Dither = 'bayer:bayer_scale=5' }
    @{ Fps = 12; Colors = 96; Dither = 'none' }
)

# ------------------------------------------------------------------ output

# What is printed never names the user folder or the user name.
$script:private = [System.Collections.Generic.List[string[]]]::new()
foreach ($pair in @(@([IO.Path]::GetTempPath().TrimEnd('\'), '%TEMP%'), @($env:LOCALAPPDATA, '%LOCALAPPDATA%'), @($env:APPDATA, '%APPDATA%'), @($env:USERPROFILE, '%USERPROFILE%'))) {
    if ($pair[0]) { $script:private.Add([string[]]$pair) }
}
function Hide-Private([string]$text) {
    if ([string]::IsNullOrEmpty($text)) { return $text }
    foreach ($pair in $script:private) { $text = $text.Replace($pair[0], $pair[1], [StringComparison]::OrdinalIgnoreCase) }
    $text = [regex]::Replace($text, '(?i)\b[a-z]:\\(users|documents and settings)\\[^\\/:*?"<>|\r\n]+', '%USERPROFILE%')
    if ($env:USERNAME) { $text = [regex]::Replace($text, '(?i)(?<![a-z0-9])' + [regex]::Escape($env:USERNAME) + '(?![a-z0-9])', '<user>') }
    $text
}
function Say([string]$text) { Write-Host (Hide-Private $text) }
function Step([string]$text) { Say "-- $text" }

# ------------------------------------------------------------------ Windows

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// Windows, the keyboard, the mouse and a few facts about the PC, in physical pixels.
public static class Desk {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct MONITORINFO { public int Size; public RECT Monitor; public RECT Work; public uint Flags; }
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint Size; public uint Time; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Sequential)] struct POWER { public byte AC, Battery, Percent, Saver; public uint Life, Full; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct CREDENTIAL {
        public uint Flags; public uint Type; public string TargetName; public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint CredentialBlobSize; public IntPtr CredentialBlob; public uint Persist;
        public uint AttributeCount; public IntPtr Attributes; public string TargetAlias; public string UserName;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)] struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint relation);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attribute, out RECT value, int size);
    [DllImport("dwmapi.dll", EntryPoint = "DwmGetWindowAttribute")] static extern int DwmGetWindowAttributeInt(IntPtr h, int attribute, out int value, int size);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] static extern IntPtr GetWindowLongPtr(IntPtr h, int index);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromPoint(POINT p, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfoW(IntPtr monitor, ref MONITORINFO info);
    [DllImport("shcore.dll")] static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint x, out uint y);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageNameW(IntPtr process, uint flags, StringBuilder name, ref uint size);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("user32.dll")] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern uint MapVirtualKeyW(uint code, uint type);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("kernel32.dll")] static extern uint GetTickCount();
    [DllImport("ntdll.dll")] static extern int NtQueryWnfStateData(ref ulong name, IntPtr type, IntPtr scope, out uint stamp, out int buffer, ref uint size);
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out POWER status);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint ms);
    [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint ms);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref CREDENTIAL c, uint flags);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredDeleteW(string target, uint type, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CreateProcessW(string application, StringBuilder commandLine, IntPtr processAttributes, IntPtr threadAttributes, bool inheritHandles, uint flags, IntPtr environment, string directory, ref STARTUPINFO startup, out PROCESS_INFORMATION info);
    [DllImport("shell32.dll")] static extern IntPtr CommandLineToArgvW([MarshalAs(UnmanagedType.LPWStr)] string line, out int count);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr memory);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);

    // Physical pixels on whichever thread calls, so that windows, the pointer and the screen agree.
    public static void Aware() { SetThreadDpiAwarenessContext((IntPtr)(-4)); }

    // ---- the main screen

    public static RECT Primary(bool workArea) {
        Aware();
        var info = new MONITORINFO { Size = Marshal.SizeOf(typeof(MONITORINFO)) };
        GetMonitorInfoW(MonitorFromPoint(new POINT(), 1), ref info);
        return workArea ? info.Work : info.Monitor;
    }
    public static int PrimaryDpi() {
        Aware();
        uint x, y;
        return GetDpiForMonitor(MonitorFromPoint(new POINT(), 1), 0, out x, out y) == 0 ? (int)x : 96;
    }

    // ---- windows

    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassNameW(h, s, 256); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(512); GetWindowTextW(h, s, 512); return s.ToString(); }
    public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
    public static string ProcessName(uint pid) {
        IntPtr process = OpenProcess(0x1000, false, pid);
        if (process == IntPtr.Zero) return "";
        try {
            var name = new StringBuilder(1024);
            uint size = 1024;
            return QueryFullProcessImageNameW(process, 0, name, ref size) ? Path.GetFileNameWithoutExtension(name.ToString()) : "";
        } finally { CloseHandle(process); }
    }
    public static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttributeInt(h, 14, out v, 4) == 0 && v != 0; }
    public static bool Shown(IntPtr h) { return IsWindowVisible(h) && !IsIconic(h) && !Cloaked(h); }
    // Top-level windows from the front to the back.
    public static List<IntPtr> Order() {
        var list = new List<IntPtr>();
        var h = GetTopWindow(IntPtr.Zero);
        for (int guard = 0; h != IntPtr.Zero && guard < 20000; guard++) { list.Add(h); h = GetWindow(h, 2); }
        return list;
    }
    public static IntPtr FindWindow(uint pid, string title, string notClass, bool shown) {
        foreach (var h in Order()) {
            if (Pid(h) != pid || Title(h) != title) continue;
            if (!string.IsNullOrEmpty(notClass) && Class(h) == notClass) continue;
            if (shown && !Shown(h)) continue;
            return h;
        }
        return IntPtr.Zero;
    }
    // What can be seen of a window, without the invisible borders Windows puts around most.
    public static RECT Bounds(IntPtr h) {
        Aware();
        RECT r;
        if (DwmGetWindowAttribute(h, 9, out r, 16) == 0 && r.R > r.L) return r;
        GetWindowRect(h, out r);
        return r;
    }
    public static RECT Outer(IntPtr h) { Aware(); RECT r; GetWindowRect(h, out r); return r; }
    // Puts what can be seen of a window at this place and size.
    public static bool Place(IntPtr h, int l, int t, int w, int height) {
        Aware();
        RECT outer = Outer(h), seen = Bounds(h);
        int dl = seen.L - outer.L, dt = seen.T - outer.T, dr = outer.R - seen.R, db = outer.B - seen.B;
        return SetWindowPos(h, IntPtr.Zero, l - dl, t - dt, w + dl + dr, height + dt + db, 0x0004 | 0x0010);
    }
    public static void Show(IntPtr h, int how) { ShowWindowAsync(h, how); }
    public static IntPtr Foreground() { return GetForegroundWindow(); }
    // Asks for a window to be in front without any input; true if it is.
    public static bool PlainFront(IntPtr h) { SetForegroundWindow(h); return GetForegroundWindow() == h; }
    // Brings a window to the front although another program has the keyboard, and says what it took.
    public static string Front(IntPtr h) {
        if (GetForegroundWindow() == h) return "was in front already";
        SetForegroundWindow(h);
        if (GetForegroundWindow() == h) return "plain request";
        // Input that does nothing, after which this process counts as the one the user last used.
        var nothing = new INPUT { type = 0 };
        Send(new[] { nothing });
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
    // The top-level window under a point of the screen.
    public static IntPtr RootAt(int x, int y) { Aware(); return GetAncestor(WindowFromPoint(new POINT { X = x, Y = y }), 2); }
    public static POINT ClientOrigin(IntPtr h) { Aware(); var p = new POINT(); ClientToScreen(h, ref p); return p; }
    public static void Close(IntPtr h) { PostMessageW(h, 0x0010, IntPtr.Zero, IntPtr.Zero); }
    // To the back of the other windows, without activating it.
    public static void ToBack(IntPtr h) { SetWindowPos(h, (IntPtr)1, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); }
    // The top-level windows of a process that are shown (minimised ones too).
    public static List<IntPtr> ShownOf(uint pid) {
        var list = new List<IntPtr>();
        foreach (var h in Order()) if (Pid(h) == pid && IsWindowVisible(h)) list.Add(h);
        return list;
    }
    // A process's first shown top-level window of this class that has a title.
    public static IntPtr Titled(uint pid, string cls) {
        foreach (var h in Order()) if (Pid(h) == pid && IsWindowVisible(h) && Class(h) == cls && Title(h).Length > 0) return h;
        return IntPtr.Zero;
    }
    // The window as it draws itself, also where other windows cover it (PW_RENDERFULLCONTENT).
    public static bool Print(IntPtr h, IntPtr dc) { Aware(); return PrintWindow(h, dc, 2); }

    // ---- processes

    // Starts a program that inherits no handle of this process, asking for its first window
    // not to be activated (SW_SHOWNOACTIVATE); its process id.
    public static int Launch(string exe, string arguments, string directory) {
        var startup = new STARTUPINFO { cb = Marshal.SizeOf(typeof(STARTUPINFO)), dwFlags = 1, wShowWindow = 4 };
        var line = new StringBuilder("\"" + exe + "\" " + arguments);
        PROCESS_INFORMATION info;
        if (!CreateProcessW(exe, line, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, directory, ref startup, out info))
            throw new Exception("it could not be started (error " + Marshal.GetLastWin32Error() + ")");
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
        return info.dwProcessId;
    }
    // A command line split into its arguments the way programs split their own.
    public static string[] Arguments(string line) {
        int count;
        IntPtr list = CommandLineToArgvW(line ?? "", out count);
        if (list == IntPtr.Zero) return new string[0];
        try {
            var result = new string[count];
            for (int i = 0; i < count; i++) result[i] = Marshal.PtrToStringUni(Marshal.ReadIntPtr(list, i * IntPtr.Size));
            return result;
        } finally { LocalFree(list); }
    }

    static readonly string[] CalculatorNames = { "CalculatorApp", "Calculator" };
    static bool IsCalculator(uint pid) {
        string name = ProcessName(pid);
        foreach (var each in CalculatorNames) if (string.Equals(name, each, StringComparison.OrdinalIgnoreCase)) return true;
        return false;
    }
    // Calculator's frame window: the frame Windows puts around the app, or the app's own window.
    public static IntPtr Calculator() {
        foreach (var h in Order()) {
            if (!IsWindowVisible(h)) continue;
            if (Class(h) == "ApplicationFrameWindow") {
                for (IntPtr c = FindWindowExW(h, IntPtr.Zero, null, null); c != IntPtr.Zero; c = FindWindowExW(h, c, null, null))
                    if (IsCalculator(Pid(c))) return h;
            } else if (((long)GetWindowLongPtr(h, -16) & 0x00C00000L) == 0x00C00000L && IsCalculator(Pid(h))) {
                return h;
            }
        }
        return IntPtr.Zero;
    }

    static readonly string[] ShellClasses = { "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd" };
    static bool Kept(IntPtr h, uint[] keepPids, IntPtr[] keep) {
        if (keep != null && Array.IndexOf(keep, h) >= 0) return true;
        if (keepPids != null && Array.IndexOf(keepPids, Pid(h)) >= 0) return true;
        return Array.IndexOf(ShellClasses, Class(h)) >= 0;
    }
    static bool OnPrimary(IntPtr h) {
        RECT s = Primary(false), r = Bounds(h);
        return r.R > s.L && r.L < s.R && r.B > s.T && r.T < s.B && r.R - r.L >= 40 && r.B - r.T >= 40;
    }
    // Ordinary windows of other programs on the main screen: shown, with a minimise button, not tool windows.
    public static List<IntPtr> Others(uint[] keepPids, IntPtr[] keep) {
        Aware();
        var list = new List<IntPtr>();
        foreach (var h in Order()) {
            if (!Shown(h) || Kept(h, keepPids, keep)) continue;
            long style = (long)GetWindowLongPtr(h, -16), extended = (long)GetWindowLongPtr(h, -20);
            if ((style & 0x00020000L) == 0 || (extended & 0x80L) != 0) continue;
            if (OnPrimary(h)) list.Add(h);
        }
        return list;
    }
    // Shown windows on the main screen that cannot be minimised and look like real ones (a caption
    // or a taskbar button, not click-through), described without their titles.
    public static List<string> Leftovers(uint[] keepPids, IntPtr[] keep) {
        Aware();
        var list = new List<string>();
        foreach (var h in Order()) {
            if (!Shown(h) || Kept(h, keepPids, keep)) continue;
            long style = (long)GetWindowLongPtr(h, -16), extended = (long)GetWindowLongPtr(h, -20);
            bool minimisable = (style & 0x00020000L) != 0 && (extended & 0x80L) == 0;
            bool real = (style & 0x00C00000L) == 0x00C00000L || (extended & 0x40000L) != 0;
            if (minimisable || !real || (extended & 0x20L) != 0 || !OnPrimary(h)) continue;
            string process = ProcessName(Pid(h));
            if (string.Equals(process, "explorer", StringComparison.OrdinalIgnoreCase)) continue;
            list.Add(Describe(h));
        }
        return list;
    }
    public static string Describe(IntPtr h) { return ProcessName(Pid(h)) + " (" + Class(h) + ")"; }
    public static int Minimise(IntPtr[] windows) {
        int n = 0;
        if (windows == null) return 0;
        foreach (var h in windows) if (IsWindow(h) && !IsIconic(h)) { ShowWindowAsync(h, 7); n++; }
        return n;
    }
    // Back as they were, the one that was in front last.
    public static int RestoreAll(long[] handles) {
        int n = 0;
        if (handles == null) return 0;
        for (int i = handles.Length - 1; i >= 0; i--) {
            var h = new IntPtr(handles[i]);
            if (IsWindow(h) && IsIconic(h)) { ShowWindowAsync(h, 9); n++; Thread.Sleep(60); }
        }
        return n;
    }

    // ---- the keyboard and the mouse

    // When this process last sent input, and where it last put the pointer.
    static uint lastOwn;
    static POINT lastPointer;
    static bool pointerSet;
    static readonly Random Chance = new Random();

    static void Send(INPUT[] inputs) {
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
        lastOwn = GetTickCount();
    }
    // The Windows keys, the arrows and the keys above them are extended keys. Sent
    // without saying so, a Windows key can stay down after Explorer acted on it.
    static bool Extended(ushort vk) { return vk == 0x5B || vk == 0x5C || (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E || vk == 0xA3 || vk == 0xA5; }
    public static void Key(ushort vk, bool up) {
        var i = new INPUT { type = 1 };
        i.u.ki = new KEYBDINPUT { wVk = vk, wScan = (ushort)MapVirtualKeyW(vk, 0), dwFlags = (up ? 2u : 0u) | (Extended(vk) ? 1u : 0u) };
        Send(new[] { i });
    }
    // Presses the keys in order and lets them go in reverse, as fingers do.
    public static void Chord(ushort[] keys, int gapMs) {
        int pressed = 0;
        try {
            foreach (var k in keys) { Key(k, false); pressed++; Thread.Sleep(Math.Max(15, gapMs)); }
        } finally {
            for (int i = pressed - 1; i >= 0; i--) { Key(keys[i], true); if (i > 0) Thread.Sleep(Math.Max(10, gapMs / 2)); }
        }
    }
    // One character, whatever the keyboard layout.
    public static void Char(char c, int holdMs) {
        var down = new INPUT { type = 1 };
        down.u.ki = new KEYBDINPUT { wScan = c, dwFlags = 4 };
        var up = new INPUT { type = 1 };
        up.u.ki = new KEYBDINPUT { wScan = c, dwFlags = 4 | 2 };
        Send(new[] { down });
        Thread.Sleep(holdMs);
        Send(new[] { up });
    }
    public static void Button(bool up) {
        var i = new INPUT { type = 0 };
        i.u.mi = new MOUSEINPUT { dwFlags = up ? 4u : 2u };
        Send(new[] { i });
    }
    public static void Click(int holdMs) { Button(false); Thread.Sleep(holdMs); Button(true); }
    // The pointer to a point, and a move of nothing after it, so that hover follows at once.
    public static void Point(int x, int y) {
        Aware();
        SetCursorPos(x, y);
        var i = new INPUT { type = 0 };
        i.u.mi = new MOUSEINPUT { dwFlags = 1 };
        Send(new[] { i });
        lastPointer = new POINT { X = x, Y = y };
        pointerSet = true;
    }
    static double Ease(double t) { return t < 0.5 ? 4 * t * t * t : 1 - Math.Pow(-2 * t + 2, 3) / 2; }
    // The pointer to (x, y) along a slight curve, faster in the middle, as a hand moves it.
    public static void Glide(int x, int y, int ms) {
        Aware();
        POINT from;
        GetCursorPos(out from);
        double dx = x - from.X, dy = y - from.Y, length = Math.Sqrt(dx * dx + dy * dy);
        if (length < 2) { Point(x, y); return; }
        double bend = Math.Min(60.0, length * 0.07) * (Chance.NextDouble() < 0.5 ? -1 : 1);
        double nx = -dy / length, ny = dx / length;
        var clock = Stopwatch.StartNew();
        while (true) {
            double t = Math.Min(1.0, clock.ElapsedMilliseconds / (double)Math.Max(1, ms));
            double e = Ease(t), arc = Math.Sin(Math.PI * e) * bend;
            Point((int)Math.Round(from.X + dx * e + nx * arc), (int)Math.Round(from.Y + dy * e + ny * arc));
            if (t >= 1.0) break;
            Thread.Sleep(8);
        }
        Point(x, y);
    }
    // Moves a window so that what can be seen of it has its top left corner at (toL, toT),
    // with the pointer held at the same spot on it: what a drag by the title bar looks like.
    public static void Carry(IntPtr h, int toL, int toT, int ms) {
        Aware();
        RECT outer = Outer(h), seen = Bounds(h);
        int dl = seen.L - outer.L, dt = seen.T - outer.T;
        POINT p;
        GetCursorPos(out p);
        int gx = p.X - seen.L, gy = p.Y - seen.T, fromL = seen.L, fromT = seen.T;
        var clock = Stopwatch.StartNew();
        while (true) {
            double t = Math.Min(1.0, clock.ElapsedMilliseconds / (double)Math.Max(1, ms));
            double e = (1 - Math.Cos(Math.PI * t)) / 2;
            int l = (int)Math.Round(fromL + (toL - fromL) * e), top = (int)Math.Round(fromT + (toT - fromT) * e);
            SetWindowPos(h, IntPtr.Zero, l - dl, top - dt, 0, 0, 0x0001 | 0x0004 | 0x0010);
            Point(l + gx, top + gy);
            if (t >= 1.0) break;
            Thread.Sleep(8);
        }
    }
    public static uint IdleMs() {
        var info = new LASTINPUTINFO { Size = (uint)Marshal.SizeOf(typeof(LASTINPUTINFO)) };
        GetLastInputInfo(ref info);
        return GetTickCount() - info.Time;
    }
    // From now on, input other than this process's own counts as someone at the PC.
    public static void MarkOwn() { lastOwn = GetTickCount(); }
    // Why it looks as if someone used the PC since this process's own last input, or null.
    public static string Foreign(int slackMs, int slackPx) {
        Aware();
        var info = new LASTINPUTINFO { Size = (uint)Marshal.SizeOf(typeof(LASTINPUTINFO)) };
        GetLastInputInfo(ref info);
        if (unchecked((int)(info.Time - lastOwn)) > slackMs) return "the keyboard or the mouse was used";
        if (pointerSet) {
            POINT p;
            GetCursorPos(out p);
            if (Math.Abs(p.X - lastPointer.X) > slackPx || Math.Abs(p.Y - lastPointer.Y) > slackPx) return "the mouse was moved";
        }
        return null;
    }
    // Lets go of every modifier key and the left button that Windows still counts as down.
    public static string ReleaseStuck() {
        var released = new List<string>();
        foreach (int vk in new[] { 0x5B, 0x5C, 0x11, 0x12, 0x10, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5 }) {
            if ((GetAsyncKeyState(vk) & 0x8000) != 0) { Key((ushort)vk, true); released.Add("0x" + vk.ToString("X2")); }
        }
        if ((GetAsyncKeyState(0x01) & 0x8000) != 0) { Button(true); released.Add("the left button"); }
        return string.Join(", ", released);
    }

    // ---- facts

    // Windows' Do not disturb (quiet hours): 0 off, 1 priority only, 2 alarms only; -1 when it cannot be read.
    public static int QuietHours() {
        try {
            ulong name = 0x0D83063EA3BF1C75UL;
            uint stamp, size = 4;
            int value = 0;
            return NtQueryWnfStateData(ref name, IntPtr.Zero, IntPtr.Zero, out stamp, out value, ref size) == 0 ? value : -1;
        } catch { return -1; }
    }
    public static bool EnergySaver() { POWER p; return GetSystemPowerStatus(out p) && p.Saver == 1; }
    // False when the screen is locked or another desktop has the input.
    public static bool InputDesktop() {
        IntPtr d = OpenInputDesktop(0, false, 0x0001);
        if (d == IntPtr.Zero) return false;
        CloseDesktop(d);
        return true;
    }

    // ---- Credential Manager (only the mock entries)

    public static void SaveCredential(string target, string user, string secret) {
        byte[] bytes = Encoding.UTF8.GetBytes(secret);
        IntPtr blob = Marshal.AllocHGlobal(bytes.Length);
        try {
            Marshal.Copy(bytes, 0, blob, bytes.Length);
            var c = new CREDENTIAL { Type = 1, TargetName = target, UserName = user, CredentialBlobSize = (uint)bytes.Length, CredentialBlob = blob, Persist = 2 };
            if (!CredWriteW(ref c, 0)) throw new Exception("Credential Manager refused the entry (error " + Marshal.GetLastWin32Error() + ")");
        } finally { Marshal.FreeHGlobal(blob); }
    }
    // True if it was there and is gone.
    public static bool DeleteCredential(string target) {
        if (CredDeleteW(target, 1, 0)) return true;
        int code = Marshal.GetLastWin32Error();
        if (code == 1168) return false;
        throw new Exception("Credential Manager did not delete the entry (error " + code + ")");
    }
}

// Frames of a part of the screen, with the mouse pointer drawn in, piped as raw
// BGR0 to ffmpeg. Each frame is numbered by when it was due: a frame that could
// not be taken in time repeats the one before rather than speeding time up.
public static class Rec {
    [StructLayout(LayoutKind.Sequential)] struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct CURSORINFO { public int Size; public int Flags; public IntPtr Cursor; public POINT Position; }
    [StructLayout(LayoutKind.Sequential)] struct ICONINFO { public int IsIcon; public int HotX; public int HotY; public IntPtr Mask; public IntPtr Color; }
    [StructLayout(LayoutKind.Sequential)] struct BITMAP { public int Type; public int Width; public int Height; public int WidthBytes; public ushort Planes; public ushort BitsPixel; public IntPtr Bits; }
    [StructLayout(LayoutKind.Sequential)] struct BITMAPINFOHEADER { public int Size; public int Width; public int Height; public short Planes; public short BitCount; public int Compression; public int SizeImage; public int XPelsPerMeter; public int YPelsPerMeter; public int ClrUsed; public int ClrImportant; }

    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateDIBSection(IntPtr dc, ref BITMAPINFOHEADER header, uint usage, out IntPtr bits, IntPtr section, uint offset);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dest, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool GdiFlush();
    [DllImport("gdi32.dll", EntryPoint = "GetObjectW")] static extern int GetObject(IntPtr obj, int size, ref BITMAP bitmap);
    [DllImport("user32.dll")] static extern bool GetCursorInfo(ref CURSORINFO info);
    [DllImport("user32.dll")] static extern bool GetIconInfo(IntPtr icon, out ICONINFO info);
    [DllImport("user32.dll")] static extern bool DrawIconEx(IntPtr dc, int x, int y, IntPtr icon, int w, int h, uint step, IntPtr brush, uint flags);
    [DllImport("user32.dll")] static extern int GetSystemMetricsForDpi(int index, uint dpi);

    static Thread capture, writer;
    static volatile bool stopping;
    static bool captureDone;
    static readonly object gate = new object();
    static Queue<KeyValuePair<int, byte[]>> queue;
    static Stack<byte[]> pool;
    static int allocated, maxBuffers;
    static Stream sink;
    static int left, top, width, height, fps;
    static uint dpi;
    static Dictionary<IntPtr, int[]> pointers;

    // Frames taken from the screen, frames written to ffmpeg, and of those the ones repeated for a frame not taken in time.
    public static int Captured, Written, Repeated;
    public static string Error;
    public static string PointerNote;

    public static void Start(int l, int t, int w, int h, int framesPerSecond, uint monitorDpi, Stream output, int buffers) {
        left = l; top = t; width = w; height = h; fps = framesPerSecond; dpi = monitorDpi; sink = output;
        maxBuffers = Math.Max(3, buffers);
        stopping = false; captureDone = false;
        Captured = 0; Written = 0; Repeated = 0; Error = null; PointerNote = null;
        queue = new Queue<KeyValuePair<int, byte[]>>();
        pool = new Stack<byte[]>();
        allocated = 0;
        pointers = new Dictionary<IntPtr, int[]>();
        writer = new Thread(Write);
        writer.IsBackground = true;
        writer.Start();
        capture = new Thread(Capture);
        capture.IsBackground = true;
        capture.Priority = ThreadPriority.AboveNormal;
        capture.Start();
    }

    public static void Stop() {
        stopping = true;
        if (capture != null) capture.Join();
        if (writer != null && !writer.Join(300000)) {
            if (Error == null) Error = "ffmpeg stopped taking frames";
            try { sink.Dispose(); } catch { }
            writer.Join(10000);
        }
        capture = null;
        writer = null;
    }

    static void Capture() {
        SetThreadDpiAwarenessContext((IntPtr)(-4));
        IntPtr screen = GetDC(IntPtr.Zero);
        IntPtr memory = CreateCompatibleDC(screen);
        var header = new BITMAPINFOHEADER { Size = 40, Width = width, Height = -height, Planes = 1, BitCount = 32 };
        IntPtr bits;
        IntPtr bitmap = CreateDIBSection(screen, ref header, 0, out bits, IntPtr.Zero, 0);
        IntPtr old = bitmap != IntPtr.Zero ? SelectObject(memory, bitmap) : IntPtr.Zero;
        try {
            if (bitmap == IntPtr.Zero) throw new Exception("no picture the size of the screen could be made");
            var clock = Stopwatch.StartNew();
            int next = 0, length = width * height * 4;
            while (!stopping) {
                long due = (long)next * 1000 / fps;
                long wait = due - clock.ElapsedMilliseconds;
                if (wait > 0) Thread.Sleep((int)wait);
                if (stopping) break;
                int slot = (int)(clock.ElapsedMilliseconds * fps / 1000);
                if (slot < next) slot = next;
                BitBlt(memory, 0, 0, width, height, screen, left, top, 0x00CC0020);
                DrawPointer(memory);
                GdiFlush();
                byte[] frame = Take(length);
                if (frame != null) {
                    Marshal.Copy(bits, frame, 0, length);
                    lock (gate) { queue.Enqueue(new KeyValuePair<int, byte[]>(slot, frame)); Monitor.PulseAll(gate); }
                    Captured++;
                }
                next = slot + 1;
            }
        } catch (Exception e) {
            if (Error == null) Error = "taking the screen: " + e.Message;
        } finally {
            if (old != IntPtr.Zero) SelectObject(memory, old);
            if (bitmap != IntPtr.Zero) DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(IntPtr.Zero, screen);
            lock (gate) { captureDone = true; Monitor.PulseAll(gate); }
        }
    }

    // A free frame buffer, a new one while there are fewer than maxBuffers, or null: the frame is not taken.
    static byte[] Take(int length) {
        lock (gate) {
            if (pool.Count > 0) return pool.Pop();
            if (allocated < maxBuffers) { allocated++; return new byte[length]; }
            return null;
        }
    }

    static void Write() {
        byte[] last = null;
        int lastSlot = -1;
        try {
            while (true) {
                KeyValuePair<int, byte[]> item;
                lock (gate) {
                    while (queue.Count == 0 && !captureDone) Monitor.Wait(gate);
                    if (queue.Count == 0) break;
                    item = queue.Dequeue();
                }
                if (Error == null) {
                    try {
                        for (int k = lastSlot + 1; k < item.Key; k++) {
                            byte[] again = last ?? item.Value;
                            sink.Write(again, 0, again.Length);
                            Repeated++;
                            Written++;
                        }
                        sink.Write(item.Value, 0, item.Value.Length);
                        Written++;
                    } catch (Exception e) {
                        if (Error == null) Error = "handing frames to ffmpeg: " + e.Message;
                    }
                }
                lastSlot = item.Key;
                if (last != null) lock (gate) { pool.Push(last); }
                last = item.Value;
            }
        } finally {
            try { sink.Flush(); } catch { }
            try { sink.Dispose(); } catch { }
        }
    }

    // The pointer as Windows draws it, at its hot spot. A pointer whose picture is
    // smaller than the size Windows gives pointers on this screen is drawn at that size.
    static void DrawPointer(IntPtr dc) {
        var info = new CURSORINFO { Size = Marshal.SizeOf(typeof(CURSORINFO)) };
        if (!GetCursorInfo(ref info) || (info.Flags & 1) == 0 || info.Cursor == IntPtr.Zero) return;
        int[] p;
        if (!pointers.TryGetValue(info.Cursor, out p)) { p = Measure(info.Cursor); pointers[info.Cursor] = p; }
        if (p == null) return;
        DrawIconEx(dc, info.Position.X - left - p[0], info.Position.Y - top - p[1], info.Cursor, p[2], p[3], 0, IntPtr.Zero, 3);
    }

    static int[] Measure(IntPtr cursor) {
        ICONINFO ii;
        if (!GetIconInfo(cursor, out ii)) return null;
        try {
            var bm = new BITMAP();
            bool color = ii.Color != IntPtr.Zero;
            if (GetObject(color ? ii.Color : ii.Mask, Marshal.SizeOf(typeof(BITMAP)), ref bm) == 0) return null;
            int w = bm.Width, h = color ? bm.Height : bm.Height / 2;
            int want = GetSystemMetricsForDpi(13, dpi);
            double scale = (w > 0 && want > w) ? (double)want / w : 1.0;
            var sized = new[] { (int)Math.Round(ii.HotX * scale), (int)Math.Round(ii.HotY * scale), (int)Math.Round(w * scale), (int)Math.Round(h * scale) };
            if (PointerNote == null) PointerNote = w + "x" + h + (scale != 1.0 ? ", drawn at " + sized[2] + "x" + sized[3] : "");
            return sized;
        } finally {
            if (ii.Mask != IntPtr.Zero) DeleteObject(ii.Mask);
            if (ii.Color != IntPtr.Zero) DeleteObject(ii.Color);
        }
    }
}
'@

# ------------------------------------------------------------------ helpers

# The block runs inside these functions and sees their variables before the
# caller's, so they have names no caller uses.
function Wait-Until([scriptblock]$waitTest, [double]$waitSeconds = 20) {
    $waitEnd = (Get-Date).AddSeconds($waitSeconds)
    while ((Get-Date) -lt $waitEnd) {
        if (& $waitTest) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return [bool](& $waitTest)
}

function Assert-Calm([string]$calmWhere) {
    $why = [Desk]::Foreign(900, 4)
    if ($why) { throw "Stopped during ${calmWhere}: $why, so someone seems to be at the PC." }
}

# A pause that ends the run if someone else uses the keyboard or the mouse.
function Pause-Calm([int]$pauseMs, [string]$pauseWhere = 'a pause') {
    $pauseClock = [Diagnostics.Stopwatch]::StartNew()
    while ($pauseClock.ElapsedMilliseconds -lt $pauseMs) {
        Assert-Calm $pauseWhere
        $pauseLeft = $pauseMs - $pauseClock.ElapsedMilliseconds
        Start-Sleep -Milliseconds ([int][Math]::Max(1, [Math]::Min(40, $pauseLeft)))
    }
}

function Wait-Calm([scriptblock]$calmTest, [double]$calmSeconds, [string]$calmWhere) {
    $calmClock = [Diagnostics.Stopwatch]::StartNew()
    while ($calmClock.Elapsed.TotalSeconds -lt $calmSeconds) {
        if (& $calmTest) { return $true }
        Assert-Calm $calmWhere
        Start-Sleep -Milliseconds 40
    }
    return [bool](& $calmTest)
}

# Until nobody has touched the keyboard or the mouse for that long; gives up after -within seconds.
function Wait-Idle([int]$idleSeconds, [int]$idleWithin, [string]$idleWhat) {
    $idleClock = [Diagnostics.Stopwatch]::StartNew()
    while ([Desk]::IdleMs() -lt $idleSeconds * 1000) {
        if ($idleClock.Elapsed.TotalSeconds -ge $idleWithin) {
            throw "Not recorded, ${idleWhat}: the keyboard or the mouse was in use for $idleWithin s, so someone seems to be at the PC."
        }
        Start-Sleep -Milliseconds 250
    }
}

function Assert-Keyboard([IntPtr]$keyboardWindow, [string]$keyboardWhat) {
    if ([Desk]::Foreground() -ne $keyboardWindow) { throw "Stopped before ${keyboardWhat}: the keyboard is not with the window it should be, so nothing more is pressed." }
}

# One step of tools/cdp.mjs or more, in a page of the copy. The page is not
# told that it has the keyboard (CDP_FOCUS=off): the real keyboard decides.
function Page([string[]]$steps, [string]$page = 'widget') {
    $env:CDP_PAGE = $page
    $env:CDP_FOCUS = 'off'
    try {
        $output = & node (Join-Path $PSScriptRoot 'cdp.mjs') @steps 2>&1
        if ($LASTEXITCODE -ne 0) { throw "The $page page did not do `"$($steps -join '", "')`": $(Hide-Private ($output -join ' '))" }
        $output
    } finally {
        Remove-Item Env:\CDP_PAGE, Env:\CDP_FOCUS -ErrorAction SilentlyContinue
    }
}

# Script for a page, sent as base64 so that no quoting gets in the way.
function Run-Script([string]$js, [string]$page = 'widget') {
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($js))
    Page @("eval:(0, eval)(new TextDecoder().decode(Uint8Array.from(atob('$b64'), (c) => c.charCodeAt(0))))") $page
}

function Get-Ui {
    $text = (Page @("eval:window.__TAURI_INTERNALS__.invoke('get_ui_state').then((s) => JSON.stringify(s), (e) => 'ERR ' + JSON.stringify(e))")) -join "`n"
    if ($text -match 'ERR ') { return $null }
    $ui = $text | ConvertFrom-Json
    if ($ui -is [string]) { $ui = $ui | ConvertFrom-Json }
    $ui
}

function Get-Copies { @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'") }
function Get-MyCopies([string]$path) {
    @(Get-Copies | Where-Object { $_.ExecutablePath -and [string]::Equals($_.ExecutablePath, $path, [StringComparison]::OrdinalIgnoreCase) })
}

# The same process as the one noted, not another that got its number since.
function Test-SameProcess($procId, $startedTicks) {
    if (-not $procId) { return $false }
    $p = Get-Process -Id ([int]$procId) -ErrorAction SilentlyContinue
    if (-not $p) { return $false }
    try { return ($p.StartTime.ToUniversalTime().Ticks -eq [int64]$startedTicks) } catch { return $false }
}
function Get-StartTicks([System.Diagnostics.Process]$p) { try { $p.StartTime.ToUniversalTime().Ticks } catch { 0 } }

function Test-PortFree([int]$port) {
    $taken = [System.Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() | Where-Object { $_.Port -eq $port }
    return -not $taken
}

# The test identity baked into a debug build (see tools\rig.ps1), asked the way
# tools\gifs.ps1 asks it: a build that does not know "--test-identity" is never
# run with it (an old build would start a full copy); one that does is run with
# closed mock addresses and stopped after 10 s. Only called when no Tickpane runs.
function Get-ExeTestIdentity([string]$path) {
    $text = [System.Text.Encoding]::Latin1.GetString([System.IO.File]::ReadAllBytes($path))
    if (-not $text.Contains('--test-identity', [StringComparison]::Ordinal)) { return 'old' }
    $psi = [System.Diagnostics.ProcessStartInfo]::new($path)
    $psi.ArgumentList.Add('--test-identity')
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    foreach ($m in $mocks) { $psi.Environment[$m.Env] = $closedAddress }
    $probe = [System.Diagnostics.Process]::Start($psi)
    $probeOut = $probe.StandardOutput.ReadToEndAsync()
    [void]$probe.StandardError.ReadToEndAsync()
    if (-not $probe.WaitForExit(10000)) { try { $probe.Kill($true) } catch {}; return $null }
    $line = ($probeOut.GetAwaiter().GetResult() -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 1)
    try { return ($line | ConvertFrom-Json) } catch { return $null }
}

function Test-CalculatorInstalled {
    try {
        $shell = New-Object -ComObject Shell.Application
        $apps = $shell.NameSpace('shell:AppsFolder')
        if (-not $apps) { return $null }
        return [bool]$apps.ParseName('Microsoft.WindowsCalculator_8wekyb3d8bbwe!App')
    } catch { return $null }
}

function Get-FfmpegEncoders([string]$ffmpeg) {
    $lines = & $ffmpeg -hide_banner -encoders 2>$null
    @($lines | ForEach-Object { if ($_ -match '^\s*V\S*\s+(\S+)') { $Matches[1] } })
}

function Invoke-Ffmpeg([string[]]$arguments, [string]$what) {
    $output = & $script:ffmpeg -hide_banner -loglevel error -nostats -y @arguments 2>&1
    if ($LASTEXITCODE -ne 0) { throw "ffmpeg could not make ${what}: $(Hide-Private ((@($output) | Select-Object -Last 6) -join ' '))" }
}

# ------------------------------------------------------------------ the stand-in and the throwaway browser

$script:screen = [Desk]::Primary($false)
$script:area = [Desk]::Primary($true)
$script:dpi = [Desk]::PrimaryDpi()
$script:screenW = $script:screen.R - $script:screen.L
$script:screenH = $script:screen.B - $script:screen.T

# The stand-in's size: Calculator's (and the Notes window's), or a browser window
# big enough to be plainly one that still leaves most of the desktop in view. At
# 660 px (in Windows' 96 dpi units) Google's front page fits without a scroll bar.
function Get-StandSize([string]$kind = 'calculator') {
    $s = $script:dpi / 96.0
    if ($kind -eq 'browser') {
        return @{ W = [Math]::Min([int][Math]::Round(860 * $s), [int]($script:screenW * 0.5)); H = [Math]::Min([int][Math]::Round(660 * $s), [int](($script:area.B - $script:area.T) * 0.74)) }
    }
    @{ W = [int][Math]::Round(340 * $s); H = [int][Math]::Round(540 * $s) }
}

function Set-StandNormal([IntPtr]$h) {
    if ([Desk]::IsIconic($h)) { [Desk]::Show($h, 9); [void](Wait-Until { -not [Desk]::IsIconic($h) } 5) }
    if ([Desk]::IsZoomed($h)) { [Desk]::Show($h, 9); [void](Wait-Until { -not [Desk]::IsZoomed($h) } 5) }
    Start-Sleep -Milliseconds 300
}

# True when what can be seen of the window ended up within a few pixels of the spot.
function Move-Stand([IntPtr]$h, $spot) {
    [void][Desk]::Place($h, $spot.L, $spot.T, $spot.W, $spot.H)
    Start-Sleep -Milliseconds 400
    $b = [Desk]::Bounds($h)
    ([Math]::Abs($b.L - $spot.L) -le 24) -and ([Math]::Abs($b.T - $spot.T) -le 24)
}

# Google Chrome, else Microsoft Edge: from App Paths (the machine's, then the
# user's), then the usual folders. Only the file is looked at here.
function Find-Browser {
    $programs = @(@($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramW6432) | Where-Object { $_ } | Select-Object -Unique)
    $kinds = @(
        @{ Name = 'Google Chrome'; Short = 'Chrome'; File = 'chrome.exe'; Folders = @(@($programs | ForEach-Object { Join-Path $_ 'Google\Chrome\Application' }) + @($env:LOCALAPPDATA | Where-Object { $_ } | ForEach-Object { Join-Path $_ 'Google\Chrome\Application' })) }
        @{ Name = 'Microsoft Edge'; Short = 'Edge'; File = 'msedge.exe'; Folders = @($programs | ForEach-Object { Join-Path $_ 'Microsoft\Edge\Application' }) }
    )
    foreach ($kind in $kinds) {
        $paths = [System.Collections.Generic.List[string]]::new()
        foreach ($hive in @([Microsoft.Win32.Registry]::LocalMachine, [Microsoft.Win32.Registry]::CurrentUser)) {
            try {
                $key = $hive.OpenSubKey("SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\$($kind.File)")
                if ($key) { try { $value = [string]$key.GetValue(''); if ($value) { $paths.Add($value.Trim().Trim('"')) } } finally { $key.Dispose() } }
            } catch {}
        }
        foreach ($folder in $kind.Folders) { if ($folder) { $paths.Add((Join-Path $folder $kind.File)) } }
        foreach ($path in $paths) {
            try {
                if (-not [IO.Path]::IsPathRooted($path) -or -not [string]::Equals([IO.Path]::GetFileName($path), $kind.File, [StringComparison]::OrdinalIgnoreCase)) { continue }
                if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { continue }
                $full = [IO.Path]::GetFullPath($path)
                $version = try { [string](Get-Item -LiteralPath $full).VersionInfo.ProductVersion } catch { '' }
                return [pscustomobject]@{ Name = $kind.Name; Short = $kind.Short; File = $kind.File; Exe = $full; Version = $version }
            } catch {}
        }
    }
    $null
}

# What the throwaway browser starts with. Its window does not come from the
# command line (such a window takes the keyboard from whatever has it) but from
# its DevTools port, opened in the background (see 'open' below).
function Get-BrowserFlags([string]$dir, $spot) {
    $scale = $script:dpi / 96.0
    @(
        # A brand-new profile: no account, sync, bookmarks, history or extensions.
        "--user-data-dir=`"$dir`""
        # Nothing that greets, asks or offers to sign in.
        '--no-first-run'
        '--no-default-browser-check'
        '--disable-sync'
        '--disable-search-engine-choice-screen'
        '--hide-crash-restore-bubble'
        '--disable-default-apps'
        # No updates or other requests in the background; menus in English.
        '--disable-background-networking'
        '--disable-component-update'
        '--lang=en-US'
        # No window of its own; a DevTools port of its choosing, written to DevToolsActivePort in the profile.
        '--no-startup-window'
        '--remote-debugging-port=0'
        # Where its window opens, in Chrome's own units; SetWindowPos puts it in place afterwards.
        ('--window-position={0},{1}' -f [int][Math]::Round($spot.L / $scale), [int][Math]::Round($spot.T / $scale))
        ('--window-size={0},{1}' -f [int][Math]::Round($spot.W / $scale), [int][Math]::Round($spot.H / $scale))
        # It keeps painting while other windows cover it (for PrintWindow).
        '--disable-backgrounding-occluded-windows'
        '--disable-renderer-backgrounding'
        '--disable-features=CalculateNativeWinOcclusion'
    )
}

# Only a folder this script makes: .tickpane-test\demo-browser-<12 hex digits> of this checkout.
function Test-ThrowawayDir([string]$dir) {
    if ([string]::IsNullOrWhiteSpace($dir)) { return $false }
    try { $full = [IO.Path]::GetFullPath($dir).TrimEnd('\') } catch { return $false }
    $parent = [IO.Path]::GetFullPath($testDir).TrimEnd('\')
    ([string]::Equals([IO.Path]::GetDirectoryName($full), $parent, [StringComparison]::OrdinalIgnoreCase)) -and ([IO.Path]::GetFileName($full) -cmatch '^demo-browser-[0-9a-f]{12}$')
}

# The processes of the throwaway browser: those whose own --user-data-dir is
# exactly that folder. Never any other Chrome or Edge.
function Get-ThrowawayProcesses([string]$dir) {
    $want = [IO.Path]::GetFullPath($dir).TrimEnd('\')
    @(Get-CimInstance Win32_Process -Filter "Name='chrome.exe' OR Name='msedge.exe'" -ErrorAction SilentlyContinue | Where-Object {
            if (-not $_.CommandLine -or $_.CommandLine.IndexOf('--user-data-dir=', [StringComparison]::OrdinalIgnoreCase) -lt 0) { return $false }
            $given = @([Desk]::Arguments($_.CommandLine) | Where-Object { $_.StartsWith('--user-data-dir=', [StringComparison]::OrdinalIgnoreCase) }) | Select-Object -Last 1
            if (-not $given) { return $false }
            try { [string]::Equals([IO.Path]::GetFullPath($given.Substring(16).Trim('"')).TrimEnd('\'), $want, [StringComparison]::OrdinalIgnoreCase) } catch { $false }
        })
}

function Get-ThrowawayPort([string]$dir) {
    try {
        $line = Get-Content -LiteralPath (Join-Path $dir 'DevToolsActivePort') -TotalCount 1 -ErrorAction Stop
        $port = 0
        if ([int]::TryParse("$line".Trim(), [ref]$port) -and $port -gt 0) { return $port }
    } catch {}
    0
}

# The throwaway browser's DevTools port, through node (read from stdin). Actions:
#   open   a window on $browserHome, in the background: it does not take the keyboard
#   ready  that tab on Google's front page, loaded, with nothing over it: "Reject all"
#          on Google's cookie choice (never "Accept all"), "Stay signed out" or the
#          like on a prompt; the lines that name the PC's country and its languages
#          hidden, and the address bar back to "google.com"
#   quit   the whole browser
# It prints one line of JSON.
$browserCdp = @'
const port = Number(process.env.TP_BROWSER_PORT);
const action = process.env.TP_BROWSER_ACTION;
const home = process.env.TP_BROWSER_HOME;
const target = process.env.TP_BROWSER_TARGET || "";
const seconds = Number(process.env.TP_BROWSER_SECONDS || 45);
const base = "http://127.0.0.1:" + port;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const finish = (value, code) => { console.log(JSON.stringify(value)); process.exit(code); };
setTimeout(() => finish({ ok: false, error: "no answer within " + (seconds + 20) + " s" }, 1), (seconds + 20) * 1000).unref();

async function json(path) {
  const answer = await fetch(base + path);
  if (!answer.ok) throw new Error(path + " answered " + answer.status);
  return answer.json();
}

function connect(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    const waiting = new Map();
    let nextId = 1;
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      const call = message.id && waiting.get(message.id);
      if (!call) return;
      waiting.delete(message.id);
      if (message.error) call.reject(new Error(message.error.message));
      else call.resolve(message.result);
    };
    socket.onclose = () => {
      for (const call of waiting.values()) call.reject(new Error("the DevTools connection closed"));
      waiting.clear();
    };
    socket.onerror = () => reject(new Error("could not connect to the DevTools port"));
    socket.onopen = () => resolve({
      send(method, params = {}) {
        return new Promise((done, fail) => {
          const id = nextId++;
          const timer = setTimeout(() => { waiting.delete(id); fail(new Error(method + " got no answer")); }, 15000);
          waiting.set(id, { resolve: (value) => { clearTimeout(timer); done(value); }, reject: (error) => { clearTimeout(timer); fail(error); } });
          socket.send(JSON.stringify({ id, method, params }));
        });
      },
      close() { try { socket.close(); } catch {} },
    });
  });
}

// Runs in the page: where it is, whether it is loaded, and at most one answer to
// something over it. Google's cookie choice gets "Reject all", never "Accept all";
// a prompt gets the answer that keeps things as they are; nothing signs in.
function look() {
  const shown = (el) => {
    if (!el || !el.isConnected) return false;
    const box = el.getBoundingClientRect();
    if (box.width < 2 || box.height < 2 || box.bottom < 0 || box.right < 0 || box.top > innerHeight || box.left > innerWidth) return false;
    for (let each = el; each; each = each.parentElement) {
      const style = getComputedStyle(each);
      if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) < 0.05) return false;
    }
    return true;
  };
  const label = (el) => (el.getAttribute("aria-label") || el.value || el.innerText || el.textContent || "").trim().replace(/\s+/g, " ");
  const state = { ready: document.readyState, host: location.host, path: location.pathname, href: location.href, title: document.title, english: /^en\b/i.test(document.documentElement.lang || ""), imagesLoaded: true, did: "", dialogs: [] };
  if (document.readyState !== "complete") return state;
  state.imagesLoaded = [...document.images].filter(shown).every((image) => image.complete);
  const never = /accept|agree|sign in|log in|continue as|allow|turn on|subscribe|download|install/i;
  const pressable = (root) => [...root.querySelectorAll("button, input[type=submit], input[type=button], [role=button], a")].filter(shown);
  const press = (el, what) => { state.did = what + " " + JSON.stringify(label(el)); el.click(); return state; };
  let reject = pressable(document).find((el) => /^reject all$/i.test(label(el)));
  if (!reject) {
    const el = document.getElementById("W0wltc");
    if (shown(el) && !never.test(label(el))) reject = el;
  }
  if (!reject) {
    const form = [...document.forms].find((each) => each.querySelector("input[name=set_eom][value=true]"));
    const el = form && pressable(form)[0];
    if (el && !never.test(label(el))) reject = el;
  }
  if (reject) return press(reject, "answered Google's cookie choice with");
  // Google's offer of Chrome (shown in Edge) included.
  const decline = /^(stay signed out|no thanks|no, thanks|not now|maybe later|dismiss|close|got it|skip|don.t use chrome|don.t switch|stay with edge|keep using edge)$/i;
  // A dialog can have no size of its own (Google's bottom sheets hold a fixed-position box): shown if anything in it is.
  const dialogs = [...document.querySelectorAll("[role=dialog], [role=alertdialog], dialog[open], [aria-modal=true]")].filter((dialog) => shown(dialog) || [...dialog.querySelectorAll("*")].some(shown));
  for (const dialog of dialogs) {
    const el = pressable(dialog).find((each) => decline.test(label(each)) && !never.test(label(each)));
    if (el) return press(el, "answered a prompt over the page with");
  }
  const stay = pressable(document).find((el) => /^stay signed out$/i.test(label(el)));
  if (stay) return press(stay, "answered a sign-in prompt with");
  state.dialogs = dialogs.map((dialog) => label(dialog).slice(0, 80) || dialog.tagName.toLowerCase());
  return state;
}

// Runs in the page: hides the two lines that name the PC's region, and puts the
// address back to "google.com" (the page stays as it is).
function tidy() {
  const done = [];
  const hide = (el, what) => {
    if (!el || el.style.getPropertyValue("visibility") === "hidden") return;
    el.style.setProperty("visibility", "hidden", "important");
    done.push(what);
  };
  let offered = document.getElementById("SIvCob");
  if (!offered) offered = [...document.querySelectorAll("div, span, p")].find((el) => /^Google offered in/i.test((el.textContent || "").trim()) && !el.querySelector("div"));
  hide(offered, 'hid the "Google offered in" line (the languages of the region)');
  for (const footer of document.querySelectorAll("[role=contentinfo]")) {
    for (const row of footer.children) {
      if (!(row.textContent || "").trim() || row.querySelector("a, button, input, [role=button], [role=link]")) continue;
      hide(row, "hid the country line of the footer");
    }
  }
  if (location.search || location.hash) {
    history.replaceState(history.state, "", "/");
    done.push('took "?hl=en" out of the address bar');
  }
  return { done, href: location.href };
}

async function open() {
  const version = await json("/json/version");
  const browser = await connect(version.webSocketDebuggerUrl);
  try {
    const created = await browser.send("Target.createTarget", { url: home, newWindow: true, background: true });
    return { ok: true, targetId: created.targetId, product: version.Browser };
  } finally {
    browser.close();
  }
}

async function ready() {
  const pages = (await json("/json/list")).filter((each) => each.type === "page");
  const page = pages.find((each) => each.id === target) ?? pages.find((each) => /^https:\/\/(www|consent)\.google\.com\//.test(each.url)) ?? pages[0];
  if (!page) throw new Error("the browser has no tab open");
  let closedTabs = 0;
  for (const other of pages) {
    if (other.id === page.id) continue;
    await fetch(base + "/json/close/" + other.id);
    closedTabs++;
  }
  const tab = await connect(page.webSocketDebuggerUrl);
  const run = async (fn) => {
    const { result, exceptionDetails } = await tab.send("Runtime.evaluate", { expression: "(" + fn.toString() + ")()", returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  const answered = [];
  const tidied = [];
  let quiet = 0;
  let navigations = 0;
  let problem = "";
  let title = "";
  let href = page.url;
  const deadline = Date.now() + seconds * 1000;
  try {
    while (Date.now() < deadline) {
      let state;
      try {
        state = await run(look);
      } catch (error) {
        problem = error.message;
        quiet = 0;
        await sleep(300);
        continue;
      }
      href = state.href;
      title = state.title;
      if (state.ready !== "complete" || !state.imagesLoaded) { problem = "the page did not finish loading"; quiet = 0; await sleep(250); continue; }
      if (state.did) {
        answered.push(state.did);
        if (answered.filter((each) => each === state.did).length >= 3) throw new Error("it " + state.did + " three times, but that is still there");
        quiet = 0;
        await sleep(1500);
        continue;
      }
      if (state.host === "consent.google.com") { problem = "Google's cookie choice shows no Reject all button"; quiet = 0; await sleep(400); continue; }
      if (state.host !== "www.google.com" || state.path !== "/" || !state.english) {
        if (navigations >= 3) throw new Error("the tab shows " + state.host + state.path + (state.english ? "" : " (not in English)") + ", not Google's front page");
        navigations++;
        await tab.send("Page.navigate", { url: home });
        quiet = 0;
        await sleep(1000);
        continue;
      }
      if (state.dialogs.length > 0) { problem = "something is still open over the page: " + state.dialogs.join("; "); quiet = 0; await sleep(400); continue; }
      const after = await run(tidy);
      for (const each of after.done) if (!tidied.includes(each)) tidied.push(each);
      href = after.href;
      problem = "";
      // Quiet for 4 s: Google's prompts come a moment after the page has loaded.
      if (++quiet >= 16) return { ok: true, href, title, answered: [...new Set(answered)], tidied, closedTabs, navigations };
      await sleep(250);
    }
  } finally {
    tab.close();
  }
  throw new Error((problem || "the page did not settle") + " (after " + seconds + " s, at " + href + ")");
}

async function quit() {
  const version = await json("/json/version");
  const browser = await connect(version.webSocketDebuggerUrl);
  try { await browser.send("Browser.close"); } catch {}
  browser.close();
  return { ok: true };
}

try {
  const actions = { open, ready, quit };
  if (!actions[action]) throw new Error("no action called " + action);
  if (!(port > 0)) throw new Error("no DevTools port");
  finish(await actions[action](), 0);
} catch (error) {
  finish({ ok: false, error: String(error && error.message ? error.message : error) }, 1);
}
'@

# One action of the script above; its answer, or an error saying what went wrong.
function Invoke-BrowserCdp([string]$action, [int]$port, [hashtable]$more = @{}) {
    $vars = @{ TP_BROWSER_PORT = "$port"; TP_BROWSER_ACTION = $action; TP_BROWSER_HOME = $browserHome }
    foreach ($key in $more.Keys) { $vars[$key] = [string]$more[$key] }
    foreach ($key in $vars.Keys) { [Environment]::SetEnvironmentVariable($key, $vars[$key]) }
    try {
        $output = @($browserCdp | & node --input-type=module - 2>&1 | ForEach-Object { "$_" })
    } finally {
        foreach ($key in $vars.Keys) { [Environment]::SetEnvironmentVariable($key, $null) }
    }
    $answer = $null
    $line = @($output | Where-Object { $_.TrimStart().StartsWith('{') }) | Select-Object -Last 1
    if ($line) { try { $answer = $line | ConvertFrom-Json } catch {} }
    if (-not $answer) { throw "its DevTools port gave no answer to '$action': $(Hide-Private ((@($output) | Select-Object -Last 3) -join ' '))" }
    if (-not $answer.ok) { throw (Hide-Private ([string]$answer.error)) }
    $answer
}

# Windows keeps a jump list for the taskbar button of each browser profile, in
# %APPDATA%\Microsoft\Windows\Recent\CustomDestinations, and a throwaway browser's
# names its profile folder (in its --user-data-dir). Deletes the ones that name
# this folder (-Only), or any throwaway folder of this checkout but those in use
# (-Keep); never another. Returns how many it deleted.
function Remove-ThrowawayJumpLists([string]$Only = '', [string[]]$Keep = @()) {
    $removed = 0
    $folder = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'Microsoft\Windows\Recent\CustomDestinations'
    $pattern = [regex]::Escape([IO.Path]::GetFullPath($testDir).TrimEnd('\')) + '\\demo-browser-[0-9a-f]{12}(?![0-9a-z])'
    foreach ($file in @(Get-ChildItem -LiteralPath $folder -Filter '*.customDestinations-ms' -File -Force -ErrorAction SilentlyContinue | Where-Object { $_.Length -lt 1MB })) {
        try {
            # UTF-16 text, which can start at an odd byte as well.
            $bytes = [IO.File]::ReadAllBytes($file.FullName)
            $text = [Text.Encoding]::Unicode.GetString($bytes) + "`n" + $(if ($bytes.Length -gt 1) { [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1) } else { '' })
            $named = @([regex]::Matches($text, $pattern, 'IgnoreCase') | ForEach-Object { $_.Value } | Select-Object -Unique)
            if ($named.Count -eq 0) { continue }
            if ($Only) {
                if (@($named | Where-Object { [string]::Equals($_, $Only, [StringComparison]::OrdinalIgnoreCase) }).Count -eq 0) { continue }
            } elseif (@($named | Where-Object { $one = $_; @($Keep | Where-Object { [string]::Equals($_, $one, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0 }).Count -gt 0) {
                continue
            }
            Remove-Item -LiteralPath $file.FullName -Force -ErrorAction Stop
            $removed++
        } catch {}
    }
    $removed
}

# Closes the throwaway browser that uses this profile folder (asked through its
# DevTools port, then made to) and deletes the folder and its jump list.
function Close-ThrowawayBrowser([string]$dir) {
    $said = [System.Collections.Generic.List[string]]::new()
    if (-not (Test-ThrowawayDir $dir)) { $said.Add("left alone: '$dir' is not a throwaway browser folder of this script"); return , $said }
    $item = Get-Item -LiteralPath $dir -Force -ErrorAction SilentlyContinue
    if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { $said.Add("left alone: $dir is a link, not a folder"); return , $said }
    if (@(Get-ThrowawayProcesses $dir).Count -gt 0) {
        $port = Get-ThrowawayPort $dir
        if ($port -gt 0) { try { [void](Invoke-BrowserCdp 'quit' $port) } catch {} }
        if (Wait-Until { @(Get-ThrowawayProcesses $dir).Count -eq 0 } 10) {
            $said.Add('closed the throwaway browser')
        } else {
            foreach ($p in @(Get-ThrowawayProcesses $dir)) { Stop-Process -Id ([int]$p.ProcessId) -Force -ErrorAction SilentlyContinue }
            if (Wait-Until { @(Get-ThrowawayProcesses $dir).Count -eq 0 } 10) { $said.Add('stopped the throwaway browser (it did not close when asked)') }
            else { $said.Add("could not stop the throwaway browser: $(@(Get-ThrowawayProcesses $dir).Count) of its processes still run") }
        }
    }
    if (@(Get-ThrowawayProcesses $dir).Count -eq 0) {
        $jumpLists = Remove-ThrowawayJumpLists -Only ([IO.Path]::GetFullPath($dir).TrimEnd('\'))
        if ($jumpLists -gt 0) { $said.Add("deleted the jump list Windows kept for its taskbar button") }
    }
    if (Test-Path -LiteralPath $dir) {
        # Its files can stay locked for a moment after its processes end.
        $gone = Wait-Until { try { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction Stop } catch {}; -not (Test-Path -LiteralPath $dir) } 15
        if ($gone) { $said.Add("deleted its profile folder $dir") } else { $said.Add("could not delete its profile folder $dir; run this with -CleanupOnly later") }
    }
    , $said
}

# Throwaway browser folders that no run or preview still uses, with their browsers.
function Remove-LeftoverBrowsers([string[]]$inUse) {
    $said = [System.Collections.Generic.List[string]]::new()
    $used = @($inUse | Where-Object { $_ } | ForEach-Object { try { [IO.Path]::GetFullPath($_).TrimEnd('\') } catch {} })
    foreach ($folder in @(Get-ChildItem -LiteralPath $testDir -Directory -Filter 'demo-browser-*' -Force -ErrorAction SilentlyContinue)) {
        $full = $folder.FullName.TrimEnd('\')
        if (-not (Test-ThrowawayDir $full)) { continue }
        if (@($used | Where-Object { [string]::Equals($_, $full, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0) { continue }
        foreach ($line in (Close-ThrowawayBrowser $full)) { $said.Add($line) }
    }
    $jumpLists = Remove-ThrowawayJumpLists -Keep $used
    if ($jumpLists -gt 0) { $said.Add("deleted $jumpLists jump list(s) that Windows kept for earlier throwaway browsers") }
    , $said
}

$script:browser = $null
$script:browserPid = $null
$script:browserDone = [System.Collections.Generic.List[string]]::new()

# A copy of the browser with a new throwaway profile, and its one window, opened
# in the background on $browserHome. The folder is in the state before it exists,
# so that the clean-up finds it whatever happens next.
function Start-ThrowawayBrowser($spot) {
    $found = $script:browserFound
    $dir = Join-Path $testDir ('demo-browser-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
    $script:state.browser = @{ dir = $dir; exe = $found.Exe; pid = 0; started = 0 }
    Save-State
    New-Item -ItemType Directory -Path $dir | Out-Null
    $launched = [Desk]::Launch($found.Exe, ((Get-BrowserFlags $dir $spot) -join ' '), (Split-Path -Parent $found.Exe))
    $script:browserPid = [uint32]$launched
    $p = Get-Process -Id $launched -ErrorAction SilentlyContinue
    $script:state.browser.pid = $launched
    $script:state.browser.started = $(if ($p) { Get-StartTicks $p } else { 0 })
    Save-State
    $script:browserPort = 0
    if (-not (Wait-Until { ($script:browserPort = Get-ThrowawayPort $dir) -gt 0 } 30)) { throw "$($found.Name) did not open its DevTools port." }
    $opened = Invoke-BrowserCdp 'open' $script:browserPort
    $script:browserHwnd = [IntPtr]::Zero
    if (-not (Wait-Until { ($script:browserHwnd = [Desk]::Titled($script:browserPid, 'Chrome_WidgetWin_1')) -ne [IntPtr]::Zero } 20)) { throw "$($found.Name) opened no window." }
    $script:browser = [pscustomobject]@{ Name = $found.Name; Short = $found.Short; Pid = $script:browserPid; Port = $script:browserPort; TargetId = [string]$opened.targetId; Hwnd = $script:browserHwnd; Dir = $dir }
}

# The throwaway browser as the stand-in, its window at the spot; -Back keeps it
# behind the other windows (for the preview: it never takes the keyboard).
function Open-Browser($spot, [switch]$Back) {
    if ($script:browser) { throw "the $($script:browser.Short) window is gone." }
    Start-ThrowawayBrowser $spot
    $h = $script:browser.Hwnd
    if ($Back) { [Desk]::ToBack($h) } else { Set-StandNormal $h }
    if (-not (Move-Stand $h $spot)) { throw "the $($script:browser.Short) window could not be placed." }
    if ($Back) { [Desk]::ToBack($h) }
    # Where a drag takes it: the empty part of the tab strip, right of the tab and the + button.
    # Where the pointer rests on it: the empty page below Google's buttons, clear of the logo and links.
    $script:stand = @{ Kind = $script:browser.Short; Hwnd = $h; GrabX = 0.6; PointerY = 0.74 }
}

# Google's plain front page, loaded, with nothing over it (see 'ready' above),
# and no bubble of the browser itself: its other shown windows are closed.
function Ready-Browser {
    $b = $script:browser
    if (-not $b -or -not [Desk]::IsWindow($b.Hwnd)) { throw 'the browser window is gone.' }
    try { $answer = Invoke-BrowserCdp 'ready' $b.Port @{ TP_BROWSER_TARGET = $b.TargetId } }
    catch { throw "$($b.Short) does not show Google's plain front page: $($_.Exception.Message)" }
    foreach ($item in @(@($answer.answered) + @($answer.tidied))) {
        if ($item -and -not $script:browserDone.Contains([string]$item)) { $script:browserDone.Add([string]$item); Say "   $item" }
    }
    if ([int]$answer.closedTabs -gt 0) { Say "   closed $($answer.closedTabs) other tab(s)" }
    $extra = @([Desk]::ShownOf([uint32]$b.Pid) | Where-Object { $_ -ne $b.Hwnd })
    if ($extra.Count -gt 0) {
        foreach ($w in $extra) { Say "   closed a bubble of $($b.Short) ($([Desk]::Class($w)))"; [Desk]::Close($w) }
        if (-not (Wait-Until { @([Desk]::ShownOf([uint32]$b.Pid) | Where-Object { $_ -ne $b.Hwnd }).Count -eq 0 } 3)) { throw "a bubble of $($b.Short) stays open." }
    }
}

# A picture of one window only, as it draws itself (PrintWindow with
# PW_RENDERFULLCONTENT: right also while other windows cover it), without the
# invisible frame around it; its size.
function Save-WindowPicture([IntPtr]$h, [string]$path) {
    Add-Type -AssemblyName System.Drawing
    $outer = [Desk]::Outer($h)
    $seen = [Desk]::Bounds($h)
    $width = $outer.R - $outer.L
    $height = $outer.B - $outer.T
    if ($width -lt 50 -or $height -lt 50) { throw "the window is only ${width}x${height}." }
    $whole = [System.Drawing.Bitmap]::new($width, $height, [System.Drawing.Imaging.PixelFormat]::Format32bppRgb)
    try {
        $g = [System.Drawing.Graphics]::FromImage($whole)
        try {
            $dc = $g.GetHdc()
            try { $drawn = [Desk]::Print($h, $dc) } finally { $g.ReleaseHdc($dc) }
        } finally { $g.Dispose() }
        if (-not $drawn) { throw 'PrintWindow did not draw the window.' }
        $l = [Math]::Max(0, $seen.L - $outer.L)
        $t = [Math]::Max(0, $seen.T - $outer.T)
        $r = [Math]::Min($width, $seen.R - $outer.L)
        $bottom = [Math]::Min($height, $seen.B - $outer.T)
        $part = $whole.Clone([System.Drawing.Rectangle]::new($l, $t, $r - $l, $bottom - $t), [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
        try {
            # A picture of a colour or two means that the window did not draw itself.
            $colours = [System.Collections.Generic.HashSet[int]]::new()
            $stepX = [Math]::Max(1, [int]($part.Width / 32))
            $stepY = [Math]::Max(1, [int]($part.Height / 32))
            for ($y = 0; $y -lt $part.Height; $y += $stepY) { for ($x = 0; $x -lt $part.Width; $x += $stepX) { [void]$colours.Add($part.GetPixel($x, $y).ToArgb()) } }
            if ($colours.Count -lt 4) { throw "the picture has only $($colours.Count) colours: the window did not draw itself." }
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
            $part.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
            '{0}x{1}' -f $part.Width, $part.Height
        } finally { $part.Dispose() }
    } finally { $whole.Dispose() }
}

# ------------------------------------------------------------------ the run's state and clean-up

function Save-State([string]$path = $stateFile) {
    if (-not $script:state) { return }
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    ($script:state | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $path -Encoding utf8
}
function Read-State([string]$path = $stateFile) {
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    try { return (Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -AsHashtable) } catch { return $null }
}

# `--quit` reaches the running copy of this build. It is sent only while one
# runs (with none it would start one), with closed mock addresses.
function Stop-Copy([string]$path) {
    if (-not $path -or (Get-MyCopies $path).Count -eq 0) { return $null }
    $psi = [System.Diagnostics.ProcessStartInfo]::new($path)
    $psi.ArgumentList.Add('--quit')
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    foreach ($m in $mocks) { $psi.Environment[$m.Env] = $closedAddress }
    $quit = [System.Diagnostics.Process]::Start($psi)
    [void]$quit.StandardOutput.ReadToEndAsync()
    [void]$quit.StandardError.ReadToEndAsync()
    if (-not $quit.WaitForExit(15000)) { try { $quit.Kill($true) } catch {} }
    if (Wait-Until { (Get-MyCopies $path).Count -eq 0 } 20) { return 'closed the demo copy' }
    foreach ($c in Get-MyCopies $path) { Stop-Process -Id $c.ProcessId -Force -ErrorAction SilentlyContinue }
    'the demo copy did not quit, so it was stopped'
}

# Everything a run started or changed, from its state: in the run's own
# `finally`, in the watchdog, or with -CleanupOnly. Each part on its own, so
# that one that fails does not keep the others from happening.
function Invoke-Cleanup($s) {
    $said = [System.Collections.Generic.List[string]]::new()
    try {
        if ($s.notes -and (Test-SameProcess $s.notes.pid $s.notes.started)) {
            Stop-Process -Id ([int]$s.notes.pid) -Force
            $said.Add('closed the "Notes" window')
        }
    } catch { $said.Add("could not close the Notes window: $($_.Exception.Message)") }
    try {
        if ($s.calculatorStarted) {
            if ($s.calculatorFrame) {
                $frame = [IntPtr][int64]$s.calculatorFrame
                if ([Desk]::IsWindow($frame)) { [Desk]::Close($frame) }
            }
            $calculatorGone = Wait-Until { -not (Get-Process -Name 'CalculatorApp', 'Calculator' -ErrorAction SilentlyContinue) } 6
            if (-not $calculatorGone) { Get-Process -Name 'CalculatorApp', 'Calculator' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue }
            $said.Add('closed Calculator')
        }
    } catch { $said.Add("could not close Calculator: $($_.Exception.Message)") }
    try {
        if ($s.browser -and $s.browser.dir) {
            foreach ($line in (Close-ThrowawayBrowser ([string]$s.browser.dir))) { $said.Add($line) }
        }
    } catch { $said.Add("could not close the throwaway browser: $($_.Exception.Message)") }
    try {
        $copyNote = Stop-Copy $s.exe
        if ($copyNote) { $said.Add($copyNote) }
    } catch { $said.Add("could not close the demo copy: $($_.Exception.Message)") }
    try {
        $stopped = 0
        foreach ($m in @($s.mocks)) {
            if ($m -and (Test-SameProcess $m.pid $m.started)) { Stop-Process -Id ([int]$m.pid) -Force -ErrorAction SilentlyContinue; $stopped++ }
        }
        if ($stopped) { $said.Add("stopped $stopped mocks") }
    } catch { $said.Add("could not stop the mocks: $($_.Exception.Message)") }
    foreach ($entry in @($s.credentials)) {
        try {
            if (-not $entry -or -not ([string]$entry).StartsWith($mockEntryPrefix, [StringComparison]::Ordinal)) { continue }
            if ([Desk]::DeleteCredential([string]$entry)) { $said.Add("deleted the credential entry '$entry'") }
        } catch { $said.Add("could not delete the credential entry '$entry': $($_.Exception.Message)") }
    }
    foreach ($folder in @($s.mockFolders)) {
        try {
            if (-not $folder -or -not ([string]$folder).EndsWith($mockFolderSuffix, [StringComparison]::OrdinalIgnoreCase)) { continue }
            if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force; $said.Add("deleted $folder") }
        } catch { $said.Add("could not delete ${folder}: $($_.Exception.Message)") }
    }
    try {
        $restored = [Desk]::RestoreAll([long[]]@($s.minimized | Where-Object { $_ }))
        if ($restored) { $said.Add("restored the $restored windows it had minimised") }
    } catch { $said.Add("could not restore the windows: $($_.Exception.Message)") }
    $s.cleaned = $true
    , $said
}

$startAgain = 'Start your own Tickpane again from the Start menu: this script never starts it.'

# ------------------------------------------------------------------ -CleanupOnly (and the watchdog)

if ($CleanupOnly) {
    if ($AfterExitOf -gt 0) {
        $guarded = Get-Process -Id $AfterExitOf -ErrorAction SilentlyContinue
        if ($guarded) { [void]$guarded.WaitForExit(4 * 3600 * 1000) }
    }
    $exitCode = 0
    $cleanedRun = $false
    $cleanedAny = $false
    $inUse = [System.Collections.Generic.List[string]]::new()
    # The run's state and the preview's, each on its own.
    foreach ($file in @($runStateFile, $previewStateFile)) {
        $s = Read-State $file
        if (-not $s -or $s.cleaned) { continue }
        $what = if ($s.kind -eq 'preview') { 'preview' } else { 'run' }
        if ($AfterExitOf -gt 0) {
            # The watchdog: only what the process it watched left behind.
            if ([int64]$s.runPid -ne $AfterExitOf) { continue }
        } elseif (Test-SameProcess $s.runPid $s.runStarted) {
            Say "A $what is still going (process $($s.runPid)); it cleans up after itself when it ends."
            if ($s.browser -and $s.browser.dir) { $inUse.Add([string]$s.browser.dir) }
            $exitCode = 1
            continue
        }
        Say "Cleaning up after a $what that did not finish:"
        foreach ($line in (Invoke-Cleanup $s)) { Say "   $line" }
        ($s | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $file -Encoding utf8
        $cleanedAny = $true
        if ($what -eq 'run') { $cleanedRun = $true }
    }
    if ($AfterExitOf -le 0) {
        # Throwaway browsers that no run or preview uses any more (both killed, say).
        $leftovers = Remove-LeftoverBrowsers $inUse.ToArray()
        if ($leftovers.Count -gt 0) {
            Say 'Throwaway browsers that nothing uses any more:'
            foreach ($line in $leftovers) { Say "   $line" }
            $cleanedAny = $true
        }
        if (-not $cleanedAny -and $exitCode -eq 0) { Say 'Nothing to clean up: no run left anything behind.' }
    }
    if ($cleanedRun) { Say $startAgain }
    exit $exitCode
}

# ------------------------------------------------------------------ -PreviewStandIn

# Only the throwaway browser, set up as for the clips, and a picture of its one
# window. No demo copy, no mock and no key or mouse input; its window opens at the
# back without taking the keyboard, so this can run while someone uses the PC.
if ($PreviewStandIn) {
    $script:browserFound = Find-Browser
    $size = Get-StandSize 'browser'
    $spot = [pscustomobject]@{ L = $script:area.L + [int](($script:area.R - $script:area.L) * 0.06); T = $script:area.T + [int](($script:area.B - $script:area.T) * 0.14); W = $size.W; H = $size.H }
    $refusal = $null
    if ($StandIn -ne 'browser') { $refusal = 'the preview is of the browser stand-in; leave out -StandIn calculator.' }
    elseif (-not $script:browserFound) { $refusal = 'neither Google Chrome nor Microsoft Edge was found (App Paths, Program Files).' }
    elseif (-not (Get-Command node -CommandType Application -ErrorAction SilentlyContinue)) { $refusal = 'node is not on PATH; the browser is set up through its DevTools port with node.' }
    else {
        $run = Read-State $runStateFile
        $earlier = Read-State $previewStateFile
        if ($run -and -not $run.cleaned -and (Test-SameProcess $run.runPid $run.runStarted)) { $refusal = "a recording is going (process $($run.runPid)), and the browser would be in its clips." }
        elseif ($earlier -and -not $earlier.cleaned -and (Test-SameProcess $earlier.runPid $earlier.runStarted)) { $refusal = "another preview is going (process $($earlier.runPid))." }
    }
    Say ''
    Say 'Stand-in preview'
    if ($script:browserFound) { Say "  browser        $($script:browserFound.Name) $($script:browserFound.Version), $($script:browserFound.Exe)" }
    Say "  profile        a new throwaway one in $testDir\demo-browser-<random>, deleted afterwards"
    Say "  page           Google's front page in English ($browserHome)"
    Say ('  window         {0}x{1} as in the clips, opened at the back without the keyboard; no key or mouse input' -f $size.W, $size.H)
    Say "  picture        $previewPicture (that window only, with PrintWindow)"
    Say ''
    if ($refusal) { Say "Not started: $refusal"; exit 1 }
    if ($DryRun) { Say 'Dry run: nothing was started.'; exit 0 }

    if ($earlier -and -not $earlier.cleaned) {
        Say 'Cleaning up after a preview that did not finish:'
        foreach ($line in (Invoke-Cleanup $earlier)) { Say "   $line" }
        ($earlier | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $previewStateFile -Encoding utf8
    }
    $self = Get-Process -Id $PID
    $script:state = [ordered]@{
        kind = 'preview'; runPid = $PID; runStarted = Get-StartTicks $self; exe = ''; cleaned = $false
        mocks = @(); notes = $null; calculatorStarted = $false; calculatorFrame = 0; credentials = @(); mockFolders = @(); minimized = @(); browser = $null
    }
    Save-State
    try {
        $watchdog = Start-Process -FilePath $self.Path -WindowStyle Hidden -PassThru -ArgumentList @('-NoProfile', '-NonInteractive', '-File', "`"$PSCommandPath`"", '-CleanupOnly', '-AfterExitOf', "$PID")
        Say "   watchdog: process $($watchdog.Id)"
    } catch { Say "   no watchdog ($($_.Exception.Message)); if this is killed, run it with -CleanupOnly" }
    $failed = $false
    $foregroundBefore = [Desk]::Foreground()
    try {
        Step "the throwaway $($script:browserFound.Short)"
        Open-Browser $spot -Back
        $placed = [Desk]::Bounds($script:browser.Hwnd)
        Say ('   its window: {0}x{1}, at the back; DevTools port {2}' -f ($placed.R - $placed.L), ($placed.B - $placed.T), $script:browser.Port)
        Step "Google's front page"
        try {
            Ready-Browser
            Say "   loaded, with nothing over it"
        } catch {
            $failed = $true
            Say "FAILED: $($_.Exception.Message)"
        }
        Step 'the picture'
        $pictureSize = Save-WindowPicture $script:browser.Hwnd $previewPicture
        Say "   $previewPicture ($pictureSize, the $($script:browser.Short) window only)"
        $foregroundNow = [Desk]::Foreground()
        Say "   the keyboard $(if ($foregroundNow -eq $script:browser.Hwnd) { 'WENT TO THE BROWSER' } elseif ($foregroundNow -eq $foregroundBefore) { 'stayed with the window that had it' } else { 'moved to another window (not the browser)' })"
    } catch {
        $failed = $true
        Say "FAILED: $($_.Exception.Message)"
    } finally {
        Step 'cleaning up'
        foreach ($line in (Invoke-Cleanup $script:state)) { Say "   $line" }
        Save-State
        if ($script:state.browser -and $script:state.browser.dir) {
            $previewDir = [string]$script:state.browser.dir
            $stillRunning = @(Get-ThrowawayProcesses $previewDir).Count
            $folderLeft = Test-Path -LiteralPath $previewDir
            Say "   check: $stillRunning process(es) with that profile folder still run; the folder is $(if ($folderLeft) { 'STILL THERE' } else { 'gone' })"
            if ($stillRunning -gt 0 -or $folderLeft) { $failed = $true }
        }
    }
    if ($failed) { exit 1 }
    exit 0
}

# ------------------------------------------------------------------ the checks

$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
foreach ($name in $Only) {
    if ($clipNames -notcontains $name) { Say "Not started: there is no clip called '$name'; the clips are $($clipNames -join ', ')."; exit 1 }
}
$wanted = @($clipNames | Where-Object { $Only.Count -eq 0 -or $Only -contains $_ })

$checks = [System.Collections.Generic.List[object]]::new()
function Check([string]$result, [string]$what, [string]$text) { $checks.Add([pscustomobject]@{ Result = $result; What = $what; Text = $text }) }

Check 'ok' 'PowerShell' "PowerShell $($PSVersionTable.PSVersion)"

$script:ffmpeg = (Get-Command ffmpeg -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
$script:lossless = $null
$script:mp4 = $null
if (-not $script:ffmpeg) {
    Check 'fail' 'ffmpeg' 'ffmpeg is not on PATH; install it (for example from gyan.dev) and open a new terminal.'
} else {
    $encoders = Get-FfmpegEncoders $script:ffmpeg
    if ($encoders -contains 'libx264rgb') { $script:lossless = @('-c:v', 'libx264rgb', '-preset', 'ultrafast', '-qp', '0'); $losslessName = 'libx264rgb' }
    elseif ($encoders -contains 'utvideo') { $script:lossless = @('-c:v', 'utvideo'); $losslessName = 'utvideo' }
    elseif ($encoders -contains 'ffv1') { $script:lossless = @('-c:v', 'ffv1', '-level', '3', '-slices', '16'); $losslessName = 'ffv1' }
    $toYuv = 'scale=trunc(iw/2)*2:trunc(ih/2)*2:out_color_matrix=bt709:out_range=tv'
    $tags = @('-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709', '-color_range', 'tv')
    if ($encoders -contains 'libx264') { $script:mp4 = @('-c:v', 'libx264', '-preset', 'slow', '-crf', '18', '-vf', "$toYuv,format=yuv420p") + $tags; $mp4Name = 'libx264' }
    elseif ($encoders -contains 'h264_mf') { $script:mp4 = @('-c:v', 'h264_mf', '-b:v', '16M', '-vf', "$toYuv,format=nv12") + $tags; $mp4Name = 'h264_mf' }
    if (-not $script:lossless) { Check 'fail' 'ffmpeg' 'this ffmpeg has none of the lossless encoders libx264rgb, utvideo and ffv1; install a full build.' }
    elseif (-not $script:mp4) { Check 'warn' 'ffmpeg' "records with $losslessName, but has no H.264 encoder, so no MP4 is made" }
    else { Check 'ok' 'ffmpeg' "records with $losslessName, MP4 with $mp4Name" }
}

if (Get-Command node -CommandType Application -ErrorAction SilentlyContinue) { Check 'ok' 'node' 'on PATH' }
else { Check 'fail' 'node' 'node is not on PATH; the mocks and tools\cdp.mjs need it.' }

$missingTools = @(@('cdp.mjs') + @($mocks | ForEach-Object { $_.File }) | Where-Object { -not (Test-Path -LiteralPath (Join-Path $PSScriptRoot $_)) })
if ($missingTools.Count -gt 0) { Check 'fail' 'tools' "missing from tools\: $($missingTools -join ', ')" }

$running = @(Get-Copies)
$exeExists = Test-Path -LiteralPath $exePath
if (-not $exeExists) {
    Check 'fail' 'build' "there is no build at $exePath; build one without a test identity (see the top of this script)."
}
if ($running.Count -gt 0) {
    Check 'fail' 'Tickpane' "Tickpane is running ($($running.Count) cop$(if ($running.Count -eq 1) { 'y' } else { 'ies' }), the first from $($running[0].ExecutablePath)). Quit it from its tray menu (Quit Tickpane) and run this again; start it again from the Start menu afterwards."
    if ($exeExists) { Check 'skip' 'build' 'not asked for its identity: the build is never started while a Tickpane runs' }
} else {
    Check 'ok' 'Tickpane' 'no tickpane.exe is running'
    if ($exeExists) {
        $identity = Get-ExeTestIdentity $exePath
        if ($identity -eq 'old') { Check 'fail' 'build' 'this build does not know --test-identity (it is older than milestone 12); build it again.' }
        elseif (-not $identity) { Check 'fail' 'build' 'the build did not say which identity it has (tickpane.exe --test-identity); build it again.' }
        elseif ($null -ne $identity.name) { Check 'fail' 'build' "this build has the test identity '$($identity.name)'; this tool needs one without. Build it with `$env:TICKPANE_TEST_IDENTITY='off' (see the top of this script)." }
        else {
            Check 'ok' 'build' "no test identity: $exePath"
            $script:identity = $identity
        }
    }
}

if ($SkipDndCheck) {
    Check 'warn' 'Do not disturb' 'not checked (-SkipDndCheck): make sure it is on'
} else {
    $quiet = [Desk]::QuietHours()
    if ($quiet -gt 0) { Check 'ok' 'Do not disturb' $(if ($quiet -eq 2) { 'on (alarms only)' } else { 'on' }) }
    elseif ($quiet -eq 0) { Check 'fail' 'Do not disturb' "Windows' Do not disturb is off: turn it on (Win+N, then the bell), or run with -SkipDndCheck if it is on and this reads it wrong." }
    else { Check 'warn' 'Do not disturb' 'could not be read; make sure it is on' }
}

$idleSeconds = [int]([Desk]::IdleMs() / 1000)
if ($idleSeconds -ge 20) { Check 'ok' 'idle' "nobody has used the keyboard or the mouse for $idleSeconds s" }
else { Check 'fail' 'idle' "the keyboard or the mouse was used $idleSeconds s ago; this needs 20 s without either, so leave the PC alone and run it again." }

$busyPorts = @(@($mocks | ForEach-Object { $_.Port }) + @($CdpPort) | Where-Object { -not (Test-PortFree $_) })
if ($busyPorts.Count -eq 0) { Check 'ok' 'ports' "free: $(@($mocks | ForEach-Object { $_.Port }) -join ', ') (mocks), $CdpPort (DevTools)" }
else { Check 'fail' 'ports' "something already listens on port $($busyPorts -join ', '); stop it, or choose others with -PortBase and -CdpPort." }

if ($StandIn -eq 'browser') {
    # The stand-in: a separate copy of Chrome (or Edge) with a throwaway profile; your own browser is never touched.
    $script:browserFound = Find-Browser
    $script:calculatorUsable = $false
    if ($script:browserFound) { Check 'ok' 'browser' "the stand-in: $($script:browserFound.Name) $($script:browserFound.Version), $($script:browserFound.Exe), with a throwaway profile" }
    else { Check 'fail' 'browser' 'the stand-in: neither Google Chrome nor Microsoft Edge was found (App Paths, Program Files); install one, or run with -StandIn calculator.' }
} else {
    $calculatorInstalled = Test-CalculatorInstalled
    $script:calculatorUsable = $calculatorInstalled -ne $false
    $calculatorOpen = @(Get-Process -Name 'CalculatorApp', 'Calculator' -ErrorAction SilentlyContinue)
    if ($calculatorOpen.Count -gt 0) { Check 'fail' 'Calculator' 'Calculator is open (or still closing); close it and run this again: the clips open their own and close it afterwards.' }
    elseif ($calculatorInstalled -eq $false) { Check 'warn' 'Calculator' 'not installed: a plain "Notes" window of this script stands in for it' }
    elseif ($null -eq $calculatorInstalled) { Check 'warn' 'Calculator' 'could not tell whether it is installed; if it does not open, a "Notes" window stands in' }
    else { Check 'ok' 'Calculator' 'installed and not open' }
}

if ([Desk]::EnergySaver()) { Check 'warn' 'energy saver' 'is on: Windows draws the glass solid; switch it off for the real look' }
if (-not [Desk]::InputDesktop()) { Check 'fail' 'screen' 'the screen seems to be locked (its input desktop could not be opened); unlock it and run this again.' }

try {
    $free = [IO.DriveInfo]::new([IO.Path]::GetPathRoot([IO.Path]::GetTempPath())).AvailableFreeSpace
    if ($free -lt 6GB) { Check 'warn' 'disk' ("{0:N1} GB free for %TEMP%; the frames of three clips can take a few GB" -f ($free / 1GB)) }
} catch {}

$othersNow = @([Desk]::Others([uint32[]]@(), [IntPtr[]]@()) | ForEach-Object { [Desk]::ProcessName([Desk]::Pid($_)) })

# ------------------------------------------------------------------ the plan

$quickText = if ($QuickAddText) { $QuickAddText } else {
    $now = Get-Date
    $at = ''
    if ($now.Hour -lt 22) {
        $hour = [Math]::Max(9, $now.Hour + 2)
        $at = ' ' + $(if ($hour -lt 12) { "${hour}am" } elseif ($hour -eq 12) { '12pm' } else { "$($hour - 12)pm" })
    }
    "Pick up the parcel today$at #Home"
}
# The task's name once the quick-add words are taken out, to look for in the widget.
$quickName = ($quickText -replace '(?i)\s+(today|tod|tomorrow|tom)(?=\s|$)', '' -replace '(?i)\s+(at\s+)?\d{1,2}(:\d{2})?\s*(am|pm)(?=\s|$)', '' -replace '\s+[#@]\S+', '' -replace '(?i)\s+p[1-4](?=\s|$)', '').Trim()

Say ''
Say 'Checks'
foreach ($c in $checks) { Say ('  {0,-5} {1,-15} {2}' -f $c.Result.ToUpper(), $c.What, $c.Text) }
Say ''
Say 'Plan'
Say "  build          $exePath"
Say "  mocks          demo data: Todoist $($mocks[0].Port), Notion $($mocks[1].Port), Google $($mocks[2].Port), Microsoft $($mocks[3].Port); updates $($mocks[4].Port) (offers none)"
Say "  copy           $(($mocks | ForEach-Object { "$($_.Env)=http://127.0.0.1:$($_.Port)" }) -join ' ')"
Say "                 TICKPANE_MARKDOWN_ROOT=$vaults, DevTools port $CdpPort; settings: Today, locked, text $TextSize%, no reminders, morning summary or update checks"
Say ("  screen         the main screen, {0}x{1} at {2}%, recorded whole at {3} fps with the mouse pointer drawn in" -f $script:screenW, $script:screenH, [int]($script:dpi * 100 / 96), $captureFps)
Say "  widget         pinned as usual at the top right of the main screen"
if ($StandIn -eq 'browser') {
    $standName = if ($script:browserFound) { $script:browserFound.Short } else { 'The browser' }
    $browserSize = Get-StandSize 'browser'
    Say "  stand-in       $(if ($script:browserFound) { "$($script:browserFound.Name) $($script:browserFound.Version) ($($script:browserFound.Exe))" } else { 'a browser: none was found' }), a separate copy"
    Say "                 with a new throwaway profile in $testDir\demo-browser-<random>, deleted afterwards; never your own browser"
    Say "                 Google's front page in English ($browserHome), loaded; through its DevTools port: `"Reject all`" on a cookie choice,"
    Say "                 `"Stay signed out`" on a prompt, the country and language lines hidden, its bubbles closed; checked before each clip"
    Say ('                 {0}x{1}, placed with SetWindowPos (maximised in desktop-peek)' -f $browserSize.W, $browserSize.H)
} else {
    $standName = 'Calculator'
    Say "  stand-in       $(if ($script:calculatorUsable) { 'Calculator (calc.exe), placed with SetWindowPos; a "Notes" window of this script if it cannot be' } else { 'a "Notes" window of this script' })"
}
if ($othersNow.Count -gt 0) {
    $grouped = ($othersNow | Group-Object | ForEach-Object { if ($_.Count -gt 1) { "$($_.Name) x$($_.Count)" } else { $_.Name } }) -join ', '
    Say "  minimised      while it runs, restored at the end: $grouped"
} else {
    Say '  minimised      no other window is on the main screen now'
}
Say '  clips'
if ($wanted -contains 'desktop-under-windows') { Say "    desktop-under-windows  ~10 s  $standName opens and is dragged over part of the widget; Win+D; the widget stays" }
if ($wanted -contains 'desktop-quick-add') { Say "    desktop-quick-add      ~12 s  $standName in front, left of the widget; Ctrl+Alt+T, types `"$quickText`", Enter; `"$quickName`" shows in the widget" }
if ($wanted -contains 'desktop-peek') { Say "    desktop-peek           ~9 s   $standName maximised; Ctrl+Alt+W; a task is ticked (Undo shows); Esc" }
Say "  output         $gifDir\<clip>.gif ($GifWidth px wide, 15 or 12 fps, aiming at $GifLimitMB MB or less)"
Say "                 $work\<clip>.mp4 (H.264, full size), $framesRoot\<clip>\*.png, $work\<clip>.lossless.mkv"
Say "  afterwards     closes the copy$(if ($StandIn -eq 'browser') { " and $standName (and deletes its throwaway profile)" } else { ', Calculator and Notes' }); stops the mocks; deletes the mock folders and mock credential entries; restores the windows"
Say ("  time           about {0} minutes away from the PC, then about {1} more of encoding" -f [Math]::Ceiling(1 + 0.7 * $wanted.Count), $wanted.Count)
Say ''

$failedChecks = @($checks | Where-Object { $_.Result -eq 'fail' })
if ($DryRun) {
    if ($failedChecks.Count -gt 0) { Say "Dry run: $($failedChecks.Count) check(s) would stop a real run (nothing was started)." } else { Say 'Dry run: every check passed (nothing was started).' }
    exit $(if ($failedChecks.Count -gt 0) { 1 } else { 0 })
}
if ($failedChecks.Count -gt 0) {
    Say 'Not started:'
    foreach ($c in $failedChecks) { Say "  $($c.Text)" }
    exit 1
}

# ------------------------------------------------------------------ the run

Say 'Starting: real keys, the real mouse and the whole main screen from now on. Leave the PC alone until it says so.'
$credentialNames = @(@($script:identity.mockCredentials) + $knownMockEntries | Where-Object { $_ -and ([string]$_).StartsWith($mockEntryPrefix, [StringComparison]::Ordinal) } | Select-Object -Unique)
$mockFolders = @(@($script:identity.mockConfigFolder, $script:identity.mockCacheFolder) + $defaultMockFolders | Where-Object { $_ -and ([string]$_).EndsWith($mockFolderSuffix, [StringComparison]::OrdinalIgnoreCase) } | Select-Object -Unique)
$mockConfig = @($mockFolders | Where-Object { $_.StartsWith($env:APPDATA, [StringComparison]::OrdinalIgnoreCase) })[0]
if (-not $mockConfig) { $mockConfig = $defaultMockFolders[0] }

New-Item -ItemType Directory -Force -Path $work, $logs, $updatesDir, $framesRoot | Out-Null
$self = Get-Process -Id $PID
$script:state = [ordered]@{
    kind = 'run'
    runPid = $PID
    runStarted = Get-StartTicks $self
    exe = $exePath
    cleaned = $false
    mocks = @()
    notes = $null
    calculatorStarted = $false
    calculatorFrame = 0
    browser = $null
    credentials = $credentialNames
    mockFolders = $mockFolders
    minimized = @()
}
Save-State
# A process of its own that cleans up if this one is killed before it can.
try {
    $watchdog = Start-Process -FilePath $self.Path -WindowStyle Hidden -PassThru -ArgumentList @('-NoProfile', '-NonInteractive', '-File', "`"$PSCommandPath`"", '-CleanupOnly', '-AfterExitOf', "$PID")
    Say "   watchdog: process $($watchdog.Id)"
} catch { Say "   no watchdog ($($_.Exception.Message)); if this is killed, run it with -CleanupOnly" }

$script:copyPid = $null
$script:notesPid = $null
$script:stand = $null
$script:rec = $null
$script:recorded = @()
$script:notes = [ordered]@{}
$script:rng = [Random]::new()
$script:calcFound = [IntPtr]::Zero
$script:notesFound = [IntPtr]::Zero
$env:CDP_PORT = "$CdpPort"

function Get-KeepPids { , [uint32[]]@(@($script:copyPid, $script:notesPid, $script:browserPid) | Where-Object { $_ }) }
function Get-KeepWindows { if ($script:stand) { , [IntPtr[]]@($script:stand.Hwnd) } else { , [IntPtr[]]@() } }

# Minimises the other ordinary windows on the main screen and notes them, to restore at the end.
function Hide-Others {
    $others = @([Desk]::Others((Get-KeepPids), (Get-KeepWindows)))
    if ($others.Count -eq 0) { return }
    [void][Desk]::Minimise([IntPtr[]]$others)
    foreach ($h in $others) {
        $value = $h.ToInt64()
        if (@($script:state.minimized) -notcontains $value) { $script:state.minimized = @($script:state.minimized) + $value }
    }
    Save-State
    Start-Sleep -Milliseconds 450
}

# Where the stand-in window goes: over the left part of the widget, its top
# part left free ('covering'); where it opens in the first clip, left of that
# ('start'); away from the widget, so that its list stays in view ('left').
function Get-Spot([string]$where, [int]$w, [int]$h) {
    $wr = $script:widgetRect
    $sw = $script:screenW
    switch ($where) {
        'covering' { $l = $wr.L + [int](($wr.R - $wr.L) * 0.42) - $w; $t = $wr.T + [int](($wr.B - $wr.T) * 0.22) }
        'start' { $c = Get-Spot 'covering' $w $h; $l = $c.L - [int]($sw * 0.22); $t = $c.T }
        'left' { $l = $wr.L - [int]($sw * 0.06) - $w; $t = $script:area.T + [int](($script:area.B - $script:area.T) * 0.14) }
        default { throw "no spot called $where" }
    }
    $l = [Math]::Max($script:area.L + 8, [Math]::Min($l, $script:area.R - $w - 8))
    $t = [Math]::Max($script:area.T + 8, [Math]::Min($t, $script:area.B - $h - 8))
    [pscustomobject]@{ L = [int]$l; T = [int]$t; W = $w; H = $h }
}

$notesScript = @'
$parentId = __PARENT__
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[void][System.Windows.Forms.Application]::SetHighDpiMode([System.Windows.Forms.HighDpiMode]::PerMonitorV2)
[System.Windows.Forms.Application]::EnableVisualStyles()
$form = [System.Windows.Forms.Form]::new()
$form.Text = 'Notes'
$form.StartPosition = 'Manual'
$form.Location = [System.Drawing.Point]::new(__X__, __Y__)
$form.Size = [System.Drawing.Size]::new(__W__, __H__)
$form.BackColor = [System.Drawing.Color]::White
$label = [System.Windows.Forms.Label]::new()
$label.Dock = 'Fill'
$label.Padding = [System.Windows.Forms.Padding]::new(28, 24, 28, 24)
$label.Font = [System.Drawing.Font]::new('Segoe UI', 13)
$label.ForeColor = [System.Drawing.Color]::FromArgb(255, 36, 36, 40)
$label.Text = "Weekend`r`n`r`n-  Try the new bakery on the corner`r`n-  Finish the jigsaw puzzle`r`n-  Bike ride if it is sunny`r`n-  Bake bread on Sunday"
$form.Controls.Add($label)
$form.Show()
$started = Get-Date
$timer = [System.Windows.Forms.Timer]::new()
$timer.Interval = 500
$timer.Add_Tick({
    if (-not (Get-Process -Id $parentId -ErrorAction SilentlyContinue) -or ((Get-Date) - $started).TotalMinutes -gt 30) {
        [System.Windows.Forms.Application]::Exit()
    }
})
$timer.Start()
[System.Windows.Forms.Application]::Run()
'@

function Open-Notes {
    $size = Get-StandSize
    $spot = Get-Spot 'left' $size.W $size.H
    $code = $notesScript.Replace('__PARENT__', "$PID").Replace('__X__', "$($spot.L)").Replace('__Y__', "$($spot.T)").Replace('__W__', "$($spot.W)").Replace('__H__', "$($spot.H)")
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $p = Start-Process -FilePath (Get-Process -Id $PID).Path -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded
    $script:state.notes = @{ pid = $p.Id; started = Get-StartTicks $p }
    Save-State
    $script:notesPid = [uint32]$p.Id
    $opened = Wait-Until { ($script:notesFound = [Desk]::FindWindow($script:notesPid, 'Notes', '', $true)) -ne [IntPtr]::Zero } 30
    if (-not $opened) { throw 'Neither Calculator nor the "Notes" window could be opened.' }
    [void](Move-Stand $script:notesFound $spot)
    $script:stand = @{ Kind = 'Notes'; Hwnd = $script:notesFound; GrabX = 0.42 }
    Say '   stand-in: the "Notes" window'
}

# The throwaway browser (-StandIn browser), opened once and placed left of the
# widget. Else Calculator, opened and tried at its place once; the Notes window
# if it does not open or cannot be placed.
function Open-StandIn {
    if ($script:stand -and [Desk]::IsWindow($script:stand.Hwnd)) { return }
    if ($StandIn -eq 'browser') {
        $size = Get-StandSize 'browser'
        try { Open-Browser (Get-Spot 'left' $size.W $size.H) }
        catch { throw "Not recorded: $($_.Exception.Message)" }
        Say "   stand-in: $($script:browser.Name) with a throwaway profile"
        return
    }
    if ($script:calculatorUsable) {
        $script:calcFound = [Desk]::Calculator()
        if ($script:calcFound -eq [IntPtr]::Zero) {
            $script:state.calculatorStarted = $true
            Save-State
            Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\calc.exe')
            [void](Wait-Until { ($script:calcFound = [Desk]::Calculator()) -ne [IntPtr]::Zero } 20)
        }
        $h = $script:calcFound
        if ($h -ne [IntPtr]::Zero) {
            Start-Sleep -Milliseconds 1200
            Set-StandNormal $h
            $size = Get-StandSize
            if (Move-Stand $h (Get-Spot 'left' $size.W $size.H)) {
                $script:stand = @{ Kind = 'Calculator'; Hwnd = $h; GrabX = 0.42 }
                $script:state.calculatorFrame = $h.ToInt64()
                Save-State
                Say '   stand-in: Calculator'
                return
            }
            Say '   Calculator could not be placed, so a window called "Notes" stands in for it'
            [Desk]::Close($h)
            $script:calculatorUsable = $false
        } else {
            Say '   Calculator did not open, so a window called "Notes" stands in for it'
            $script:calculatorUsable = $false
        }
    }
    Open-Notes
}

# Before each clip, and once more just before the recording starts: the browser
# stand-in on Google's plain front page with nothing over it (see Ready-Browser).
function Ready-StandIn([string]$clip) {
    if ($script:browser -and $script:stand -and $script:stand.Hwnd -eq $script:browser.Hwnd) {
        try { Ready-Browser } catch { throw "Not recorded, ${clip}: $($_.Exception.Message)" }
    }
}

function Park-Pointer([double]$x, [double]$y) {
    $px = [int][Math]::Max($script:area.L + 40, [Math]::Min($x, $script:area.R - 40))
    $py = [int][Math]::Max($script:area.T + 40, [Math]::Min($y, $script:area.B - 40))
    [Desk]::Point($px, $py)
}

function Give-Keyboard([IntPtr]$h, [string]$clip) {
    $how = [Desk]::Front($h)
    if ([Desk]::Foreground() -ne $h) { throw "Not recorded, ${clip}: the $($script:stand.Kind) window could not be given the keyboard ($how)." }
}

function Start-Recording([string]$name) {
    $file = Join-Path $work "$name.lossless.mkv"
    Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
    $psi = [System.Diagnostics.ProcessStartInfo]::new($script:ffmpeg)
    $arguments = @('-hide_banner', '-loglevel', 'error', '-nostats', '-y', '-f', 'rawvideo', '-pix_fmt', 'bgr0', '-video_size', "$($script:screenW)x$($script:screenH)", '-framerate', "$captureFps", '-i', 'pipe:0') + $script:lossless + @($file)
    foreach ($a in $arguments) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $script:rec = @{ Name = $name; Process = $p; Err = $p.StandardError.ReadToEndAsync(); Out = $p.StandardOutput.ReadToEndAsync(); File = $file }
    $frameBytes = [int64]$script:screenW * $script:screenH * 4
    $buffers = [int][Math]::Max(4, [Math]::Min(24, [Math]::Floor(800MB / $frameBytes)))
    try {
        [Rec]::Start($script:screen.L, $script:screen.T, $script:screenW, $script:screenH, $captureFps, [uint32]$script:dpi, $p.StandardInput.BaseStream, $buffers)
    } catch {
        # ffmpeg would wait for frames for ever.
        $script:rec = $null
        try { $p.StandardInput.BaseStream.Dispose() } catch {}
        try { $p.Kill($true) } catch {}
        throw
    }
}

function Stop-Recording {
    if (-not $script:rec) { return }
    $r = $script:rec
    $script:rec = $null
    [Rec]::Stop()
    if (-not $r.Process.WaitForExit(600000)) { try { $r.Process.Kill($true) } catch {}; throw "ffmpeg did not finish the recording of $($r.Name)." }
    $err = ''
    try { $err = $r.Err.GetAwaiter().GetResult() } catch {}
    if ($r.Process.ExitCode -ne 0 -or [Rec]::Error) { throw "The recording of $($r.Name) failed: $(Hide-Private ("$([Rec]::Error) $err".Trim()))" }
    Say ('   recorded {0:N1} s: {1} frames, {2} taken from the screen, {3} repeating the one before; pointer picture {4}' -f ([Rec]::Written / $captureFps), [Rec]::Written, [Rec]::Captured, [Rec]::Repeated, $(if ([Rec]::PointerNote) { [Rec]::PointerNote } else { 'not seen' }))
}

# One clip: nobody at the PC, the stage set, 8 s of quiet after that, then the
# actions, recorded.
function Invoke-Clip([string]$name, [scriptblock]$setup, [scriptblock]$actions) {
    Step $name
    Wait-Idle 8 90 $name
    & $setup
    Wait-Idle 8 90 $name
    [Desk]::MarkOwn()
    $why = [Desk]::Foreign(900, 4)
    if ($why) { throw "Not recorded, ${name}: $why while it waited, so someone seems to be at the PC." }
    Hide-Others
    foreach ($left in [Desk]::Leftovers((Get-KeepPids), (Get-KeepWindows))) { Say "   note: this window cannot be minimised and will be in the clip: $left" }
    Ready-StandIn $name
    [Desk]::MarkOwn()
    Start-Recording $name
    $done = $false
    try {
        & $actions
        $done = $true
    } finally {
        try { Stop-Recording } catch { if ($done) { throw } else { Say "   $($_.Exception.Message)" } }
        $released = [Desk]::ReleaseStuck()
        if ($released) { Say "   let go of what was still held down: $released" }
    }
    $script:recorded += $name
}

# ---- the clips

$setupUnder = {
    Open-StandIn
    Hide-Others
    $h = $script:stand.Hwnd
    Set-StandNormal $h
    $b = [Desk]::Bounds($h)
    $spot = Get-Spot 'start' ($b.R - $b.L) ($b.B - $b.T)
    [void](Move-Stand $h $spot)
    Ready-StandIn 'desktop-under-windows'
    # Minimised, to open in the clip; without activating the next window, which could be the widget.
    [Desk]::Show($h, 7)
    [void](Wait-Until { [Desk]::IsIconic($h) } 5)
    Park-Pointer ($spot.L - $script:screenW * 0.10) ($spot.T + $spot.H * 0.55)
}
$actionsUnder = {
    $h = $script:stand.Hwnd
    Pause-Calm 1600 'the start'
    [Desk]::Show($h, 9)
    Start-Sleep -Milliseconds 150
    [void][Desk]::Front($h)
    Pause-Calm 900 "$($script:stand.Kind) opening"
    $b = [Desk]::Bounds($h)
    # On the title bar, clear of the title and the buttons: left of the middle for
    # Calculator and Notes, right of the tab and its + button for a browser.
    $grabX = if ($script:stand.GrabX) { [double]$script:stand.GrabX } else { 0.42 }
    [Desk]::Glide([int]($b.L + ($b.R - $b.L) * $grabX), [int]($b.T + 15 * $script:dpi / 96), 800)
    Pause-Calm 280 'the move'
    $target = Get-Spot 'covering' ($b.R - $b.L) ($b.B - $b.T)
    [Desk]::Carry($h, $target.L, $target.T, 1300)
    Pause-Calm 2000 'the window over the widget'
    [Desk]::Chord([uint16[]]@(0x5B, 0x44), 45)
    Pause-Calm 1200 'Show desktop'
    $script:notes['desktop-under-windows'] = "after Win+D the widget is $(if ([Desk]::Shown($script:widgetHwnd)) { 'on screen' } else { 'NOT on screen' }) and $($script:stand.Kind) is $(if ([Desk]::IsIconic($h)) { 'minimised' } else { 'NOT minimised' })"
    Pause-Calm 1800 'the desktop'
}

$setupQuickAdd = {
    Open-StandIn
    Hide-Others
    $h = $script:stand.Hwnd
    Set-StandNormal $h
    $b = [Desk]::Bounds($h)
    [void](Move-Stand $h (Get-Spot 'left' ($b.R - $b.L) ($b.B - $b.T)))
    Ready-StandIn 'desktop-quick-add'
    Start-Sleep -Milliseconds 300
    Give-Keyboard $h 'desktop-quick-add'
    $b = [Desk]::Bounds($h)
    $pointerY = if ($script:stand.PointerY) { [double]$script:stand.PointerY } else { 0.22 }
    Park-Pointer ($b.L + ($b.R - $b.L) * 0.5) ($b.T + ($b.B - $b.T) * $pointerY)
}
$actionsQuickAdd = {
    $h = $script:stand.Hwnd
    Pause-Calm 1300 'the start'
    Assert-Keyboard $h 'pressing Ctrl+Alt+T'
    [Desk]::Chord([uint16[]]@(0x11, 0x12, 0x54), 40)
    if (-not (Wait-Calm { [Desk]::Foreground() -eq $script:popupHwnd } 3 'quick add opening')) { throw 'Quick add did not open with the keyboard after Ctrl+Alt+T.' }
    Pause-Calm 450 'quick add'
    foreach ($c in $quickText.ToCharArray()) {
        Assert-Keyboard $script:popupHwnd 'typing'
        [Desk]::Char($c, $script:rng.Next(16, 38))
        $gap = $script:rng.Next(45, 110)
        if ($c -eq ' ') { $gap += $script:rng.Next(40, 110) }
        if ($script:rng.NextDouble() -lt 0.06) { $gap += $script:rng.Next(120, 220) }
        Pause-Calm $gap 'typing'
    }
    Pause-Calm 700 'the typed task'
    Assert-Keyboard $script:popupHwnd 'pressing Enter'
    [Desk]::Chord([uint16[]]@(0x0D), 0)
    if (-not (Wait-Calm { -not [Desk]::IsWindowVisible($script:popupHwnd) } 8 'quick add closing')) { throw 'Quick add did not close after Enter.' }
    Pause-Calm 2600 'the new task in the widget'
}

$tickJs = @'
(() => {
  const want = ["Review the quarterly report", "Water the plants", "Plan the product launch"];
  const ticks = [...document.querySelectorAll('button[aria-label^="Complete "]')];
  const usable = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width < 4 || r.height < 4 || r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) return false;
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return !!hit && (hit === el || el.contains(hit));
  };
  let pick = null;
  for (const name of want) {
    pick = ticks.find((b) => b.getAttribute("aria-label") === "Complete " + name && usable(b));
    if (pick) break;
  }
  if (!pick) pick = ticks.find(usable);
  if (!pick) return "none";
  const r = pick.getBoundingClientRect();
  return JSON.stringify({ name: pick.getAttribute("aria-label").slice(9), x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: devicePixelRatio });
})()
'@

$setupPeek = {
    Open-StandIn
    Hide-Others
    $h = $script:stand.Hwnd
    if ([Desk]::IsIconic($h)) { [Desk]::Show($h, 9); [void](Wait-Until { -not [Desk]::IsIconic($h) } 5) }
    if (-not [Desk]::IsZoomed($h)) { [Desk]::Show($h, 3); [void](Wait-Until { [Desk]::IsZoomed($h) } 5) }
    if (-not [Desk]::IsZoomed($h)) { throw "Not recorded, desktop-peek: the $($script:stand.Kind) window could not be maximised." }
    Start-Sleep -Milliseconds 500
    Ready-StandIn 'desktop-peek'
    Give-Keyboard $h 'desktop-peek'
    Park-Pointer ($script:screen.L + $script:screenW * 0.38) ($script:screen.T + $script:screenH * 0.42)
    # Which circle to click, and where it is on the screen.
    $answer = ((Run-Script $tickJs) -join '').Trim()
    $found = $answer | ConvertFrom-Json
    if ($found -is [string]) { if ($found -eq 'none') { throw 'Not recorded, desktop-peek: no task circle is in view in the widget.' }; $found = $found | ConvertFrom-Json }
    $origin = [Desk]::ClientOrigin($script:widgetHwnd)
    $script:tick = @{ Name = $found.name; X = [int][Math]::Round($origin.X + $found.x * $found.dpr); Y = [int][Math]::Round($origin.Y + $found.y * $found.dpr) }
    Say "   will tick `"$($script:tick.Name)`""
}
$actionsPeek = {
    $h = $script:stand.Hwnd
    Pause-Calm 1300 'the start'
    Assert-Keyboard $h 'pressing Ctrl+Alt+W'
    [Desk]::Chord([uint16[]]@(0x11, 0x12, 0x57), 40)
    if (-not (Wait-Calm { [Desk]::Foreground() -eq $script:widgetHwnd } 3 'the peek')) { throw 'The widget did not come in front with the keyboard after Ctrl+Alt+W.' }
    Pause-Calm 950 'the widget in front'
    [Desk]::Glide($script:tick.X, $script:tick.Y, 850)
    Pause-Calm 250 'the pointer on the circle'
    if ([Desk]::RootAt($script:tick.X, $script:tick.Y) -ne $script:widgetHwnd -or [Desk]::Foreground() -ne $script:widgetHwnd) { throw 'Not clicked: the widget is not under the pointer with the keyboard any more.' }
    [Desk]::Click(70)
    Pause-Calm 2600 'the Undo bar'
    Assert-Keyboard $script:widgetHwnd 'pressing Esc'
    [Desk]::Chord([uint16[]]@(0x1B), 0)
    if (-not (Wait-Calm { [Desk]::Foreground() -ne $script:widgetHwnd } 3 'the end of the peek')) { throw 'The widget did not go back after Esc.' }
    Pause-Calm 2400 'the widget behind again'
}

# ---- start, record, clean up

[void][Desk]::timeBeginPeriod(1)
$failed = $false
try {
    Step 'the mock folders, settings and token'
    foreach ($folder in $mockFolders) { if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force } }
    New-Item -ItemType Directory -Force -Path $mockConfig, $vaults | Out-Null
    # Reminders, the morning summary and update checks off: the copy shows no notification.
    $settings = [ordered]@{
        locked = $true; visible = $true; view = @{ kind = 'today' }; hotkey = 'Ctrl+Alt+T'; peekHotkey = 'Ctrl+Alt+W'
        textSize = $TextSize; compact = $false; reminders = $false; morningSummary = $false
        source = 'todoist'; sourceChosen = $true; checkForUpdates = $false
    }
    [IO.File]::WriteAllText((Join-Path $mockConfig 'settings.json'), ($settings | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
    [Desk]::SaveCredential($todoistEntry, 'Todoist', 'test-token')

    Step 'the five mocks'
    $node = (Get-Command node -CommandType Application | Select-Object -First 1).Source
    foreach ($m in $mocks) {
        $file = Join-Path $PSScriptRoot $m.File
        $mockArgs = if ($m.Key -eq 'updates') { @("`"$file`"", "$($m.Port)", "`"$updatesDir`"") } else { @("`"$file`"", "$($m.Port)", 'demo') }
        $p = Start-Process -FilePath $node -NoNewWindow -PassThru -ArgumentList $mockArgs -RedirectStandardOutput (Join-Path $logs "$($m.Key).out.txt") -RedirectStandardError (Join-Path $logs "$($m.Key).err.txt")
        $script:state.mocks = @($script:state.mocks) + @(@{ key = $m.Key; pid = $p.Id; started = Get-StartTicks $p })
        Save-State
    }
    foreach ($m in $mocks) {
        $up = Wait-Until { try { Invoke-RestMethod "http://127.0.0.1:$($m.Port)/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false } } 15
        if (-not $up) { throw "The $($m.Key) mock did not start; its log is in $logs." }
    }

    Step 'the demo copy, pinned as usual'
    $start = [System.Diagnostics.ProcessStartInfo]::new($env:ComSpec)
    $start.Arguments = "/c `"`"$exePath`" > `"$(Join-Path $logs 'copy.out.txt')`" 2> `"$(Join-Path $logs 'copy.err.txt')`"`""
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($key in @($start.Environment.Keys)) { if ($key -like 'TICKPANE_*' -or $key -eq 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS') { [void]$start.Environment.Remove($key) } }
    foreach ($m in $mocks) { $start.Environment[$m.Env] = "http://127.0.0.1:$($m.Port)" }
    $start.Environment['TICKPANE_MARKDOWN_ROOT'] = $vaults
    $start.Environment['TICKPANE_PLAIN_TOASTS'] = '1'
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=$CdpPort"
    [void][System.Diagnostics.Process]::Start($start)
    if (-not (Wait-Until { (Get-MyCopies $exePath).Count -gt 0 } 30)) { throw "The demo copy did not start; its log is in $logs." }
    $script:copyPid = [uint32](Get-MyCopies $exePath)[0].ProcessId
    $ready = Wait-Until { try { (Page @('eval:typeof window.__TAURI_INTERNALS__?.invoke')) -match 'function' } catch { $false } } 45
    if (-not $ready) { throw "The demo copy's page did not load." }
    $script:ui = $null
    if (-not (Wait-Until { try { $script:ui = Get-Ui; [bool]$script:ui } catch { $false } } 30)) { throw 'The demo copy did not answer get_ui_state.' }
    $ui = $script:ui
    if (-not $ui.mockApi) { throw 'The demo copy does not use the mocks; stopping before anything else.' }
    if ($ui.pin.mode -ne 'desktop') { throw "The widget is not pinned above the desktop icons (its pin mode is '$($ui.pin.mode)')." }
    if ($ui.hotkey.state -ne 'active') { throw "Ctrl+Alt+T could not be registered ($($ui.hotkey.state): $($ui.hotkey.problem))." }
    if ($ui.peekHotkey.state -ne 'active') { throw "Ctrl+Alt+W could not be registered ($($ui.peekHotkey.state): $($ui.peekHotkey.problem))." }
    if ($ui.source.kind -ne 'todoist' -or -not $ui.source.connected) { throw 'The demo copy is not connected to the Todoist mock.' }
    if (-not (Wait-Until { try { Page @('waitfor:Plan the product launch') | Out-Null; $true } catch { $false } } 40)) { throw 'The demo tasks did not show in the widget.' }
    $script:widgetHwnd = [IntPtr]::Zero
    if (-not (Wait-Until { ($script:widgetHwnd = [Desk]::FindWindow($script:copyPid, 'Tickpane', 'TickpaneDesktopSentinel', $true)) -ne [IntPtr]::Zero } 20)) { throw "The demo copy's widget is not on screen." }
    $script:popupHwnd = [Desk]::FindWindow($script:copyPid, 'Tickpane quick add', '', $false)
    if ($script:popupHwnd -eq [IntPtr]::Zero) { throw "The demo copy's quick-add window was not found." }
    Start-Sleep -Milliseconds 1500
    $script:widgetRect = [Desk]::Bounds($script:widgetHwnd)
    $wr = $script:widgetRect
    if ($wr.L -lt $script:screen.L + $script:screenW / 2 -or $wr.R -gt $script:screen.R -or $wr.T -lt $script:screen.T -or $wr.B -gt $script:screen.B) {
        throw "The widget is not at the right of the main screen ($($wr.L),$($wr.T) to $($wr.R),$($wr.B) on a screen of $($script:screenW)x$($script:screenH))."
    }
    Say ('   widget at {0},{1}, {2}x{3}' -f $wr.L, $wr.T, ($wr.R - $wr.L), ($wr.B - $wr.T))

    if ($wanted -contains 'desktop-under-windows') { Invoke-Clip 'desktop-under-windows' $setupUnder $actionsUnder }
    if ($wanted -contains 'desktop-quick-add') {
        Invoke-Clip 'desktop-quick-add' $setupQuickAdd $actionsQuickAdd
        $shows = Wait-Until { try { Page @("waitfor:$quickName") | Out-Null; $true } catch { $false } } 15
        $script:notes['desktop-quick-add'] = "`"$quickName`" $(if ($shows) { 'shows' } else { 'does NOT show' }) in the widget"
    }
    if ($wanted -contains 'desktop-peek') {
        Invoke-Clip 'desktop-peek' $setupPeek $actionsPeek
        $gone = Wait-Until { try { Page @("gone:$($script:tick.Name)") | Out-Null; $true } catch { $false } } 15
        $script:notes['desktop-peek'] = "`"$($script:tick.Name)`" $(if ($gone) { 'was ticked and left the list' } else { 'is still in the list' })"
    }
} catch {
    $failed = $true
    Say "FAILED: $($_.Exception.Message)"
} finally {
    if ($script:rec) { try { Stop-Recording } catch { Say "   $($_.Exception.Message)" } }
    $released = [Desk]::ReleaseStuck()
    if ($released) { Say "   let go of what was still held down: $released" }
    Step 'cleaning up'
    foreach ($line in (Invoke-Cleanup $script:state)) { Say "   $line" }
    Save-State
    [void][Desk]::timeEndPeriod(1)
    Remove-Item Env:\CDP_PORT -ErrorAction SilentlyContinue
    Say 'You can use the PC again.'
    Say $startAgain
}

# ------------------------------------------------------------------ the files

$results = @()
foreach ($name in $script:recorded) {
    Step "making the files of $name"
    try {
        $file = Join-Path $work "$name.lossless.mkv"
        $frames = Join-Path $framesRoot $name
        if (Test-Path -LiteralPath $frames) { Remove-Item -LiteralPath $frames -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $frames, $gifDir | Out-Null
        Invoke-Ffmpeg @('-i', $file, '-fps_mode', 'passthrough', '-start_number', '0', (Join-Path $frames '%05d.png')) "the frames of $name"
        $count = @(Get-ChildItem -LiteralPath $frames -Filter '*.png').Count
        $result = [ordered]@{ Clip = $name; Seconds = [Math]::Round($count / $captureFps, 1); Frames = $count; Gif = ''; Mp4 = 'not made (no H.264 encoder)' }
        if ($script:mp4) {
            $mp4 = Join-Path $work "$name.mp4"
            Invoke-Ffmpeg (@('-i', $file) + $script:mp4 + @('-movflags', '+faststart', $mp4)) "the MP4 of $name"
            $result.Mp4 = '{0:N1} MB' -f ((Get-Item -LiteralPath $mp4).Length / 1MB)
        }
        # The first try that is small enough, else the smallest.
        $palette = Join-Path $work "$name.palette.png"
        $chosen = $null
        $smallest = $null
        for ($i = 0; $i -lt $gifLadder.Count; $i++) {
            $try = $gifLadder[$i]
            $chain = 'fps=' + $try.Fps + ',scale=' + $GifWidth + ':-1:flags=lanczos'
            $trial = Join-Path $work "$name.try$i.gif"
            Invoke-Ffmpeg @('-i', $file, '-vf', ($chain + ',palettegen=max_colors=' + $try.Colors + ':stats_mode=full'), '-frames:v', '1', '-update', '1', $palette) "the palette of $name"
            Invoke-Ffmpeg @('-i', $file, '-i', $palette, '-lavfi', ($chain + '[v];[v][1:v]paletteuse=dither=' + $try.Dither + ':diff_mode=rectangle'), '-loop', '0', $trial) "the GIF of $name"
            $attempt = @{ File = $trial; Size = (Get-Item -LiteralPath $trial).Length; Try = $try }
            if (-not $smallest -or $attempt.Size -lt $smallest.Size) { $smallest = $attempt }
            if ($attempt.Size -le $GifLimitMB * 1MB) { $chosen = $attempt; break }
        }
        if (-not $chosen) { $chosen = $smallest }
        $gif = Join-Path $gifDir "$name.gif"
        Copy-Item -LiteralPath $chosen.File -Destination $gif -Force
        Get-ChildItem -LiteralPath $work -Filter "$name.try*.gif" | Remove-Item -Force
        Remove-Item -LiteralPath $palette -Force -ErrorAction SilentlyContinue
        $result.Gif = '{0:N1} MB, {1} fps, {2} colours, dither {3}{4}' -f ($chosen.Size / 1MB), $chosen.Try.Fps, $chosen.Try.Colors, $chosen.Try.Dither, $(if ($chosen.Size -gt $GifLimitMB * 1MB) { " (over $GifLimitMB MB: the smallest of the tries)" } else { '' })
        $results += [pscustomobject]$result
    } catch {
        $failed = $true
        Say "FAILED: $($_.Exception.Message)"
    }
}

Say ''
if ($results.Count -gt 0) {
    Say 'Clips'
    foreach ($r in $results) {
        Say ("  {0,-22} {1,5:N1} s, {2} frames" -f $r.Clip, $r.Seconds, $r.Frames)
        Say "    GIF   $(Join-Path $gifDir "$($r.Clip).gif"): $($r.Gif)"
        Say "    MP4   $(Join-Path $work "$($r.Clip).mp4"): $($r.Mp4)"
        Say "    PNGs  $(Join-Path $framesRoot $r.Clip)\"
        if ($script:notes[$r.Clip]) { Say "    check $($script:notes[$r.Clip])" }
    }
    Say 'Look through the frames before using the clips: they show the whole main screen as it was.'
}
if ($failed) { exit 1 }
exit 0
