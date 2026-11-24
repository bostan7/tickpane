# Tests the installer with a test build of it that cannot reach the real
# Tickpane: not its startup entry, not its entry among the installed apps, not
# its token, not its settings and not a running copy of it.
#
# The test build comes from tools/installer-test/tauri.test.json: a debug build
# called "Tickpane Installer Test", with its own identifier
# (com.bostan7.tickpane.installer-test), program file
# (tickpane-installer-test.exe) and startup entry ("Tickpane (mock API)", given
# to the hooks by tools/installer-test/hooks.nsh), and with the address of
# tools/mock-todoist.mjs built into the program (TICKPANE_BUILT_IN_API_BASE).
# A copy it installs therefore uses the mock and the mock's token entry however
# it is started: from the installer's last page, a shortcut or Windows at
# sign-in. It installs into .installer-test\app in the project.
#
#   tools\installer-tests.ps1 -Build     builds the test installers 0.19.0 and
#                                        0.19.1, a minute or two each
#   tools\installer-tests.ps1 -BuildPrevious [-PreviousTree <folder>]
#                                        builds the test installer of the version
#                                        the user has installed (0.18.0, commit
#                                        9207d79) in a detached git worktree with
#                                        a target folder of its own (a first
#                                        build takes several minutes), keeps the
#                                        setup file in .installer-test\setup and
#                                        removes the worktree and its target
#   tools\installer-tests.ps1            the silent tests: a truly fresh install (it
#                                        shows the first-start chooser), a first
#                                        install over a copy run from a build
#                                        folder, an upgrade,
#                                        the startup entry in each state,
#                                        --remove-token, uninstall, and, once
#                                        -BuildPrevious has run, an update over
#                                        the version the user has installed
#   tools\installer-tests.ps1 -Gui       also clicks through the installer's and
#                                        the uninstaller's pages, found with UI
#                                        Automation; their windows show on screen
#                                        and take the keyboard, so it skips them
#                                        if the PC was used in the last minute
#   tools\installer-tests.ps1 -PagesOnly the pages without the silent tests
#   tools\installer-tests.ps1 -Cleanup   removes what the tests leave, and nothing else
#
# Before anything it checks, from what was built, that the installers are the
# test build, and notes the real startup entry, the real uninstall entry, the
# real token entries (Todoist's, and that there is no Notion, Google or Microsoft one) and the
# running copies of the real program; at the end it checks that they are as
# they were. It removes what it made, the mock Notion, Google and Microsoft entries included. A silent install
# puts "Tickpane Installer Test.lnk" on the real desktop for a moment: Tauri's
# template makes it, and the hooks remove it, which is one of the checks. A copy started
# outside this shell's view of the user's folders (Windows, or the installer's
# last page, may start one there) gets its data folders removed through WMI.
# Needs PowerShell 7, Node and tools/cdp.mjs. Exits with 1 if a check fails.
param(
    [switch]$Build,
    [switch]$Gui,
    # The pages only, without the silent tests first.
    [switch]$PagesOnly,
    [switch]$Cleanup,
    # Builds the installer test build of $Previous from $PreviousCommit.
    [switch]$BuildPrevious,
    # A version installed over a copy of an earlier one, and the one that
    # updates it. Both are built from this tree: the installer's own logic is the same.
    [string]$First = '0.19.0',
    [string]$Second = '0.19.1',
    # The version the user has installed, built from its commit, which $First
    # must update without losing the setup.
    [string]$Previous = '0.18.0',
    [string]$PreviousCommit = '9207d79',
    # Where -BuildPrevious puts the worktree; a folder that does not exist yet.
    [string]$PreviousTree = '',
    [int]$CdpPort = 9222
)

$ErrorActionPreference = 'Stop'

# Only one checkout may run installer tests at a time: they share the installer
# test identity and the real Desktop. The mutex is released at the end, and
# Windows frees it if this process dies.
$testsMutex = [System.Threading.Mutex]::new($false, 'Local\TickpaneInstallerTests')
if (-not $testsMutex.WaitOne(0)) {
    Write-Host 'another checkout is running installer tests'
    exit 1
}
try {

# The test build's names, as tools/installer-test gives them. The proof below
# reads them back from what was built.
$product = 'Tickpane Installer Test'
$exeName = 'tickpane-installer-test.exe'
$identifier = 'com.bostan7.tickpane.installer-test'
$runValue = 'Tickpane (mock API)'
$tokenEntry = 'Tickpane (mock API): Todoist API token'
# Notion's, since 0.10.0 (src-tauri/src/source/mod.rs, credential_target).
$notionTokenEntry = 'Tickpane (mock API): Notion integration token'
# Google's two, since 0.11.0: the sign-in (refresh token) and the OAuth client.
$googleTokenEntry = 'Tickpane (mock API): Google refresh token'
$googleClientEntry = 'Tickpane (mock API): Google OAuth client'
# Microsoft's two, since 0.18.0: the sign-in (refresh token) and the app registration.
$microsoftTokenEntry = 'Tickpane (mock API): Microsoft refresh token'
$microsoftClientEntry = 'Tickpane (mock API): Microsoft app registration'
$publisher = 'Antonie Bostan'
# Where tools/mock-todoist.mjs listens; the test build has this address built in.
$mockBase = 'http://127.0.0.1:8787'

# The real ones, which nothing here may change.
$realRunValue = 'Tickpane'
$realToken = 'Tickpane: Todoist API token'
$realNotionToken = 'Tickpane: Notion integration token'
$realGoogleToken = 'Tickpane: Google refresh token'
$realGoogleClient = 'Tickpane: Google OAuth client'
$realMicrosoftToken = 'Tickpane: Microsoft refresh token'
$realMicrosoftClient = 'Tickpane: Microsoft app registration'

$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path $root '.installer-test'
$appDir = Join-Path $work 'app'
$oldDir = Join-Path $work 'build-folder'
$setupDir = Join-Path $work 'setup'
$logDir = Join-Path $work 'logs'
$program = Join-Path $appDir $exeName

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approvedKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"
$realUninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tickpane'
$publisherKey = "HKCU:\Software\$publisher"
$locationKey = "$publisherKey\$product"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$product.lnk"
$desktopShortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) "$product.lnk"
$settingsFile = Join-Path $env:APPDATA "$identifier\mock\settings.json"
$cacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\cache.json"
# Notion's tasks, since 0.10.0; Todoist's stay in cache.json.
$notionCacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\cache-notion.json"
# Google Tasks' tasks and Google Calendar's events, since 0.11.0.
$googleCacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\cache-google-tasks.json"
$calendarCacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\calendar-google.json"
# Microsoft To Do's tasks and Outlook's events, since 0.18.0.
$microsoftCacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\cache-microsoft-todo.json"
$outlookCacheFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\calendar-outlook.json"
# What the reminders have announced, so that a restart does not repeat it (since 0.8.0).
$remindersFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\reminders.json"
# Installed skins live beside the settings (since 0.9.0); the example skin installs as forest.tickpane-skin.json.
$skinsDir = Join-Path $env:APPDATA "$identifier\mock\skins"
$exampleSkin = Join-Path $root 'docs\skins\example.tickpane-skin.json'
$skinFile = Join-Path $skinsDir 'forest.tickpane-skin.json'
# Where the installer puts the program unless told otherwise; the tests use another folder, as the user does.
$defaultDir = Join-Path $env:LOCALAPPDATA $product
$dataDirs = @((Join-Path $env:APPDATA $identifier), (Join-Path $env:LOCALAPPDATA $identifier))

$env:CDP_PORT = "$CdpPort"

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class InstallerTests {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct CREDENTIAL {
        public uint Flags; public uint Type; public string TargetName; public string Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint CredentialBlobSize; public IntPtr CredentialBlob; public uint Persist;
        public uint AttributeCount; public IntPtr Attributes; public string TargetAlias; public string UserName;
    }
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredWriteW(ref CREDENTIAL credential, uint flags);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredDeleteW(string target, uint type, uint flags);

    // A generic credential, as the app saves its token (src-tauri/src/credentials.rs).
    public static void SaveCredential(string target, string user, string secret) {
        byte[] bytes = System.Text.Encoding.UTF8.GetBytes(secret);
        IntPtr blob = Marshal.AllocHGlobal(bytes.Length);
        try {
            Marshal.Copy(bytes, 0, blob, bytes.Length);
            var credential = new CREDENTIAL { Type = 1, TargetName = target, UserName = user,
                CredentialBlobSize = (uint)bytes.Length, CredentialBlob = blob, Persist = 2 };
            if (!CredWriteW(ref credential, 0)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        } finally {
            Marshal.FreeHGlobal(blob);
        }
    }
    public static void DeleteCredential(string target) {
        if (CredDeleteW(target, 1, 0)) return;
        int code = Marshal.GetLastWin32Error();
        if (code != 1168) throw new System.ComponentModel.Win32Exception(code); // 1168: not found
    }
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredReadW(string target, uint type, uint flags, out IntPtr credential);
    [DllImport("advapi32.dll")] static extern void CredFree(IntPtr buffer);
    // When a test entry was last written (a FILETIME), or -1 when there is
    // none; nothing is done with its secret. Only for the mock entries.
    public static long CredentialWritten(string target) {
        IntPtr pointer;
        if (!CredReadW(target, 1, 0, out pointer)) return -1;
        try {
            var credential = (CREDENTIAL)Marshal.PtrToStructure(pointer, typeof(CREDENTIAL));
            return ((long)(uint)credential.LastWritten.dwHighDateTime << 32) | (uint)credential.LastWritten.dwLowDateTime;
        } finally {
            CredFree(pointer);
        }
    }

    [StructLayout(LayoutKind.Sequential)] public struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    public static double IdleSeconds() {
        var info = new LASTINPUTINFO { cbSize = 8 };
        GetLastInputInfo(ref info);
        return unchecked((uint)Environment.TickCount - info.dwTime) / 1000.0;
    }

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr hdc, uint flags);

    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr window);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr window);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr wParam, string lParam, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam, uint flags, uint timeout, out IntPtr result);

    // What a click on a dialog's button tells the dialog (WM_COMMAND, BN_CLICKED),
    // posted: the installer may then wait for minutes, as it does while an
    // older version is being uninstalled, and nothing here waits with it.
    public static bool PostClick(IntPtr button) {
        return PostMessageW(GetParent(button), 0x0111, (IntPtr)GetDlgCtrlID(button), button);
    }
    // A check box's state and the text of a field, through the messages the
    // installer itself reads them with, so nothing depends on how UI
    // Automation sees its controls.
    public static bool GetCheck(IntPtr box) {
        IntPtr result;
        SendMessageTimeoutW(box, 0x00F0, IntPtr.Zero, IntPtr.Zero, 2, 5000, out result); // BM_GETCHECK
        return result == (IntPtr)1;
    }
    public static void SetCheck(IntPtr box, bool on) {
        IntPtr result;
        SendMessageTimeoutW(box, 0x00F1, (IntPtr)(on ? 1 : 0), IntPtr.Zero, 2, 5000, out result); // BM_SETCHECK
    }
    public static void SetText(IntPtr field, string text) {
        IntPtr result;
        SendMessageTimeoutW(field, 0x000C, IntPtr.Zero, text, 2, 5000, out result); // WM_SETTEXT
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr wParam, System.Text.StringBuilder lParam, uint flags, uint timeout, out IntPtr result);
    public static string GetText(IntPtr field) {
        var text = new System.Text.StringBuilder(2048);
        IntPtr result;
        SendMessageTimeoutW(field, 0x000D, (IntPtr)text.Capacity, text, 2, 5000, out result); // WM_GETTEXT
        return text.ToString();
    }
}
'@

# ------------------------------------------------------------------ helpers

$script:failed = 0

function Section([string]$title) { Write-Host ''; Write-Host "== $title" }
function Note([string]$text) { Write-Host "     $text" }
function Check([string]$what, [bool]$ok, $detail = $null) {
    if ($ok) {
        Write-Host "PASS $what"
    } else {
        $script:failed++
        $more = if ($null -ne $detail -and "$detail" -ne '') { " ($detail)" } else { '' }
        Write-Host "FAIL $what$more"
    }
}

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

function Get-Value([string]$key, [string]$name) {
    $item = Get-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue
    if ($null -ne $item) { return $item.$name }
    return $null
}

# Windows' note about the test entry, as Task Manager writes it: an odd first
# byte for switched off, an even one for on.
function Set-Note([byte]$first) {
    if (-not (Test-Path -LiteralPath $approvedKey)) { New-Item -Path $approvedKey | Out-Null }
    New-ItemProperty -LiteralPath $approvedKey -Name $runValue -PropertyType Binary -Force `
        -Value ([byte[]]@($first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)) | Out-Null
}

function Set-Entry([string]$program) {
    New-ItemProperty -LiteralPath $runKey -Name $runValue -PropertyType String -Value "`"$program`"" -Force | Out-Null
}

# Names only; no secret is read.
function Get-CredentialNames {
    @(cmdkey /list | ForEach-Object { if ($_ -match 'target=(.+)$') { $Matches[1].Trim() } })
}

# Whether all six mock entries are there ($true) or none is ($false).
function Test-AllMockEntries([bool]$present) {
    $names = Get-CredentialNames
    foreach ($entry in $tokenEntry, $notionTokenEntry, $googleTokenEntry, $googleClientEntry, $microsoftTokenEntry, $microsoftClientEntry) {
        if (($names -contains $entry) -ne $present) { return $false }
    }
    $true
}

function Get-TestCopies { @(Get-CimInstance Win32_Process -Filter "Name='$exeName'") }

function Get-ShortcutTarget([string]$file) {
    if (-not (Test-Path -LiteralPath $file)) { return $null }
    (New-Object -ComObject WScript.Shell).CreateShortcut($file).TargetPath
}

function Test-MockBuiltIn([string]$file) {
    $text = [IO.File]::ReadAllText($file, [Text.Encoding]::Latin1)
    $text.Contains($mockBase) -and $text.Contains($identifier)
}

# Nothing that would point a program anywhere: the copies must find the mock
# by themselves.
function Clear-Pointers([System.Diagnostics.ProcessStartInfo]$start) {
    foreach ($name in 'TICKPANE_API_BASE', 'TICKPANE_BUILT_IN_API_BASE', 'TICKPANE_NOTION_API_BASE', 'TICKPANE_BUILT_IN_NOTION_API_BASE', 'TICKPANE_GOOGLE_API_BASE', 'TICKPANE_BUILT_IN_GOOGLE_API_BASE', 'TICKPANE_MICROSOFT_API_BASE', 'TICKPANE_BUILT_IN_MICROSOFT_API_BASE', 'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS', 'TICKPANE_PIN', 'TICKPANE_BACKDROP') {
        [void]$start.Environment.Remove($name)
    }
}

# Starts a test copy with its console output in .installer-test\logs. -Cdp
# opens the DevTools port, so that tools/cdp.mjs can reach its page.
function Start-Copy([string]$file, [string]$name, [switch]$Cdp) {
    $out = Join-Path $logDir "$name.out.txt"
    $err = Join-Path $logDir "$name.err.txt"
    $start = [System.Diagnostics.ProcessStartInfo]::new('cmd.exe')
    $start.Arguments = "/c `"`"$file`" > `"$out`" 2> `"$err`"`""
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = Split-Path $file
    Clear-Pointers $start
    if ($Cdp) { $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=$CdpPort" }
    [void][System.Diagnostics.Process]::Start($start)
    if (-not (Wait-Until { @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $file }).Count -gt 0 } 20)) {
        throw "$file did not start."
    }
}

# Quits every test copy, the way the installer does.
function Stop-Copy([string]$file) {
    & $file --quit | Out-Null
    if (-not (Wait-Until { (Get-TestCopies).Count -eq 0 } 20)) { throw 'A test copy did not quit.' }
}

function Wait-Page {
    $open = Wait-Until {
        try { @(Invoke-RestMethod "http://127.0.0.1:$CdpPort/json/list" -TimeoutSec 2 | Where-Object { $_.type -eq 'page' -and $_.url -notmatch 'quick-add|settings' }).Count -gt 0 } catch { $false }
    } 40
    if (-not $open) { throw "The test copy's page did not open its DevTools port." }
    $loaded = Wait-Until { try { (Invoke-Page 'typeof window.__TAURI_INTERNALS__?.invoke') -eq 'function' } catch { $false } } 20
    if (-not $loaded) { throw "The test copy's page did not load." }
}

function Invoke-Page([string]$expression) {
    $output = & node (Join-Path $PSScriptRoot 'cdp.mjs') "eval:$expression" 2>&1
    if ($LASTEXITCODE -ne 0) { throw "The page did not answer: $($output -join ' ')" }
    ($output -join "`n") | ConvertFrom-Json
}

function Invoke-Backend([string]$command, [string]$arguments = '{}') {
    Invoke-Page "window.__TAURI_INTERNALS__.invoke('$command', $arguments)"
}

# The data and sync status of a copy of this tree's version (0.19.0 has no
# get_data): the bundle of the first shown source, which with one source
# shown is the bundle get_data gave.
function Get-ShownBundle {
    Invoke-Page "window.__TAURI_INTERNALS__.invoke('get_lanes', {}).then((lanes) => lanes[0] ?? null)"
}

# Ticks a task off in the test copy's page; returns when.
function Tick([string]$task) {
    $output = & node (Join-Path $PSScriptRoot 'cdp.mjs') "waitfor:$task" "click:Complete $task" 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not tick `"$task`": $($output -join ' ')" }
    Get-Date
}

# Whether the mock was told that the task is done.
function Test-Closed([string]$id) {
    foreach ($entry in @(Invoke-RestMethod "$mockBase/control/log")) {
        if ($null -eq $entry) { continue }
        foreach ($command in @($entry.body.commands)) {
            if ($command.type -eq 'item_close' -and $command.args.id -eq $id) { return $true }
        }
    }
    $false
}

# A ticked task waits five seconds for Undo before it is sent. Sent sooner,
# it was sent because the copy was told to quit.
function Check-SentOnQuit([string]$id, [DateTime]$ticked) {
    $sent = Test-Closed $id
    $seconds = ((Get-Date) - $ticked).TotalSeconds
    if ($sent -and $seconds -lt 4.5) {
        Check 'the task ticked a moment before was sent on the way out' $true
    } else {
        Check 'the task ticked a moment before was sent' $sent
        if ($sent) { Note ("{0:N1} s after the tick, so it may have gone after the Undo time instead" -f $seconds) }
    }
}

function Get-MockSyncCount {
    @(Select-String -LiteralPath $script:mockOut -Pattern 'POST /api/v1/sync sync_token=' -ErrorAction SilentlyContinue).Count
}

function Start-Mock {
    $answering = try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false }
    if ($answering) { throw "Something already answers at $mockBase. The tests need a mock of their own; stop that one first." }
    $script:mockOut = Join-Path $logDir 'mock.out.txt'
    $script:mock = Start-Process -FilePath node -NoNewWindow -PassThru `
        -ArgumentList @("`"$(Join-Path $PSScriptRoot 'mock-todoist.mjs')`"", ([uri]$mockBase).Port) `
        -RedirectStandardOutput $script:mockOut -RedirectStandardError (Join-Path $logDir 'mock.err.txt')
    $up = Wait-Until { try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false } } 15
    if (-not $up) { throw 'The mock API did not start.' }
}

function Stop-Mock {
    if ($script:mock -and -not $script:mock.HasExited) { Stop-Process -Id $script:mock.Id -Force }
}

function Invoke-Setup([string]$version, [string]$arguments) {
    $start = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $setupDir "$version\setup.exe"))
    # Passed as it is: /D= must come last and without quotes, spaces and all.
    $start.Arguments = $arguments
    $start.UseShellExecute = $false
    Clear-Pointers $start
    $process = [System.Diagnostics.Process]::Start($start)
    if (-not $process.WaitForExit(180000)) { throw "Setup $version $arguments did not finish within three minutes." }
    $process.ExitCode
}

function Start-Setup([string]$file) {
    $start = [System.Diagnostics.ProcessStartInfo]::new($file)
    $start.UseShellExecute = $false
    Clear-Pointers $start
    [System.Diagnostics.Process]::Start($start)
}

# The uninstaller goes on from a copy of itself in the temporary folder, so
# that it can delete itself; this waits for that copy too.
function Wait-Uninstalled {
    Wait-Until {
        -not (Test-Path -LiteralPath (Join-Path $appDir 'uninstall.exe')) -and
        -not (Test-Path -LiteralPath $uninstallKey) -and
        -not (Test-Path -LiteralPath $locationKey) -and
        @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like '*\~nsu*.tmp\*' }).Count -eq 0
    } 60
}

function Test-Installed([string]$version) {
    Check "the program is in $appDir" (Test-Path -LiteralPath $program)
    Check 'and so is the uninstaller' (Test-Path -LiteralPath (Join-Path $appDir 'uninstall.exe'))
    Check "the installed program has the mock API's address built in" ((Test-Path -LiteralPath $program) -and (Test-MockBuiltIn $program))
    $fileVersion = if (Test-Path -LiteralPath $program) { (Get-Item -LiteralPath $program).VersionInfo.ProductVersion } else { '' }
    Check "the program is version $version" ("$fileVersion" -like "$version*") $fileVersion
    $entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
    Check "Windows lists `"$product`" $version among the installed apps" ($null -ne $entry -and $entry.DisplayName -eq $product -and $entry.DisplayVersion -eq $version) "$($entry.DisplayName) $($entry.DisplayVersion)"
    Check "published by $publisher, installed in that folder" ($null -ne $entry -and $entry.Publisher -eq $publisher -and $entry.InstallLocation -eq "`"$appDir`"") "$($entry.Publisher), $($entry.InstallLocation)"
    $target = Get-ShortcutTarget $shortcut
    Check 'a Start menu shortcut starts it' ($target -eq $program) $target
    # Windows shows a notification under the name and icon of the shortcut with the program's app ID.
    $appId = Get-ShortcutAppId $shortcut
    Check "the shortcut carries the app ID $identifier, which the reminders are shown under" ($appId -eq $identifier) $appId
}

# The AppUserModelID a shortcut carries (System.AppUserModel.ID), as the Shell reads it.
function Get-ShortcutAppId([string]$file) {
    if (-not (Test-Path -LiteralPath $file)) { return $null }
    $shell = New-Object -ComObject Shell.Application
    $item = $shell.NameSpace((Split-Path -Parent $file)).ParseName((Split-Path -Leaf $file))
    if ($null -eq $item) { return $null }
    "$($item.ExtendedProperty('System.AppUserModel.ID'))"
}

# ------------------------------------------------------------------ the real setup

# The real registry, read through WMI. Once this shell has written to a key
# (the tests write to the Run key), it sees its own copy of that key, which
# later writes from outside do not reach: the user's real entries must not be
# read through it. HKCU only.
function Get-RealValue([string]$key, [string]$name, [switch]$Binary) {
    $arguments = @{ hDefKey = [uint32]2147483649; sSubKeyName = ($key -replace '^HKCU:\\', ''); sValueName = $name }
    $method = if ($Binary) { 'GetBinaryValue' } else { 'GetStringValue' }
    $answer = Invoke-CimMethod -Namespace root/cimv2 -ClassName StdRegProv -MethodName $method -Arguments $arguments
    if ($answer.ReturnValue -ne 0) { return $null }
    if ($Binary) { return $answer.uValue }
    return $answer.sValue
}

function Test-RealKey([string]$key) {
    $arguments = @{ hDefKey = [uint32]2147483649; sSubKeyName = ($key -replace '^HKCU:\\', '') }
    (Invoke-CimMethod -Namespace root/cimv2 -ClassName StdRegProv -MethodName EnumValues -Arguments $arguments).ReturnValue -eq 0
}

function Get-RealSetup {
    $copies = @(Get-CimInstance Win32_Process -Filter "Name='tickpane.exe'" | ForEach-Object { "$($_.ProcessId) $($_.ExecutablePath)" })
    [ordered]@{
        'the startup entry "Tickpane"' = "$(Get-RealValue $runKey $realRunValue)"
        "Windows' note about it" = ((Get-RealValue $approvedKey $realRunValue -Binary) -join ',')
        'the uninstall entry "Tickpane"' = "$(Test-RealKey $realUninstallKey)"
        'the installer key "Tickpane"' = "$(Test-RealKey "$publisherKey\Tickpane")"
        'the token entry "Tickpane: Todoist API token"' = "$((Get-CredentialNames) -contains $realToken)"
        'the token entry "Tickpane: Notion integration token"' = "$((Get-CredentialNames) -contains $realNotionToken)"
        'the sign-in entry "Tickpane: Google refresh token"' = "$((Get-CredentialNames) -contains $realGoogleToken)"
        'the client entry "Tickpane: Google OAuth client"' = "$((Get-CredentialNames) -contains $realGoogleClient)"
        'the sign-in entry "Tickpane: Microsoft refresh token"' = "$((Get-CredentialNames) -contains $realMicrosoftToken)"
        'the app entry "Tickpane: Microsoft app registration"' = "$((Get-CredentialNames) -contains $realMicrosoftClient)"
        'the running copies of tickpane.exe' = ($copies -join ' | ')
    }
}

# The setup files, the script they were made from and the program in them must
# all be the test build's. Throws before anything is installed if not. The
# setup of an earlier version ($folder "previous-<version>") was made in a
# worktree that is gone by now, so its hooks are checked in the copy kept
# beside it.
function Assert-TestBuild([string]$version, [string]$folder = $version) {
    $dir = Join-Path $setupDir $folder
    $setup = Join-Path $dir 'setup.exe'
    $script = Join-Path $dir 'installer.nsi'
    $built = Join-Path $dir $exeName
    foreach ($file in $setup, $script, $built) {
        if (-not (Test-Path -LiteralPath $file)) { throw "No test installer $version ($file is missing); run tools\installer-tests.ps1 -Build (or -BuildPrevious) first." }
    }
    $info = (Get-Item -LiteralPath $setup).VersionInfo
    $nsi = Get-Content -LiteralPath $script -Raw
    $hooks = [regex]::Match($nsi, '(?m)^!include "([^"]*hooks\.nsh)"').Groups[1].Value
    $testHooks = Join-Path $PSScriptRoot 'installer-test\hooks.nsh'
    $earlier = $folder -ne $version
    $hooksCopy = if ($earlier) { Join-Path $dir 'hooks.nsh' } else { $testHooks }
    $hooksText = if (Test-Path -LiteralPath $hooksCopy) { Get-Content -LiteralPath $hooksCopy -Raw } else { '' }
    $hooksUsed = if ($earlier) { $hooks.EndsWith('\tools\installer-test\hooks.nsh', [StringComparison]::OrdinalIgnoreCase) } else { $hooks -ieq $testHooks }
    $facts = [ordered]@{
        "setup $version calls itself `"$product`", so its uninstall entry is `"$product`" and the template's own startup entry too" = ($info.ProductName -eq $product -and $info.ProductVersion -eq $version)
        "it was made with the test names: PRODUCTNAME, MAINBINARYNAME tickpane-installer-test, BUNDLEID $identifier" = ($nsi.Contains("!define PRODUCTNAME `"$product`"") -and $nsi.Contains('!define MAINBINARYNAME "tickpane-installer-test"') -and $nsi.Contains("!define BUNDLEID `"$identifier`""))
        "with the test hooks, which write and remove only `"$runValue`" and close or wait for only $exeName" = ($hooksUsed -and $hooksText.Contains("!define TICKPANE_RUN_VALUE `"$runValue`"") -and $hooksText.Contains("!define TICKPANE_EXE `"$exeName`""))
        "the program in it has $mockBase and $identifier built in, so it reads `"$tokenEntry`" whichever way it starts" = (Test-MockBuiltIn $built)
    }
    $ok = $true
    foreach ($fact in $facts.GetEnumerator()) {
        Check $fact.Key $fact.Value
        $ok = $ok -and $fact.Value
    }
    if (-not $ok) { throw "Setup $version is not the test build. Nothing was installed." }
}

# Removes what the tests make, by its test names only.
function Remove-TestTraces {
    # Installers, uninstallers and copies a stopped run left open: programs in
    # .installer-test, and the uninstaller's copy of itself, which is given
    # the install folder.
    $left = Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -ne $PID -and (
            ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($work, [StringComparison]::OrdinalIgnoreCase)) -or
            ($_.Name -like 'Un_*.exe' -and $_.CommandLine -and $_.CommandLine.Contains($appDir)))
    }
    foreach ($process in $left) { Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($copy in Get-TestCopies) { Stop-Process -Id $copy.ProcessId -Force -ErrorAction SilentlyContinue }
    [void](Wait-Until { (Get-TestCopies).Count -eq 0 } 10)
    foreach ($key in $uninstallKey, $locationKey) { Remove-Item -LiteralPath $key -Recurse -ErrorAction SilentlyContinue }
    if ((Test-Path -LiteralPath $publisherKey) -and -not (Get-ChildItem -LiteralPath $publisherKey) -and -not (Get-Item -LiteralPath $publisherKey).Property) {
        Remove-Item -LiteralPath $publisherKey
    }
    Remove-ItemProperty -LiteralPath $runKey -Name $runValue -ErrorAction SilentlyContinue
    Remove-ItemProperty -LiteralPath $approvedKey -Name $runValue -ErrorAction SilentlyContinue
    foreach ($file in $shortcut, $desktopShortcut) { Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue }
    [InstallerTests]::DeleteCredential($tokenEntry)
    [InstallerTests]::DeleteCredential($notionTokenEntry)
    [InstallerTests]::DeleteCredential($googleTokenEntry)
    [InstallerTests]::DeleteCredential($googleClientEntry)
    [InstallerTests]::DeleteCredential($microsoftTokenEntry)
    [InstallerTests]::DeleteCredential($microsoftClientEntry)
    foreach ($dir in $dataDirs) {
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        # The same folder as the rest of Windows sees it, in case a copy ran there.
        if (-not $dir.EndsWith("\$identifier")) { continue }
        $real = Get-CimInstance Win32_Directory -Filter ("Name='{0}'" -f $dir.Replace('\', '\\')) -ErrorAction SilentlyContinue
        if ($null -ne $real) {
            $result = Invoke-CimMethod -InputObject $real -MethodName Delete
            Note "removed $dir as Windows sees it, outside this shell (WMI answered $($result.ReturnValue))"
        }
    }
    # The installer's own suggestion, used when a run did not get to choose the
    # folder; it is named after the test build.
    foreach ($dir in $appDir, $oldDir, $defaultDir) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
}

# ------------------------------------------------------------------ a truly fresh install

# A first install of $First with no settings, no cache and no token of any
# source: the first-start chooser shows until a source is connected, and does
# not come back after that.
function Test-FreshInstall {
    Section "A truly fresh install of ${First}: the first-start chooser"
    Remove-TestTraces
    Check 'before: no settings, no cache and no mock entries' (-not (Test-Path -LiteralPath $settingsFile) -and -not (Test-Path -LiteralPath $cacheFile) -and (Test-AllMockEntries $false))
    $code = Invoke-Setup $First "/S /D=$appDir"
    Check 'the installer finishes' ($code -eq 0) "exit code $code"
    Test-Installed $First
    Start-Copy $program 'fresh' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check 'the copy uses the mock API and its token entry, with none saved' ($ui.mockApi -and $ui.tokenEntry -eq $tokenEntry -and -not ((Get-CredentialNames) -contains $tokenEntry)) "mockApi $($ui.mockApi), $($ui.tokenEntry)"
    Check 'a fresh install shows the first-start chooser' ($ui.chooseSource -eq $true) "chooseSource $($ui.chooseSource)"
    Check 'and no source is connected' (-not $ui.source.connected) "$($ui.source.kind) $($ui.source.connected)"
    if (Test-Path -LiteralPath $settingsFile) {
        $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
        Check 'the settings, if written yet, say the source is not chosen' ($settings.sourceChosen -ne $true) "$($settings.sourceChosen)"
    }
    $answer = Invoke-Page "window.__TAURI_INTERNALS__.invoke('connect_todoist', { token: 'test-token' }).then(() => 'connected', (error) => 'refused: ' + error)"
    Check 'connecting it to the mock Todoist works' ($answer -eq 'connected') $answer
    $ui = Invoke-Backend 'get_ui_state'
    Check 'once a source is connected the chooser is gone' ($ui.chooseSource -eq $false) "chooseSource $($ui.chooseSource)"
    Check 'and the settings file says sourceChosen true' (Wait-Until {
        (Test-Path -LiteralPath $settingsFile) -and ((Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json).sourceChosen -eq $true)
    } 20)
    Stop-Copy $program
    Start-Copy $program 'fresh-again' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check 'after a restart the chooser still does not show' ($ui.chooseSource -eq $false -and $ui.source.connected) "chooseSource $($ui.chooseSource), connected $($ui.source.connected)"
    Stop-Copy $program
    # What the next section expects: nothing of this one, and the mock token entry.
    Remove-TestTraces
    [InstallerTests]::SaveCredential($tokenEntry, 'Todoist', 'test-token')
}

# ------------------------------------------------------------------ the silent tests

function Test-Silent {
    Section 'A first install over a copy that runs from a build folder'
    # As the user had it before the first installer: a copy run from a build
    # folder, which Windows starts at sign-in, with a task ticked just now.
    New-Item -ItemType Directory -Force -Path $oldDir | Out-Null
    Copy-Item -LiteralPath (Join-Path $setupDir "$First\$exeName") -Destination $oldDir -Force
    $old = Join-Path $oldDir $exeName
    Set-Entry $old
    Start-Copy $old 'build-folder' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check 'the copy uses the mock API and its token entry' ($ui.mockApi -and $ui.tokenEntry -eq $tokenEntry) "mockApi $($ui.mockApi), $($ui.tokenEntry)"
    Check 'with a saved token it never shows the first-start chooser' ($ui.chooseSource -eq $false) "chooseSource $($ui.chooseSource)"
    $startup = Invoke-Backend 'get_autostart'
    Check 'its settings screen says Windows starts it at sign-in' ($startup.state -eq 'on' -and $startup.entry -eq $runValue) "$($startup.state), $($startup.entry)"
    [void](Invoke-Backend 'set_opacity' '{ opacity: 35, keep: true }')
    $ticked = Tick 'Call dentist'
    $code = Invoke-Setup $First "/S /D=$appDir"
    Check 'the installer finishes' ($code -eq 0) "exit code $code"
    Check 'the copy from the build folder was closed' ((Get-TestCopies).Count -eq 0)
    Check-SentOnQuit 't4' $ticked
    Test-Installed $First
    Check 'the startup entry now starts the installed copy' ((Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
    Check "there is no note about it in Windows' list" ($null -eq (Get-Value $approvedKey $runValue))
    Check 'no desktop shortcut: nobody ticked one' (-not (Test-Path -LiteralPath $desktopShortcut))

    Section 'The installed copy, started the way Windows does at sign-in'
    $syncs = Get-MockSyncCount
    $command = Get-Value $runKey $runValue
    $file = if ($command -match '^\s*"([^"]+)"') { $Matches[1] } else { $command }
    # No DevTools port, no variables: the command in the entry and nothing else.
    Start-Copy $file 'sign-in'
    Check 'it talks to the mock API by itself' (Wait-Until { (Get-MockSyncCount) -gt $syncs } 40)
    Stop-Copy $program
    Start-Copy $program 'installed' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check 'it uses the mock token entry' ($ui.mockApi -and $ui.tokenEntry -eq $tokenEntry) $ui.tokenEntry
    Check 'it kept the settings of the copy in the build folder (opacity 35)' ($ui.opacity -eq 35) $ui.opacity
    $data = Get-ShownBundle
    Check 'it shows the tasks that copy cached, still connected' ($data.status.auth -eq 'ok' -and $data.status.hasSnapshot) "$($data.status.auth), $($data.status.hasSnapshot)"
    $startup = Invoke-Backend 'get_autostart'
    Check 'its settings screen says Windows starts this copy' ($startup.state -eq 'on') "$($startup.state) $($startup.otherProgram)"

    Section "An upgrade to $Second over the running copy in a folder of the user's choosing, without saying where"
    Check "the copy is installed in a folder of its own, not the installer's default ($defaultDir)" ($appDir -ne $defaultDir -and -not (Test-Path -LiteralPath $defaultDir))
    Check 'the reminders have written down what they announced' (Test-Path -LiteralPath $remindersFile)
    $ticked = Tick 'Renew passport'
    $code = Invoke-Setup $Second '/S'
    Check 'the installer finishes' ($code -eq 0) "exit code $code"
    Check 'the running copy was closed' ((Get-TestCopies).Count -eq 0)
    Check-SentOnQuit 't1' $ticked
    Test-Installed $Second
    Check 'nothing was installed in the default folder instead' (-not (Test-Path -LiteralPath $defaultDir))
    Check 'the startup entry still starts the installed copy' ((Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
    $settings = if (Test-Path -LiteralPath $settingsFile) { Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json } else { $null }
    Check 'the settings are kept' ($null -ne $settings -and $settings.opacity -eq 35)
    Check 'the cached tasks are kept' (Test-Path -LiteralPath $cacheFile)
    Check "the reminders' record is kept" (Test-Path -LiteralPath $remindersFile)
    Check 'the token entry is kept' ((Get-CredentialNames) -contains $tokenEntry)
    Start-Copy $program 'after-upgrade' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    # The page shows Cargo's version, which -Build does not change (only the
    # installer's, from tauri.conf.json), so it is compared with Cargo.toml's.
    $cargoVersion = ((Get-Content -LiteralPath (Join-Path $root 'src-tauri\Cargo.toml') | Select-String '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value)
    Check "the updated copy runs (program version $cargoVersion), still connected to the mock with its token, settings kept" ($ui.version -eq $cargoVersion -and $ui.mockApi -and $ui.tokenEntry -eq $tokenEntry -and $ui.opacity -eq 35) "$($ui.version), $($ui.tokenEntry), opacity $($ui.opacity)"
    Check 'reminders are on, at the time, as a copy from before them starts' ($ui.reminders -and $ui.reminderLead -eq 0) "$($ui.reminders), $($ui.reminderLead)"
    $startup = Invoke-Backend 'get_autostart'
    Check 'its settings screen says Windows starts this copy at sign-in' ($startup.state -eq 'on') "$($startup.state) $($startup.otherProgram)"
    $installed = Invoke-Backend 'install_skin' "{ path: '$($exampleSkin.Replace('\', '\\'))' }"
    Check "a skin it installs goes into the test copy's own skins folder ($skinsDir)" ($installed.skin.id -eq 'installed:forest' -and (Test-Path -LiteralPath $skinFile)) $installed.skin.id
    Stop-Copy $program

    Section 'The startup entry, from what an earlier install left'
    Set-Note 3
    $code = Invoke-Setup $Second '/S'
    Check "switched off in Windows' list (Task Manager): the entry and the note are removed" ($code -eq 0 -and $null -eq (Get-Value $runKey $runValue) -and $null -eq (Get-Value $approvedKey $runValue))
    $code = Invoke-Setup $Second '/S'
    Check 'no entry and Tickpane installed (switched off in its settings): none is added' ($code -eq 0 -and $null -eq (Get-Value $runKey $runValue))
    Set-Entry (Join-Path $oldDir $exeName)
    Set-Note 2
    $code = Invoke-Setup $Second '/S'
    Check 'an entry that starts another copy, switched on: it now starts this one' ($code -eq 0 -and (Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
    Check "and Windows' note about it is gone" ($null -eq (Get-Value $approvedKey $runValue))

    Section 'Removing the tokens, as the uninstaller does when the data is to go (--remove-token)'
    # Every source's sign-in of the build's mode goes: Todoist's and Notion's (since 0.10.0), Google's refresh token and its OAuth client (since 0.11.0), Microsoft's refresh token and its app registration (since 0.18.0).
    [InstallerTests]::SaveCredential($notionTokenEntry, 'Notion', 'test-notion-token')
    [InstallerTests]::SaveCredential($googleTokenEntry, 'Google', 'test-google-token')
    [InstallerTests]::SaveCredential($googleClientEntry, 'Google', 'test-google-client')
    [InstallerTests]::SaveCredential($microsoftTokenEntry, 'Microsoft', 'test-microsoft-token')
    [InstallerTests]::SaveCredential($microsoftClientEntry, 'Microsoft', 'test-microsoft-client')
    Check 'before: all six mock entries are there' (Test-AllMockEntries $true)
    & $program --remove-token | Out-Null
    $code = $LASTEXITCODE
    Check 'the program says it removed them (exit code 0)' ($code -eq 0) "exit code $code"
    Check "the Todoist entry `"$tokenEntry`" is gone" (-not ((Get-CredentialNames) -contains $tokenEntry))
    Check "the Notion entry `"$notionTokenEntry`" is gone" (-not ((Get-CredentialNames) -contains $notionTokenEntry))
    Check "the Google entries `"$googleTokenEntry`" and `"$googleClientEntry`" are gone" (-not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry))
    Check "the Microsoft entries `"$microsoftTokenEntry`" and `"$microsoftClientEntry`" are gone" (-not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry))
    & $program --remove-token | Out-Null
    Check 'with nothing left to remove it still says all is well' ($LASTEXITCODE -eq 0) "exit code $LASTEXITCODE"
    Check 'and no copy was started' ((Get-TestCopies).Count -eq 0)
    # The uninstall below ticks a task, so it needs the token again.
    [InstallerTests]::SaveCredential($tokenEntry, 'Todoist', 'test-token')

    Section 'Uninstalling with the copy running'
    Start-Copy $program 'before-uninstall' -Cdp
    Wait-Page
    $ticked = Tick 'Stand-up call'
    $start = [System.Diagnostics.ProcessStartInfo]::new((Join-Path $appDir 'uninstall.exe'))
    $start.Arguments = '/S'
    $start.UseShellExecute = $false
    Clear-Pointers $start
    [void][System.Diagnostics.Process]::Start($start)
    Check 'the uninstaller finishes' (Wait-Uninstalled)
    Check 'the running copy was closed' ((Get-TestCopies).Count -eq 0)
    Check-SentOnQuit 't3' $ticked
    Check 'the program and the uninstaller are gone' (-not (Test-Path -LiteralPath $program) -and -not (Test-Path -LiteralPath (Join-Path $appDir 'uninstall.exe')))
    Check 'Windows no longer lists it' (-not (Test-Path -LiteralPath $uninstallKey))
    Check "the installer's note of the folder is gone" (-not (Test-Path -LiteralPath $locationKey))
    Check 'the startup entry is gone' ($null -eq (Get-Value $runKey $runValue))
    Check "Windows' note about it is gone" ($null -eq (Get-Value $approvedKey $runValue))
    Check 'the Start menu shortcut is gone' (-not (Test-Path -LiteralPath $shortcut))
    Check 'the settings and the cached tasks are kept' ((Test-Path -LiteralPath $settingsFile) -and (Test-Path -LiteralPath $cacheFile))
    Check 'the installed skins are kept' (Test-Path -LiteralPath $skinFile)
    Check 'the token entry is kept' ((Get-CredentialNames) -contains $tokenEntry)
}

# ------------------------------------------------------------------ the update over the version the user has

# $First over $Previous as the user has it: connected to Todoist, a setting
# changed, the tasks cached, Windows starting it at sign-in. Everything must
# carry over, and the update must not make anything of Notion's, Google's or Microsoft's.
function Test-Update {
    $folder = "previous-$Previous"
    Section "An update from $Previous, the version the user has installed, to $First"
    Remove-TestTraces
    $code = Invoke-Setup $folder "/S /D=$appDir"
    Check "the $Previous installer finishes" ($code -eq 0) "exit code $code"
    Test-Installed $Previous
    Start-Copy $program 'previous' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check "the $Previous copy uses the mock API and its token entry, not connected yet" ($ui.mockApi -and $ui.tokenEntry -eq $tokenEntry -and -not ((Get-CredentialNames) -contains $tokenEntry)) "mockApi $($ui.mockApi), $($ui.tokenEntry)"
    $answer = Invoke-Page "window.__TAURI_INTERNALS__.invoke('connect_todoist', { token: 'test-token' }).then(() => 'connected', (error) => 'refused: ' + error)"
    Check 'connecting it to the mock Todoist works' ($answer -eq 'connected') $answer
    [void](Invoke-Backend 'set_opacity' '{ opacity: 40, keep: true }')
    $startup = Invoke-Backend 'set_autostart' '{ enabled: true }'
    Check 'Windows starts it at sign-in' ($startup.state -eq 'on' -and (Get-Value $runKey $runValue) -eq "`"$program`"") "$($startup.state), $(Get-Value $runKey $runValue)"
    Check 'it has cached its tasks' (Wait-Until { Test-Path -LiteralPath $cacheFile } 20)
    $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
    Check "its settings name Todoist as the source (as $Previous writes them), opacity 40" ($settings.source -eq 'todoist' -and $settings.opacity -eq 40) "$($settings.source), opacity $($settings.opacity)"
    $written = [InstallerTests]::CredentialWritten($tokenEntry)
    $ticked = Tick 'Water the plants'

    $code = Invoke-Setup $First '/S'
    Check "the $First installer finishes over it" ($code -eq 0) "exit code $code"
    Check 'the running copy was closed' ((Get-TestCopies).Count -eq 0)
    Check-SentOnQuit 't5' $ticked
    Test-Installed $First
    Check 'in the same folder: nothing was installed in the default one' (-not (Test-Path -LiteralPath $defaultDir))
    Check 'the startup entry still starts the installed program' ((Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
    $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
    Check 'the settings are kept (opacity 40)' ($settings.opacity -eq 40) $settings.opacity
    Check 'the cached tasks are kept' (Test-Path -LiteralPath $cacheFile)
    Check 'the token entry was not touched' ([InstallerTests]::CredentialWritten($tokenEntry) -eq $written)
    Check 'no Notion token entry was made' (-not ((Get-CredentialNames) -contains $notionTokenEntry))
    Check 'no Google entry was made' (-not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry))
    Check 'no Microsoft entry was made' (-not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry))

    # With the mock stopped, what the updated copy shows can only come from its cache.
    Stop-Mock
    Check 'the mock is stopped for the start' (Wait-Until { try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 1 | Out-Null; $false } catch { $true } } 10)
    Start-Copy $program 'updated' -Cdp
    Wait-Page
    $data = Get-ShownBundle
    Check "the updated copy shows Todoist's tasks at once, from the cache" ($data.status.hasSnapshot -and @($data.data.tasks).Count -gt 0 -and $data.status.auth -eq 'ok') "$(@($data.data.tasks).Count) tasks, snapshot $($data.status.hasSnapshot), $($data.status.auth)"
    $ui = Invoke-Backend 'get_ui_state'
    $notion = @($ui.sources | Where-Object { $_.kind -eq 'notion' })[0]
    Check "the settings $Previous wrote are read as Todoist, with Todoist's token entry" ($ui.source.kind -eq 'todoist' -and $ui.source.connected -and $ui.tokenEntry -eq $tokenEntry) "$($ui.source.kind), $($ui.tokenEntry)"
    Check 'and Todoist is the one source shown, as before (no source marks, no choice of target)' ((@($ui.shown) -join ',') -eq 'todoist') (@($ui.shown) -join ',')
    Check 'and Notion is not connected' ($null -ne $notion -and -not $notion.connected -and $notion.tokenEntry -eq $notionTokenEntry) "$($notion.connected), $($notion.tokenEntry)"
    $google = @($ui.sources | Where-Object { $_.kind -like 'google*' })[0]
    Check 'and Google Tasks is not connected' ($null -ne $google -and -not $google.connected) "$($google.kind) $($google.connected)"
    $microsoft = @($ui.sources | Where-Object { $_.kind -eq 'microsofttodo' })[0]
    Check 'and Microsoft To Do is not connected' ($null -ne $microsoft -and -not $microsoft.connected) "$($microsoft.kind) $($microsoft.connected)"
    Check "the settings were kept (opacity 40, program version $($ui.version))" ($ui.opacity -eq 40) $ui.opacity
    Check 'the updated copy never shows the first-start chooser' ($ui.chooseSource -eq $false) "chooseSource $($ui.chooseSource)"
    # A fresh mock, which knows the same test token.
    Start-Mock
    [void](Invoke-Page "window.__TAURI_INTERNALS__.invoke('refresh').then(() => 'asked')")
    Check 'the token still works: with the mock back, it syncs' (Wait-Until { (Get-MockSyncCount) -gt 0 } 60)
    $status = (Get-ShownBundle).status
    Check 'and stays connected' ($status.auth -eq 'ok') "$($status.auth), $($status.error)"
    $startup = Invoke-Backend 'get_autostart'
    Check 'its settings screen says Windows starts this copy at sign-in' ($startup.state -eq 'on' -and $startup.entry -eq $runValue) "$($startup.state), $($startup.entry)"
    Stop-Copy $program
    Check 'the token entry was still not rewritten' ([InstallerTests]::CredentialWritten($tokenEntry) -eq $written)
    Check 'no Notion token entry and no Notion cache were made' (-not ((Get-CredentialNames) -contains $notionTokenEntry) -and -not (Test-Path -LiteralPath $notionCacheFile))
    Check 'no Microsoft entry, no Microsoft To Do cache and no Outlook cache were made' (-not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry) -and -not (Test-Path -LiteralPath $microsoftCacheFile) -and -not (Test-Path -LiteralPath $outlookCacheFile))
    Check 'no Google entry, no Google Tasks cache and no calendar cache were made' (-not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry) -and -not (Test-Path -LiteralPath $googleCacheFile) -and -not (Test-Path -LiteralPath $calendarCacheFile))
    $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
    Check "the settings now name Todoist as the source, if they say one" ($null -eq $settings.PSObject.Properties['source'] -or $settings.source -eq 'todoist') "$($settings.source)"
    Check 'and say nothing about the sources shown (no shownSources written)' ($null -eq $settings.PSObject.Properties['shownSources']) "$($settings.shownSources)"
    Check 'the settings say the source was chosen, or say nothing about it (never "sourceChosen": false)' ($null -eq $settings.PSObject.Properties['sourceChosen'] -or $settings.sourceChosen -eq $true) "$($settings.sourceChosen)"
    Check 'the startup entry still starts the installed program' ((Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
}

# $First over a $Previous copy that was installed and started but never
# connected: its settings file exists, there is no token. The update keeps its
# screens: the Todoist connect screen as before, and the first-start chooser
# only when that copy offered it too (0.16.0 and later, see below).
function Test-UpdateUnconnected {
    $folder = "previous-$Previous"
    Section "An update from $Previous to $First over a copy that never connected"
    Remove-TestTraces
    $code = Invoke-Setup $folder "/S /D=$appDir"
    Check "the $Previous installer finishes" ($code -eq 0) "exit code $code"
    Start-Copy $program 'previous-unconnected' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check "the $Previous copy is not connected" (-not ((Get-CredentialNames) -contains $tokenEntry) -and -not $ui.source.connected) "$($ui.source.kind) $($ui.source.connected)"
    # Before 0.16.0 there was no chooser and no "sourceChosen"; since 0.16.0 a
    # copy that never connected shows the chooser and writes "sourceChosen": false.
    # Either way the update must keep what the earlier copy showed.
    $chooserBefore = $ui.chooseSource -eq $true
    [void](Invoke-Backend 'set_opacity' '{ opacity: 42, keep: true }')
    Check "the $Previous copy has written its settings file" (Wait-Until { Test-Path -LiteralPath $settingsFile } 20)
    Stop-Copy $program
    Check 'there is still no token entry' (-not ((Get-CredentialNames) -contains $tokenEntry))
    $before = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
    $chosenBefore = if ($null -eq $before.PSObject.Properties['sourceChosen']) { $null } else { $before.sourceChosen }

    $code = Invoke-Setup $First '/S'
    Check "the $First installer finishes over it" ($code -eq 0) "exit code $code"
    Test-Installed $First
    Start-Copy $program 'updated-unconnected' -Cdp
    Wait-Page
    $ui = Invoke-Backend 'get_ui_state'
    Check "the updated copy shows the first-start chooser only if the $Previous copy did: an existing install keeps its screens" (($ui.chooseSource -eq $true) -eq $chooserBefore) "chooseSource $($ui.chooseSource), $Previous showed it: $chooserBefore"
    Check 'its source is still Todoist, not connected: the Todoist connect screen as before' ($ui.source.kind -eq 'todoist' -and -not $ui.source.connected) "$($ui.source.kind) $($ui.source.connected)"
    Check 'its settings are kept (opacity 42)' ($ui.opacity -eq 42) $ui.opacity
    Stop-Copy $program
    $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json
    $chosenNow = if ($null -eq $settings.PSObject.Properties['sourceChosen']) { $null } else { $settings.sourceChosen }
    if ($null -eq $chosenBefore) {
        Check 'the settings say the source was chosen, or say nothing about it (never "sourceChosen": false)' ($null -eq $chosenNow -or $chosenNow -eq $true) "$chosenNow"
    } else {
        Check "the settings keep the `"sourceChosen`" that $Previous wrote ($chosenBefore)" ($chosenNow -eq $chosenBefore) "$chosenNow"
    }
    Check 'still no token entry' (-not ((Get-CredentialNames) -contains $tokenEntry))
    Remove-TestTraces
}

# ------------------------------------------------------------------ the pages

# The installer's window, by the process that shows it. The uninstaller that
# an upgrade starts, or that runs on from a copy of itself, is found by its
# title instead; leftovers of earlier runs are closed before the tests.
# Titles end in a space on some pages (Modern UI's empty subcaption), so they
# are compared trimmed.
function Find-Window([string]$title, [int]$processId = 0, [double]$seconds = 30) {
    $condition = if ($processId -gt 0) {
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $processId)
    } else {
        [System.Windows.Automation.Condition]::TrueCondition
    }
    $script:found = $null
    [void](Wait-Until {
        $script:found = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition) |
            Where-Object { $_.Current.Name.Trim() -eq $title } | Select-Object -First 1
        $null -ne $script:found
    } $seconds)
    if ($null -eq $script:found) { throw "No window `"$title`"." }
    $script:found
}

# A control by its text, once it is on screen. A page's controls exist a
# moment before the page takes clicks; they show when it does.
function Find-Control($window, [string]$name, [double]$seconds = 30) {
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $name)
    $script:found = $null
    $shown = Wait-Until {
        $script:found = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $null -ne $script:found -and [InstallerTests]::IsWindowVisible([IntPtr]$script:found.Current.NativeWindowHandle)
    } $seconds
    if (-not $shown) {
        Save-Picture $window (Join-Path $logDir 'missing-control.png')
        throw "No `"$name`" in `"$($window.Current.Name)`"."
    }
    [IntPtr]$script:found.Current.NativeWindowHandle
}

function Find-Edit($window, [double]$seconds = 30) {
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ClassNameProperty, 'Edit')
    $script:found = $null
    $shown = Wait-Until {
        $script:found = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $null -ne $script:found -and [InstallerTests]::IsWindowVisible([IntPtr]$script:found.Current.NativeWindowHandle)
    } $seconds
    if (-not $shown) { throw "No text field in `"$($window.Current.Name)`"." }
    $script:found
}

function Press($window, [string]$name, [double]$seconds = 60) {
    $button = Find-Control $window $name $seconds
    if (-not (Wait-Until { [InstallerTests]::IsWindowEnabled($button) } $seconds)) { throw "`"$name`" stayed greyed out." }
    if (-not [InstallerTests]::PostClick($button)) { throw "Could not press `"$name`"." }
}

# The installing page stays when it is done, until Next (or Close, in the
# uninstaller) is pressed: Tauri's template keeps its details readable.
function Wait-Completed($window, [string]$button) {
    [void](Find-Control $window 'Completed' 180)
    Press $window $button
}

function Get-Ticked([IntPtr]$box) { [InstallerTests]::GetCheck($box) }
function Set-Ticked([IntPtr]$box, [bool]$on) { [InstallerTests]::SetCheck($box, $on) }

function Save-Picture($window, [string]$file) {
    $handle = [IntPtr]$window.Current.NativeWindowHandle
    $rect = New-Object InstallerTests+RECT
    [void][InstallerTests]::GetWindowRect($handle, [ref]$rect)
    $bitmap = [System.Drawing.Bitmap]::new($rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    [void][InstallerTests]::PrintWindow($handle, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
    $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Note "picture: $file"
}

function Test-Pages {
    $idle = [InstallerTests]::IdleSeconds()
    if ($idle -lt 60) {
        Write-Host ''
        Write-Host "SKIP the pages: this PC was used $([int]$idle) s ago, and the installer's windows take the keyboard."
        return
    }
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes

    Section "The installer's pages: a first install, the startup box unticked"
    $setup = Start-Setup (Join-Path $setupDir "$First\setup.exe")
    $window = Find-Window "$product Setup" $setup.Id
    $box = Find-Control $window "Start $product with Windows"
    Check 'the welcome page offers to start with Windows, ticked for a first install' (Get-Ticked $box)
    Save-Picture $window (Join-Path $logDir 'page-welcome.png')
    Set-Ticked $box $false
    Press $window 'Next >'
    $folder = [IntPtr](Find-Edit $window).Current.NativeWindowHandle
    [InstallerTests]::SetText($folder, $appDir)
    Save-Picture $window (Join-Path $logDir 'page-folder.png')
    # "Next", not "Install": the template's Start menu page, skipped when it
    # comes up, still stands between this page and the installing.
    Press $window 'Next >'
    Wait-Completed $window 'Next >'
    $run = Find-Control $window "Run $product" 120
    $desktop = Find-Control $window 'Create desktop shortcut'
    Check 'the last page offers to start it, ticked' (Get-Ticked $run)
    Check 'and a desktop shortcut, unticked' (-not (Get-Ticked $desktop))
    Save-Picture $window (Join-Path $logDir 'page-finish.png')
    $syncs = Get-MockSyncCount
    Press $window 'Finish'
    $closed = $setup.WaitForExit(20000)
    if (-not $closed) { Save-Picture $window (Join-Path $logDir 'after-finish.png') }
    Check 'the installer closes' $closed
    Check 'the last page started the installed copy' (Wait-Until { @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $program }).Count -gt 0 } 20)
    $copy = @(Get-TestCopies)[0]
    if ($null -ne $copy) {
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($copy.ParentProcessId)" -ErrorAction SilentlyContinue
        Note "it was started by $(if ($parent) { $parent.Name } else { 'a program that has ended' })"
    }
    Check 'which talks to the mock API by itself' (Wait-Until { (Get-MockSyncCount) -gt $syncs } 40)
    Check 'the unticked box left no startup entry' ($null -eq (Get-Value $runKey $runValue))
    Check 'no desktop shortcut' (-not (Test-Path -LiteralPath $desktopShortcut))
    Test-Installed $First
    Stop-Copy $program

    Section "The installer's pages: an upgrade that removes the older version first"
    Start-Copy $program 'pages-upgrade' -Cdp
    Wait-Page
    [void](Invoke-Backend 'set_opacity' '{ opacity: 45, keep: true }')
    [void](Tick 'Water the plants')
    $setup = Start-Setup (Join-Path $setupDir "$Second\setup.exe")
    $window = Find-Window "$product Setup" $setup.Id
    $box = Find-Control $window "Start $product with Windows"
    Check 'the startup box starts unticked: installed, and Windows does not start it' (-not (Get-Ticked $box))
    Set-Ticked $box $true
    Press $window 'Next >'
    $remove = Find-Control $window 'Uninstall before installing'
    Check 'the next page offers to remove the older version first, already chosen' (Get-Ticked $remove)
    Save-Picture $window (Join-Path $logDir 'page-reinstall.png')
    Press $window 'Next >'
    $uninstaller = Find-Window "$product Uninstall"
    $data = Find-Control $uninstaller 'Delete the application data'
    Check "the older version's uninstaller keeps the data unless told" (-not (Get-Ticked $data))
    Save-Picture $uninstaller (Join-Path $logDir 'page-uninstall.png')
    Press $uninstaller 'Uninstall'
    Wait-Completed $uninstaller 'Close'
    Check 'the running copy was closed' ((Get-TestCopies).Count -eq 0)
    Check 'the task ticked before was sent' (Test-Closed 't5')
    $folder = [IntPtr](Find-Edit $window 60).Current.NativeWindowHandle
    Check 'the folder page suggests the same folder again' ([InstallerTests]::GetText($folder) -eq $appDir) ([InstallerTests]::GetText($folder))
    Press $window 'Next >'
    Wait-Completed $window 'Next >'
    $run = Find-Control $window "Run $product" 120
    Set-Ticked $run $false
    Press $window 'Finish'
    $closed = $setup.WaitForExit(20000)
    if (-not $closed) { Save-Picture $window (Join-Path $logDir 'after-finish-upgrade.png') }
    Check 'the installer closes' $closed
    Test-Installed $Second
    Check 'the ticked box wrote the startup entry for the installed copy' ((Get-Value $runKey $runValue) -eq "`"$program`"") (Get-Value $runKey $runValue)
    $settings = if (Test-Path -LiteralPath $settingsFile) { Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json } else { $null }
    Check 'the settings are kept (opacity 45)' ($null -ne $settings -and $settings.opacity -eq 45)
    Check 'the cached tasks are kept' (Test-Path -LiteralPath $cacheFile)
    Check 'the token entry is kept' ((Get-CredentialNames) -contains $tokenEntry)

    Section "The uninstaller's page: removing the data as well"
    Start-Copy $program 'pages-uninstall'
    # A skin in the test copy's skins folder, as installing one leaves it.
    New-Item -ItemType Directory -Force -Path $skinsDir | Out-Null
    Copy-Item -LiteralPath $exampleSkin -Destination $skinFile -Force
    Check 'before: an installed skin is in the skins folder' (Test-Path -LiteralPath $skinFile)
    # A Notion token as well, as connecting Notion leaves it (since 0.10.0), Google's two (since 0.11.0) and Microsoft's two (since 0.18.0).
    [InstallerTests]::SaveCredential($notionTokenEntry, 'Notion', 'test-notion-token')
    [InstallerTests]::SaveCredential($googleTokenEntry, 'Google', 'test-google-token')
    [InstallerTests]::SaveCredential($googleClientEntry, 'Google', 'test-google-client')
    [InstallerTests]::SaveCredential($microsoftTokenEntry, 'Microsoft', 'test-microsoft-token')
    [InstallerTests]::SaveCredential($microsoftClientEntry, 'Microsoft', 'test-microsoft-client')
    Check 'before: all six mock entries are there' (Test-AllMockEntries $true)
    $uninstall = Start-Setup (Join-Path $appDir 'uninstall.exe')
    $uninstaller = Find-Window "$product Uninstall"
    $data = Find-Control $uninstaller 'Delete the application data'
    Set-Ticked $data $true
    Press $uninstaller 'Uninstall'
    Wait-Completed $uninstaller 'Close'
    Check 'the uninstaller finishes' (Wait-Uninstalled)
    Check 'the running copy was closed' ((Get-TestCopies).Count -eq 0)
    Check 'the program is gone' (-not (Test-Path -LiteralPath $program))
    Check 'Windows no longer lists it' (-not (Test-Path -LiteralPath $uninstallKey))
    Check 'the startup entry is gone' ($null -eq (Get-Value $runKey $runValue))
    Check 'the Start menu shortcut is gone' (-not (Test-Path -LiteralPath $shortcut))
    Check 'the settings and the cached tasks are gone' (-not (Test-Path -LiteralPath $settingsFile) -and -not (Test-Path -LiteralPath $cacheFile))
    Check 'the skins folder and its skins are gone' (-not (Test-Path -LiteralPath $skinsDir))
    Check 'the token entry is gone, removed by the program with --remove-token' (-not ((Get-CredentialNames) -contains $tokenEntry))
    Check 'and so are the Notion token entry, both Google entries and both Microsoft entries' (-not ((Get-CredentialNames) -contains $notionTokenEntry) -and -not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry) -and -not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry))
}

# ------------------------------------------------------------------ main

New-Item -ItemType Directory -Force -Path $logDir | Out-Null

if ($Build) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        $toolchain = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
        if (Test-Path -LiteralPath $toolchain) { $env:PATH = "$toolchain;$env:PATH" }
    }
    foreach ($version in $First, $Second) {
        Section "Building the test installer $version"
        $versionFile = Join-Path $work "version-$version.json"
        [IO.File]::WriteAllText($versionFile, "{ `"version`": `"$version`" }")
        $log = Join-Path $logDir "build-$version.txt"
        $env:TICKPANE_BUILT_IN_API_BASE = $mockBase
        # Notion gets no stand-in: in a test build its requests fail without reaching anything.
        Remove-Item Env:\TICKPANE_BUILT_IN_NOTION_API_BASE -ErrorAction SilentlyContinue
        # Nor does Google: in a test build its requests fail without reaching anything.
        Remove-Item Env:\TICKPANE_BUILT_IN_GOOGLE_API_BASE -ErrorAction SilentlyContinue
        # Nor does Microsoft.
        Remove-Item Env:\TICKPANE_BUILT_IN_MICROSOFT_API_BASE -ErrorAction SilentlyContinue
        Push-Location $root
        try {
            & npx tauri build --debug --config (Join-Path $PSScriptRoot 'installer-test\tauri.test.json') --config $versionFile *> $log
            $code = $LASTEXITCODE
        } finally {
            Pop-Location
            Remove-Item Env:\TICKPANE_BUILT_IN_API_BASE -ErrorAction SilentlyContinue
        }
        if ($code -ne 0) { Get-Content -LiteralPath $log -Tail 30; throw "The build of $version failed; see $log." }
        $target = Join-Path $setupDir $version
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        $debug = Join-Path $root 'src-tauri\target\debug'
        Copy-Item -LiteralPath (Join-Path $debug "bundle\nsis\$($product)_$($version)_x64-setup.exe") -Destination (Join-Path $target 'setup.exe') -Force
        Copy-Item -LiteralPath (Join-Path $debug 'nsis\x64\installer.nsi') -Destination $target -Force
        Copy-Item -LiteralPath (Join-Path $debug $exeName) -Destination $target -Force
        Write-Host "built $target"
    }
    exit 0
}

if ($BuildPrevious) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        $toolchain = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
        if (Test-Path -LiteralPath $toolchain) { $env:PATH = "$toolchain;$env:PATH" }
    }
    Section "Building the test installer $Previous from commit $PreviousCommit"
    $tree = if ($PreviousTree) { $PreviousTree } else { Join-Path ([IO.Path]::GetTempPath()) "tickpane-$Previous" }
    # A short target folder: a build inside a deep worktree makes paths longer than 260 characters.
    $previousTarget = Join-Path ([IO.Path]::GetTempPath()) "tp-$Previous-target"
    if (Test-Path -LiteralPath $tree) { throw "$tree is in the way; it must not exist yet." }
    & git -C $root worktree add --detach $tree $PreviousCommit
    if ($LASTEXITCODE -ne 0) { throw "git could not make a worktree of $PreviousCommit at $tree." }
    $link = Join-Path $tree 'node_modules'
    try {
        $treeVersion = (Get-Content -LiteralPath (Join-Path $tree 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
        if ($treeVersion -ne $Previous) { throw "Commit $PreviousCommit is version $treeVersion, not $Previous." }
        # The same packages as this tree's, which only changed versions since:
        # its own, or, for a worktree inside the main checkout (whose own
        # node_modules may be empty), the first folder above it that has them.
        $packages = $null
        for ($dir = $root; $dir; $dir = Split-Path -Parent $dir) {
            $candidate = Join-Path $dir 'node_modules'
            if (Test-Path -LiteralPath (Join-Path $candidate '.bin\tauri.cmd')) { $packages = $candidate; break }
        }
        if (-not $packages) { throw "No node_modules with the Tauri CLI in $root or a folder above it; run npm install." }
        New-Item -ItemType Junction -Path $link -Target $packages | Out-Null
        $log = Join-Path $logDir "build-previous-$Previous.txt"
        $env:TICKPANE_BUILT_IN_API_BASE = $mockBase
        $env:CARGO_TARGET_DIR = $previousTarget
        Push-Location $tree
        try {
            & npx tauri build --debug --config (Join-Path $tree 'tools\installer-test\tauri.test.json') *> $log
            $code = $LASTEXITCODE
        } finally {
            Pop-Location
            Remove-Item Env:\TICKPANE_BUILT_IN_API_BASE, Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        }
        if ($code -ne 0) { Get-Content -LiteralPath $log -Tail 30; throw "The build of $Previous failed; see $log." }
        $target = Join-Path $setupDir "previous-$Previous"
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        $debug = Join-Path $previousTarget 'debug'
        Copy-Item -LiteralPath (Join-Path $debug "bundle\nsis\$($product)_$($Previous)_x64-setup.exe") -Destination (Join-Path $target 'setup.exe') -Force
        Copy-Item -LiteralPath (Join-Path $debug 'nsis\x64\installer.nsi') -Destination $target -Force
        Copy-Item -LiteralPath (Join-Path $debug $exeName) -Destination $target -Force
        # The tests check the hooks it was made with after the worktree is gone.
        Copy-Item -LiteralPath (Join-Path $tree 'tools\installer-test\hooks.nsh') -Destination (Join-Path $target 'hooks.nsh') -Force
        Write-Host "built $target"
    } finally {
        # The link goes first and alone (a junction is removed without what it
        # points at), so that removing the worktree cannot reach this tree's packages.
        if (Test-Path -LiteralPath $link) { [IO.Directory]::Delete($link) }
        & git -C $root worktree remove --force $tree
        & git -C $root worktree prune
        if (Test-Path -LiteralPath $tree) { Remove-Item -LiteralPath $tree -Recurse -Force }
        if (Test-Path -LiteralPath $previousTarget) { Remove-Item -LiteralPath $previousTarget -Recurse -Force }
    }
    exit 0
}

if ($Cleanup) {
    Remove-TestTraces
    Write-Host 'Removed what the installer tests leave.'
    exit 0
}

Section 'Proving that the tests cannot reach the real Tickpane'
Assert-TestBuild $First
Assert-TestBuild $Second
$hasPrevious = Test-Path -LiteralPath (Join-Path $setupDir "previous-$Previous\setup.exe")
if ($hasPrevious) { Assert-TestBuild $Previous "previous-$Previous" }
Check "the tests install into $appDir, inside the project" ($appDir.StartsWith($root))
$before = Get-RealSetup
foreach ($item in $before.GetEnumerator()) { Note "$($item.Key): $($item.Value)" }
Remove-TestTraces

Start-Mock
[InstallerTests]::SaveCredential($tokenEntry, 'Todoist', 'test-token')
try {
    if (-not $PagesOnly) {
        Test-FreshInstall
        Test-Silent
        if ($hasPrevious) {
            Test-Update
            Test-UpdateUnconnected
        } else {
            Write-Host ''
            Write-Host "SKIP the update from ${Previous}: no test installer of it; run tools\installer-tests.ps1 -BuildPrevious first."
        }
    }
    if ($Gui -or $PagesOnly) {
        Remove-TestTraces
        [InstallerTests]::SaveCredential($tokenEntry, 'Todoist', 'test-token')
        Test-Pages
    }
} catch {
    $script:failed++
    Write-Host "FAIL stopped: $($_.Exception.Message)"
    Write-Host $_.InvocationInfo.PositionMessage
} finally {
    Section 'Cleaning up'
    Remove-TestTraces
    Stop-Mock
    $after = Get-RealSetup
    foreach ($item in $before.GetEnumerator()) {
        Check "unchanged: $($item.Key)" ($item.Value -eq $after[$item.Key]) "before: $($item.Value); after: $($after[$item.Key])"
    }
    Check 'no test entry is left' (-not (Test-Path -LiteralPath $uninstallKey) -and $null -eq (Get-Value $runKey $runValue) -and -not ((Get-CredentialNames) -contains $tokenEntry) -and -not ((Get-CredentialNames) -contains $notionTokenEntry) -and -not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry) -and -not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry))
}

Write-Host ''
if ($script:failed -gt 0) {
    Write-Host "$script:failed check(s) failed."
    exit 1
}
Write-Host 'All checks passed.'
exit 0

} finally {
    $testsMutex.ReleaseMutex()
    $testsMutex.Dispose()
}
