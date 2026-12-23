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
# sign-in. It installs into .installer-test\app in the project (the update
# tests into .installer-test\My Apps\Tickpane Installer Test, a path with spaces).
#
# Its updates go only to tools/mock-updates.mjs on $updateBase, which is built
# into the program too (TICKPANE_BUILT_IN_UPDATE_BASE, read by debug builds
# only), with the public half of a throwaway test key
# (TICKPANE_BUILT_IN_UPDATE_PUBKEY). -Build makes that key pair in
# .installer-test\update-key (git-ignored) with a random password kept only in
# memory, signs both setups and a small decoy file with it, and deletes the
# private key as soon as the builds are done (and on failure; -Cleanup deletes
# it too if a stopped run left it). It keeps the public key, the setups with
# their .sig files and the decoy's .sig in .installer-test\setup.
#
# -BuildPrevious builds the same address and that public key into the version
# the user has installed, so that it takes the setups -Build signed and can be
# seen updating itself. -Build therefore comes first; and as every -Build makes
# a new key pair, -BuildPrevious has to run again after one, or that version's
# update of itself is SKIPPED (the other tests of it do not need the key).
#
#   tools\installer-tests.ps1 -Build     builds the test installers 1.0.1 and
#                                        1.0.2, both signed for the updater as a
#                                        release is, a minute or two each
#   tools\installer-tests.ps1 -BuildPrevious [-PreviousTree <folder>]
#                                        after -Build, whose test key it needs:
#                                        builds the test installer of the version
#                                        the user has installed (1.0.0, from the
#                                        commit it was released from, 0f0101b) in
#                                        a detached git worktree with a target
#                                        folder of its own (a first build takes
#                                        several minutes), keeps the setup file in
#                                        .installer-test\setup and removes the
#                                        worktree and its target
#   tools\installer-tests.ps1            the silent tests: a truly fresh install (it
#                                        shows the first-start chooser), a first
#                                        install over a copy run from a build
#                                        folder, an upgrade,
#                                        the startup entry in each state,
#                                        --remove-token, uninstall; once
#                                        -BuildPrevious has run, an update over
#                                        the version the user has installed, and
#                                        that version updating itself through the
#                                        app, 1.0.0 -> 1.0.1; and
#                                        the updates: refused ones (a signature
#                                        of another file, a signature for another
#                                        version, a download outside the mock, a
#                                        downgrade), an update 1.0.1 -> 1.0.2
#                                        through the app (Settings' "Install and
#                                        restart": a passive setup with /UPDATE
#                                        and /R), and the setup run with /UPDATE
#                                        by hand, each keeping the startup entry
#                                        as it was (on, switched off, absent).
#                                        A passive setup shows a progress
#                                        window, so those steps wait for the PC
#                                        to be unused for a minute (a few
#                                        minutes at most) and are SKIPPED if not
#   tools\installer-tests.ps1 -Gui       also clicks through the installer's and
#                                        the uninstaller's pages, found with UI
#                                        Automation; their windows show on screen
#                                        and take the keyboard, so it skips them
#                                        if the PC was used in the last minute
#   tools\installer-tests.ps1 -PagesOnly the pages without the silent tests
#   tools\installer-tests.ps1 -Cleanup   removes what the tests leave, and nothing else
#
# Before anything it checks, from what was built, that the installers are the
# test build (the mock API's and the mock update server's addresses and the
# test key built in), and notes the real startup entry, the real uninstall entry, which
# real token entries there are (Todoist's, Notion's, Google's and Microsoft's) and the
# running copies of the real program; at the end it checks that they are as
# they were. It removes what it made, the mock Notion, Google and Microsoft
# entries, the mock update server and its folder, the update's setup left in
# the temporary folder and the custom install folder included. A silent install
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
    [string]$First = '1.0.1',
    [string]$Second = '1.0.2',
    # A version nobody builds, newer than both: announced with $Second's setup,
    # whose signature is for $Second, it must be refused.
    [string]$Unbuilt = '1.0.3',
    # The version the user has installed, built from the commit it was released
    # from, which $First must update without losing the setup. It has to be
    # 1.0.0 or later, the first that can update itself: that is tested too.
    [string]$Previous = '1.0.0',
    [string]$PreviousCommit = '0f0101b',
    # Where -BuildPrevious puts the worktree; a folder that does not exist yet.
    [string]$PreviousTree = '',
    [int]$CdpPort = 9222
)

$ErrorActionPreference = 'Stop'

# The update tests rely on this order, so a release that moves the versions on
# has to move all four: with $Unbuilt left behind, the update that must be
# refused would be a good one.
if (-not ([version]$Previous -lt [version]$First -and [version]$First -lt [version]$Second -and [version]$Second -lt [version]$Unbuilt)) {
    throw "The versions have to go up from -Previous ($Previous) over -First ($First) and -Second ($Second) to -Unbuilt ($Unbuilt)."
}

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
# Where tools/mock-updates.mjs listens in the update tests; the test build has
# this address built in as its only update server (a debug build never asks
# GitHub). Outside the rig's port blocks; checked free before the mock starts.
$updateBase = 'http://127.0.0.1:8797'
# Ports that nothing serves, for the download address outside the mock: a
# listener that accepts nothing waits on the first free one, so that any
# attempt to fetch from it would show.
$trapPorts = 8799, 8800, 8801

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
# The update tests install here, chosen with /D= as a user would on the folder
# page; an update is not told the folder and must find it again.
$customDir = Join-Path $work 'My Apps\Tickpane Installer Test'
$customProgram = Join-Path $customDir $exeName
# The throwaway test key pair, made by -Build and deleted when it is done
# (only the public half is kept, as $publicKeyFile).
$keyDir = Join-Path $work 'update-key'
$keyFile = Join-Path $keyDir 'test.key'
$publicKeyFile = Join-Path $setupDir 'test.key.pub'
# A small file signed with the test key: its signature is good, but for this
# file only (the bad-signature test).
$decoyDir = Join-Path $setupDir 'decoy'
$decoyFile = Join-Path $decoyDir 'decoy.bin'
# What the mock update server serves: one version's setup and its signature
# (Get-UpdateSetupName), and the decoy's signature.
$updatesDir = Join-Path $work 'updates'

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
# When the last update check got an answer, and the last version announced (since 1.0.0).
$updateRecordFile = Join-Path $env:LOCALAPPDATA "$identifier\mock\updates.json"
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

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    static extern int RegOpenKeyExW(IntPtr key, string subKey, uint options, int access, out IntPtr result);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    static extern int RegQueryInfoKeyW(IntPtr key, IntPtr className, IntPtr classLength, IntPtr reserved,
        IntPtr subKeys, IntPtr maxSubKeyLength, IntPtr maxClassLength, IntPtr values, IntPtr maxValueNameLength,
        IntPtr maxValueLength, IntPtr securityDescriptor, out long lastWriteTime);
    [DllImport("advapi32.dll")] static extern int RegCloseKey(IntPtr key);
    // When a key under HKEY_CURRENT_USER (as this shell sees it) was last
    // written: any value set or removed in it moves this on. A FILETIME, or -1.
    public static long KeyWritten(string subKey) {
        IntPtr key;
        if (RegOpenKeyExW(new IntPtr(unchecked((int)0x80000001)), subKey, 0, 0x20019, out key) != 0) return -1; // KEY_READ
        try {
            long written;
            return RegQueryInfoKeyW(key, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero,
                IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, out written) == 0 ? written : -1;
        } finally {
            RegCloseKey(key);
        }
    }
}
'@

# ------------------------------------------------------------------ helpers

$script:failed = 0
$script:passed = 0
$script:skipped = 0

function Section([string]$title) { Write-Host ''; Write-Host "== $title" }
function Note([string]$text) { Write-Host "     $text" }
# A step that could not run here and now (not a pass).
function Skip([string]$what, [string]$why) {
    $script:skipped++
    Write-Host "SKIP ${what}: $why"
}
function Check([string]$what, [bool]$ok, $detail = $null) {
    if ($ok) {
        $script:passed++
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

# The mock update server's address, built into a program that can check for
# updates (since 1.0.0): a debug build asks nobody else.
function Test-UpdateBaseBuiltIn([string]$file) {
    [IO.File]::ReadAllText($file, [Text.Encoding]::Latin1).Contains($updateBase)
}

# That address and the test key's public half: the program takes a setup signed
# with this test key, and no other.
function Test-UpdateBuiltIn([string]$file, [string]$publicKey) {
    $text = [IO.File]::ReadAllText($file, [Text.Encoding]::Latin1)
    $text.Contains($updateBase) -and $publicKey.Length -gt 40 -and $text.Contains($publicKey)
}

# What would point a program somewhere, or sign with a key: the copies must
# find the mocks by themselves, and no setup or copy gets a signing key.
$pointerNames = @(
    'TICKPANE_API_BASE', 'TICKPANE_BUILT_IN_API_BASE', 'TICKPANE_NOTION_API_BASE', 'TICKPANE_BUILT_IN_NOTION_API_BASE',
    'TICKPANE_GOOGLE_API_BASE', 'TICKPANE_BUILT_IN_GOOGLE_API_BASE', 'TICKPANE_MICROSOFT_API_BASE', 'TICKPANE_BUILT_IN_MICROSOFT_API_BASE',
    'TICKPANE_UPDATE_BASE', 'TICKPANE_BUILT_IN_UPDATE_BASE', 'TICKPANE_UPDATE_PUBKEY', 'TICKPANE_BUILT_IN_UPDATE_PUBKEY',
    'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'TAURI_SIGNING_PRIVATE_KEY_PATH',
    'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS', 'TICKPANE_PIN', 'TICKPANE_BACKDROP')
function Clear-Pointers([System.Diagnostics.ProcessStartInfo]$start) {
    foreach ($name in $pointerNames) {
        [void]$start.Environment.Remove($name)
    }
}

# The variables a build reads its built-in addresses and its signing key from,
# out of this process once a build no longer needs them.
function Clear-BuildVariables {
    foreach ($name in 'TICKPANE_BUILT_IN_API_BASE', 'TICKPANE_BUILT_IN_NOTION_API_BASE', 'TICKPANE_BUILT_IN_GOOGLE_API_BASE', 'TICKPANE_BUILT_IN_MICROSOFT_API_BASE',
        'TICKPANE_BUILT_IN_UPDATE_BASE', 'TICKPANE_BUILT_IN_UPDATE_PUBKEY',
        'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'TAURI_SIGNING_PRIVATE_KEY_PATH') {
        Remove-Item "Env:\$name" -ErrorAction SilentlyContinue
    }
}

# The throwaway test key pair. Its password was only ever in memory.
function Remove-TestKey {
    if (Test-Path -LiteralPath $keyDir) {
        Remove-Item -LiteralPath $keyDir -Recurse -Force
        if (Test-Path -LiteralPath $keyDir) { throw "Could not delete the test key in $keyDir." }
        Write-Host "deleted the test key pair's private key in $keyDir (its password was only in this process's memory)"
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

# The data and sync status of a running copy, of this tree's version or of
# $Previous: the bundle of the first shown source, the only one while one
# source is shown.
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

function Test-Installed([string]$version, [string]$dir = $appDir) {
    $installed = Join-Path $dir $exeName
    Check "the program is in $dir" (Test-Path -LiteralPath $installed)
    Check 'and so is the uninstaller' (Test-Path -LiteralPath (Join-Path $dir 'uninstall.exe'))
    Check "the installed program has the mock API's address built in" ((Test-Path -LiteralPath $installed) -and (Test-MockBuiltIn $installed))
    $fileVersion = if (Test-Path -LiteralPath $installed) { (Get-Item -LiteralPath $installed).VersionInfo.ProductVersion } else { '' }
    Check "the program is version $version" ("$fileVersion" -like "$version*") $fileVersion
    $entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
    Check "Windows lists `"$product`" $version among the installed apps" ($null -ne $entry -and $entry.DisplayName -eq $product -and $entry.DisplayVersion -eq $version) "$($entry.DisplayName) $($entry.DisplayVersion)"
    Check "published by $publisher, installed in that folder" ($null -ne $entry -and $entry.Publisher -eq $publisher -and $entry.InstallLocation -eq "`"$dir`"") "$($entry.Publisher), $($entry.InstallLocation)"
    $target = Get-ShortcutTarget $shortcut
    Check 'a Start menu shortcut starts it' ($target -eq $installed) $target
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
    # Since 1.0.0 a copy checks for updates: a test build's go to the mock update server only.
    if ($earlier) {
        # Which test key it has decides only whether it can be seen updating
        # itself, which is looked at before the tests.
        $facts["and $updateBase (the mock update server) built in, so it checks for updates there and nowhere else"] = (Test-UpdateBaseBuiltIn $built)
    } else {
        $publicKey = if (Test-Path -LiteralPath $publicKeyFile) { (Get-Content -LiteralPath $publicKeyFile -Raw).Trim() } else { '' }
        $facts["and $updateBase (the mock update server) and the test key's public half ($publicKeyFile) built in, so it checks for updates there and nowhere else"] = (Test-UpdateBuiltIn $built $publicKey)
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
            ($_.Name -like 'Un_*.exe' -and $_.CommandLine -and ($_.CommandLine.Contains($appDir) -or $_.CommandLine.Contains($customDir))) -or
            # The update's setup, which the app writes to the temporary folder and starts.
            ($_.Name -like "$product-*-installer*.exe") -or
            # The mock update server these tests start, serving their folder.
            ($_.Name -eq 'node.exe' -and $_.CommandLine -and $_.CommandLine.Contains('mock-updates.mjs') -and $_.CommandLine.Contains($updatesDir)))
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
    foreach ($dir in $appDir, $oldDir, $defaultDir, (Split-Path -Parent $customDir), $updatesDir) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
    # Where the updater put the setup it downloaded: "<product>-<version>-updater-<random>"
    # in the temporary folder, which it keeps.
    foreach ($dir in Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Directory -Filter "$product-*-updater-*" -ErrorAction SilentlyContinue) {
        Remove-Item -LiteralPath $dir.FullName -Recurse -Force -ErrorAction SilentlyContinue
    }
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

# ------------------------------------------------------------------ updates

# The startup entry and Windows' note about it as this shell sees them (where
# the tests and the setups they start write), when their keys were last
# written (any value set or removed there moves that on), and the same entry
# as WMI reads the registry outside this shell's copy of it. An update must
# change none of it.
function Get-StartupState {
    $note = Get-Value $approvedKey $runValue
    [ordered]@{
        "the Run value `"$runValue`"" = "$(Get-Value $runKey $runValue)"
        "Windows' note about it (StartupApproved)" = if ($null -eq $note) { '' } else { @($note) -join ',' }
        'the time the Run key was last written' = "$([InstallerTests]::KeyWritten(($runKey -replace '^HKCU:\\', '')))"
        "the time the note's key was last written" = "$([InstallerTests]::KeyWritten(($approvedKey -replace '^HKCU:\\', '')))"
        'the Run value as WMI reads the registry' = "$(Get-RealValue $runKey $runValue)"
        "Windows' note as WMI reads it" = ((Get-RealValue $approvedKey $runValue -Binary) -join ',')
    }
}

function Check-StartupKept($before, [string]$how) {
    $after = Get-StartupState
    foreach ($item in $before.GetEnumerator()) {
        $shown = if ($item.Value -eq '') { 'none' } else { $item.Value }
        Check "$how left $($item.Key) as it was ($shown)" ($item.Value -eq $after[$item.Key]) "before: $($item.Value); after: $($after[$item.Key])"
    }
}

# Whether nobody has used this PC for a minute, waiting a few minutes at most
# for that: a passive setup shows its progress window on screen. Marks the
# step SKIPPED if not.
function Wait-Idle([string]$what) {
    if ([InstallerTests]::IdleSeconds() -ge 60) { return $true }
    Note "waiting for this PC to be unused for a minute before $what (it was used $([int][InstallerTests]::IdleSeconds()) s ago)"
    $end = (Get-Date).AddMinutes(3)
    while ((Get-Date) -lt $end) {
        Start-Sleep -Seconds 5
        if ([InstallerTests]::IdleSeconds() -ge 60) { return $true }
    }
    Skip $what "this PC was used $([int][InstallerTests]::IdleSeconds()) s ago, and a passive setup shows its progress window on screen"
    $false
}

function Test-PortFree([int]$port) {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $port)
    try { $listener.Start(); $true } catch { $false } finally { try { $listener.Stop() } catch { } }
}

function Restart-Mock {
    Stop-Mock
    [void](Wait-Until { try { Invoke-RestMethod "$mockBase/control/state" -TimeoutSec 1 | Out-Null; $false } catch { $true } } 10)
    Start-Mock
}

# The name a version's setup has on the mock update server: a plain one, as
# the app downloads no other.
function Get-UpdateSetupName([string]$version) { "TickpaneInstallerTest_$($version)_x64-setup.exe" }

# tools/mock-updates.mjs on the address built into the test builds, serving
# $version's setup, its signature and the decoy's signature.
function Start-UpdateMock([string]$version) {
    $port = ([uri]$updateBase).Port
    if (-not (Test-PortFree $port)) { throw "Port $port, which the test build has built in for the mock update server, is taken. Free it first." }
    New-Item -ItemType Directory -Force -Path $updatesDir | Out-Null
    $served = Join-Path $updatesDir (Get-UpdateSetupName $version)
    Copy-Item -LiteralPath (Join-Path $setupDir "$version\setup.exe") -Destination $served -Force
    Copy-Item -LiteralPath (Join-Path $setupDir "$version\setup.exe.sig") -Destination "$served.sig" -Force
    Copy-Item -LiteralPath "$decoyFile.sig" -Destination (Join-Path $updatesDir 'decoy.bin.sig') -Force
    $script:updateMockOut = Join-Path $logDir "mock-updates-$version.out.txt"
    $script:updateMock = Start-Process -FilePath node -NoNewWindow -PassThru `
        -ArgumentList @("`"$(Join-Path $PSScriptRoot 'mock-updates.mjs')`"", $port, "`"$updatesDir`"") `
        -RedirectStandardOutput $script:updateMockOut -RedirectStandardError (Join-Path $logDir "mock-updates-$version.err.txt")
    $up = Wait-Until { try { Invoke-RestMethod "$updateBase/control/state" -TimeoutSec 2 | Out-Null; $true } catch { $false } } 15
    if (-not $up) { throw 'The mock update server did not start.' }
    Note "the mock update server answers at $updateBase, serving the $version setup from $updatesDir"
}

function Stop-UpdateMock {
    if ($script:updateMock -and -not $script:updateMock.HasExited) {
        Stop-Process -Id $script:updateMock.Id -Force
        # The next one needs its port, and its folder goes below.
        [void]$script:updateMock.WaitForExit(5000)
    }
    $script:updateMock = $null
    Remove-Item -LiteralPath $updatesDir -Recurse -Force -ErrorAction SilentlyContinue
}

# Sets what the mock update server announces (see its controls).
function Set-Release([string]$query) {
    [void](Invoke-RestMethod "$updateBase/control/$query" -TimeoutSec 5)
}

# What the app asked the mock update server, the tests' own controls left out.
function Get-UpdateRequests {
    @((Invoke-RestMethod "$updateBase/control/log" -TimeoutSec 5).requests | Where-Object { $_ -and $_.path -notlike '/control/*' })
}

function Get-FileRequestCount { @(Get-UpdateRequests | Where-Object { $_.path -like '/files/*' }).Count }
function Get-ManifestRequestCount { @(Get-UpdateRequests | Where-Object { $_.path -eq '/latest.json' }).Count }

# "Install and restart" as Settings' button asks for it, without waiting for
# the answer: when the update goes ahead, the copy ends and never gives one.
function Start-Install {
    [void](Invoke-Page "(window.__installerTestsInstall = window.__TAURI_INTERNALS__.invoke('install_update', {}).then(() => 'installed', (error) => 'refused: ' + error), 'asked')")
}

# The answer to Start-Install once there is one (a refusal), or $null.
function Get-InstallAnswer([double]$seconds = 120) {
    $script:installAnswer = $null
    [void](Wait-Until {
        $script:installAnswer = try { Invoke-Page "Promise.race([window.__installerTestsInstall, new Promise((done) => setTimeout(() => done(null), 1000))])" } catch { $null }
        $null -ne $script:installAnswer
    } $seconds)
    $script:installAnswer
}

# When the mock Todoist was told that a task is done, or $null.
function Get-CloseTime([string]$id) {
    foreach ($entry in @(Invoke-RestMethod "$mockBase/control/log")) {
        if ($null -eq $entry) { continue }
        foreach ($command in @($entry.body.commands)) {
            if ($command.type -eq 'item_close' -and $command.args.id -eq $id) {
                if ($entry.at -is [DateTime]) { return $entry.at.ToLocalTime() }
                return [DateTimeOffset]::Parse("$($entry.at)").LocalDateTime
            }
        }
    }
    $null
}

# The copy started before a refused update still runs, the same process, idle
# again; $First is still installed; no setup was started.
function Check-NotInstalled([string]$label, [int]$copyId) {
    $copies = @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $customProgram })
    $fileVersion = (Get-Item -LiteralPath $customProgram).VersionInfo.ProductVersion
    $entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
    $state = Invoke-Backend 'get_update_state'
    # Named after the version announced, whichever that was.
    $setups = @(Get-Process -Name "$product-*-installer" -ErrorAction SilentlyContinue).Count
    Check "$label the copy still runs (the same process) and is idle again, $First is still installed, and no setup was started" ($copies.Count -eq 1 -and $copies[0].ProcessId -eq $copyId -and "$fileVersion" -like "$First*" -and $entry.DisplayVersion -eq $First -and $state.phase -eq 'idle' -and $setups -eq 0) "copies $($copies.Count), program $fileVersion, listed $($entry.DisplayVersion), phase $($state.phase), setups $setups"
}

# When the updater last had an answer, and the version it announced last
# (updates.json, which it keeps for itself).
function Get-UpdateRecord {
    if (-not (Test-Path -LiteralPath $updateRecordFile)) { return 'none' }
    $record = Get-Content -LiteralPath $updateRecordFile -Raw | ConvertFrom-Json
    "last check $($record.lastCheckedMs), announced $($record.announcedVersion)"
}

# A copy as a user has it, about to update itself to $to: $version's setup (the
# one in $folder) installed into the folder with spaces, told it with /D=; the
# startup entry starting it, on or switched off as the first byte of Windows'
# note, $noteByte, says (see Set-Note); connected to the mock Todoist, with the
# opacity changed. The mock update server serves $to's setup by then; the caller
# stops it. Returns the copy's process and what its update must leave as it is,
# for Update-ThroughApp.
function Start-CopyToUpdate([string]$version, [string]$folder, [string]$to, [byte]$noteByte, [int]$opacity, [string]$log) {
    Remove-TestTraces
    # A fresh mock Todoist, so that the task ticked below is open.
    Restart-Mock
    $code = Invoke-Setup $folder "/S /D=$customDir"
    Check "the $version installer finishes, told the folder with /D=" ($code -eq 0) "exit code $code"
    Test-Installed $version $customDir
    Check "the installed program has the mock update server's address and the test key built in" (Test-UpdateBuiltIn $customProgram $script:publicKey)
    Check "the installer noted the folder for the next install" ((Get-Value $locationKey '(default)') -eq $customDir) (Get-Value $locationKey '(default)')
    # As a user who switched it off in Task Manager has it, the entry is there
    # and Windows' note says off; as one who did not, the note says on.
    $wanted = if ($noteByte % 2 -eq 1) {
        @{ Note = 'switched off (an odd first byte)'; State = 'disabled'; Says = "Windows' list has the entry switched off" }
    } else {
        @{ Note = 'on (an even first byte)'; State = 'on'; Says = 'Windows starts this copy at sign-in' }
    }
    Set-Entry $customProgram
    Set-Note $noteByte
    $startup = Get-StartupState
    foreach ($item in $startup.GetEnumerator()) { Note "before: $($item.Key): $($item.Value)" }
    Check "before: the entry starts the installed copy, and Windows' note says it is $($wanted.Note)" ($startup[0] -eq "`"$customProgram`"" -and $startup[1] -like "$noteByte,*") "$($startup[0]); $($startup[1])"
    Check 'before: no desktop shortcut' (-not (Test-Path -LiteralPath $desktopShortcut))

    Start-UpdateMock $to
    Start-Copy $customProgram $log -Cdp
    Wait-Page
    $copyId = @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $customProgram })[0].ProcessId
    # No automatic check: the steps below decide what is announced and when.
    $state = Invoke-Backend 'set_check_for_updates' '{ on: false }'
    Check "the copy checks for updates against the mock update server only, as version $version" ($state.canCheck -and $state.mock -and $state.currentVersion -eq $version -and -not $state.automatic) "canCheck $($state.canCheck), mock $($state.mock), $($state.currentVersion), automatic $($state.automatic), $($state.cannotCheckReason)"
    $ui = Invoke-Backend 'get_ui_state'
    Check 'the copy uses the mock API and its token entry, with none saved' ($ui.mockApi -and $ui.tokenEntry -eq $tokenEntry -and -not ((Get-CredentialNames) -contains $tokenEntry)) "mockApi $($ui.mockApi), $($ui.tokenEntry)"
    $answer = Invoke-Page "window.__TAURI_INTERNALS__.invoke('connect_todoist', { token: 'test-token' }).then(() => 'connected', (error) => 'refused: ' + error)"
    Check 'connecting it to the mock Todoist works' ($answer -eq 'connected') $answer
    [void](Invoke-Backend 'set_opacity' "{ opacity: $opacity, keep: true }")
    $autostart = Invoke-Backend 'get_autostart'
    Check "its settings screen says $($wanted.Says)" ($autostart.state -eq $wanted.State -and $autostart.entry -eq $runValue) "$($autostart.state), $($autostart.entry)"
    Check 'it has cached its tasks' (Wait-Until { Test-Path -LiteralPath $cacheFile } 20)
    [pscustomobject]@{
        Version = $version
        Id = $copyId
        Log = $log
        Startup = $startup
        Autostart = $wanted
        Opacity = $opacity
        TokenWritten = [InstallerTests]::CredentialWritten($tokenEntry)
    }
}

# The update itself, by the copy Start-CopyToUpdate returned: Check now finds
# $to, a task is ticked off, and "Install and restart" goes through the app.
# Then what that must have done, and what it must have left as it was. Returns
# whether it ran: while the PC is in use it is SKIPPED, and the copy closed.
function Update-ThroughApp($copy, [string]$to) {
    $from = $copy.Version
    Section "The update from $from to $to through the app: Check now, then Install and restart"
    if (-not (Wait-Idle "the update from $from to $to through the app")) {
        Stop-Copy $customProgram
        return $false
    }
    Set-Release "release?version=$to&file=$(Get-UpdateSetupName $to)&notes=$([uri]::EscapeDataString('Installer test release.'))"
    $state = Invoke-Backend 'check_for_update'
    Check "Check now finds $to, with its notes" ($state.update.version -eq $to -and $state.update.notes -eq 'Installer test release.' -and $null -eq $state.lastError) "$($state.update.version), $($state.update.notes), $($state.lastError)"
    $record = Get-UpdateRecord
    $ticked = Tick 'Renew passport'
    Start-Install
    # The copy downloads the setup, has it checked, does its exit work,
    # starts the setup (passive) and ends; the setup installs and starts
    # the updated copy (/R).
    $setupProcess = "$product-$to-installer"
    $setup = $null
    $copyGone = $null
    $syncs = 0
    $end = (Get-Date).AddMinutes(3)
    while ((Get-Date) -lt $end) {
        if (-not $copyGone -and -not (Get-Process -Id $copy.Id -ErrorAction SilentlyContinue)) {
            $copyGone = Get-Date
            $syncs = Get-MockSyncCount
        }
        $running = @([System.Diagnostics.Process]::GetProcessesByName($setupProcess))
        if ($running.Count -gt 0 -and $null -eq $setup) {
            $setup = Get-CimInstance Win32_Process -Filter "ProcessId=$($running[0].Id)" -ErrorAction SilentlyContinue
        }
        $listed = (Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue).DisplayVersion
        $restarted = @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $customProgram -and $_.ProcessId -ne $copy.Id })
        if ($copyGone -and $running.Count -eq 0 -and $listed -eq $to -and $restarted.Count -gt 0) { break }
        Start-Sleep -Milliseconds 100
    }
    # A copy that is still there refused the update, and says why.
    $refusal = if ($null -eq $copyGone) { Get-InstallAnswer 5 } else { $null }
    Check 'the copy ended by itself once the setup was started' ($null -ne $copyGone) $refusal
    if ($null -ne $setup) {
        Note "the setup: $($setup.ExecutablePath)"
        Note "started as: $($setup.CommandLine)"
        $arguments = " $($setup.CommandLine) "
        Check 'the setup was started passive, in update mode, to start Tickpane again (/P /UPDATE /R)' ($arguments -match '\s/P\s' -and $arguments -match '\s/UPDATE\s' -and $arguments -match '\s/R\s') $setup.CommandLine
    } else {
        Note 'the setup ran too briefly to be seen; what it did is checked below'
    }
    Check "the setup finished and Windows lists $to" ((Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue).DisplayVersion -eq $to)
    Test-Installed $to $customDir
    Check "the update went into the same folder, which it was not told: nothing in the installer's default folder or in $appDir" (-not (Test-Path -LiteralPath $defaultDir) -and -not (Test-Path -LiteralPath $program))
    Check 'the note of the folder still names it' ((Get-Value $locationKey '(default)') -eq $customDir) (Get-Value $locationKey '(default)')
    $restarted = @(Get-TestCopies | Where-Object { $_.ExecutablePath -eq $customProgram -and $_.ProcessId -ne $copy.Id })
    Check "the setup started the updated copy again (/R), from $customDir" ($restarted.Count -eq 1) "$($restarted.Count) copies"
    if ($restarted.Count -gt 0) {
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($restarted[0].ParentProcessId)" -ErrorAction SilentlyContinue
        Note "it was started by $(if ($parent) { $parent.Name } else { 'a program that has ended' })"
    }
    # A ticked task waits five seconds for Undo before it is sent; the
    # mock's own log says when it came.
    $closed = Get-CloseTime 't1'
    if ($null -eq $closed) {
        Check 'the task ticked a moment before the install was sent to the mock Todoist' $false
    } else {
        $seconds = ($closed - $ticked).TotalSeconds
        Check ("the task ticked a moment before the install reached the mock {0:N1} s after the tick, before its 5 s for Undo were up: the exit work sent it on the way out" -f $seconds) ($seconds -lt 4.5) ("{0:N1} s" -f $seconds)
        if ($null -ne $setup) {
            Check ("and before the setup started ({0:N1} s later): the exit work ran first" -f ($setup.CreationDate - $closed).TotalSeconds) ($closed -lt $setup.CreationDate) ("sent {0:HH:mm:ss.fff}, setup started {1:HH:mm:ss.fff}" -f $closed, $setup.CreationDate)
        }
    }
    Check-StartupKept $copy.Startup 'the update through the app'
    Check 'no desktop shortcut was made (none was there)' (-not (Test-Path -LiteralPath $desktopShortcut))
    $settings = if (Test-Path -LiteralPath $settingsFile) { Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json } else { $null }
    Check "the settings are kept (opacity $($copy.Opacity), automatic update checks off)" ($null -ne $settings -and $settings.opacity -eq $copy.Opacity -and $settings.checkForUpdates -eq $false) "$($settings.opacity), $($settings.checkForUpdates)"
    Check 'the cached tasks are kept' (Test-Path -LiteralPath $cacheFile)
    $recordNow = Get-UpdateRecord
    Check "the updater's own record is kept (updates.json: $record)" ($record -ne 'none' -and $recordNow -eq $record) $recordNow
    Check 'the token entry was not rewritten' ([InstallerTests]::CredentialWritten($tokenEntry) -eq $copy.TokenWritten)
    Check 'the updated copy talks to the mock API by itself' (Wait-Until { (Get-MockSyncCount) -gt $syncs } 40)
    $page = Wait-Until { try { @(Invoke-RestMethod "http://127.0.0.1:$CdpPort/json/list" -TimeoutSec 2 | Where-Object { $_.type -eq 'page' -and $_.url -notmatch 'quick-add|settings' }).Count -gt 0 } catch { $false } } 15
    if (-not $page) {
        Note 'no DevTools port of the updated copy answers, so it is started once more with one, for its page to be asked'
        Stop-Copy $customProgram
        Start-Copy $customProgram "$($copy.Log)-updated" -Cdp
    }
    Wait-Page
    $state = Invoke-Backend 'get_update_state'
    Check "the updated copy is version $to and has nothing more to install" ($state.currentVersion -eq $to -and $null -eq $state.update -and $state.phase -eq 'idle') "$($state.currentVersion), $($state.update.version), $($state.phase)"
    $ui = Invoke-Backend 'get_ui_state'
    Check 'it runs with the settings kept and still connected to the mock Todoist' ($ui.opacity -eq $copy.Opacity -and $ui.mockApi -and $ui.source.connected) "opacity $($ui.opacity), connected $($ui.source.connected)"
    $data = Get-ShownBundle
    Check 'and shows its tasks, the token still accepted' ($data.status.auth -eq 'ok' -and $data.status.hasSnapshot -and @($data.data.tasks).Count -gt 0) "$($data.status.auth), snapshot $($data.status.hasSnapshot), $(@($data.data.tasks).Count) tasks"
    $autostart = Invoke-Backend 'get_autostart'
    Check "its settings screen still says $($copy.Autostart.Says)" ($autostart.state -eq $copy.Autostart.State) $autostart.state
    Stop-Copy $customProgram
    $left = @(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Directory -Filter "$product-*-updater-*" -ErrorAction SilentlyContinue)
    Note "the updater left the setup it started in $(@($left | ForEach-Object { $_.FullName }) -join ', '); the clean-up removes it"
    $true
}

# What the app asked the mock update server since that was started: nothing but
# latest.json and $to's setup, the setup $fetches times ($why), and nothing about
# the user in the headers.
function Check-UpdateRequests([string]$to, [int]$fetches, [string]$why) {
    Section 'What the app asked the mock update server, over all of this'
    $file = "/files/$(Get-UpdateSetupName $to)"
    $requests = @(Get-UpdateRequests)
    foreach ($request in $requests) {
        $headers = @($request.headers.PSObject.Properties | ForEach-Object { "$($_.Name): $($_.Value)" }) -join '; '
        Note ("{0:HH:mm:ss.fff} {1} {2}  [{3}]" -f ([DateTime]$request.time).ToLocalTime(), $request.method, $request.path, $headers)
    }
    $expected = '/latest.json', $file
    Check "only GET /latest.json and GET $file" ($requests.Count -gt 0 -and @($requests | Where-Object { $_.method -ne 'GET' -or $expected -notcontains $_.path }).Count -eq 0)
    $transport = 'accept-encoding', 'connection'
    $other = @($requests | ForEach-Object { $_.headers.PSObject.Properties.Name } | Where-Object { @('host', 'user-agent', 'accept') + $transport -notcontains $_ } | Select-Object -Unique)
    Check 'with no headers but host, user-agent and accept (and transport ones: accept-encoding, connection)' ($other.Count -eq 0) ($other -join ', ')
    Check "every one with User-Agent tauri-plugin-updater/2.12.0 and Host $(([uri]$updateBase).Authority)" (@($requests | Where-Object { $_.headers.'user-agent' -ne 'tauri-plugin-updater/2.12.0' -or $_.headers.host -ne ([uri]$updateBase).Authority }).Count -eq 0)
    Check 'latest.json asked for as application/json, the setup as application/octet-stream' (@($requests | Where-Object { ($_.path -eq '/latest.json' -and $_.headers.accept -ne 'application/json') -or ($_.path -like '/files/*' -and $_.headers.accept -ne 'application/octet-stream') }).Count -eq 0)
    $fetched = Get-FileRequestCount
    Check "the setup was fetched $(if ($fetches -eq 1) { 'once' } else { "$fetches times" }): $why" ($fetched -eq $fetches) "$fetched"
}

# An update through the app, as a user makes one: "Check now" in Settings
# (check_for_update) finds it, "Install and restart" (install_update) installs
# it. First the updates it must refuse, then the real one.
function Test-AppUpdate {
    Section "Updates through the app: $First installed into a folder with spaces in its path, the startup entry switched off in Task Manager"
    $setupName = Get-UpdateSetupName $Second
    $trap = $null
    try {
        $copy = Start-CopyToUpdate -version $First -folder $First -to $Second -noteByte 3 -opacity 37 -log 'update-before'

        Section "Refused updates: each leaves the copy running and $First installed"
        Set-Release "release?version=$Second&file=$setupName&sig=decoy.bin.sig"
        $state = Invoke-Backend 'check_for_update'
        Check "(a) $Second announced with the signature of another file (the decoy, signed with the same test key): Check now finds $Second" ($state.update.version -eq $Second -and $null -eq $state.lastError) "$($state.update.version), $($state.lastError)"
        Start-Install
        $answer = Get-InstallAnswer
        Check "and Install refuses it: `"The update's signature did not match. Nothing was installed.`"" ($answer -eq "refused: The update's signature did not match. Nothing was installed.") $answer
        Check-NotInstalled '(a)' $copy.Id

        Set-Release "release?version=$Unbuilt&file=$setupName"
        $state = Invoke-Backend 'check_for_update'
        Check "(b) $Unbuilt announced, pointing at the $Second setup and its own signature: Check now finds $Unbuilt" ($state.update.version -eq $Unbuilt -and $null -eq $state.lastError) "$($state.update.version), $($state.lastError)"
        Start-Install
        $answer = Get-InstallAnswer
        Check "and Install refuses it, the signature being made for ${Second}: `"The update is for version $Unbuilt, but its signature is for $Second. Nothing was installed.`"" ($answer -eq "refused: The update is for version $Unbuilt, but its signature is for $Second. Nothing was installed.") $answer
        Check-NotInstalled '(b)' $copy.Id

        Set-Release 'none'
        $state = Invoke-Backend 'check_for_update'
        Check 'with nothing announced (204), Check now offers no update' ($null -eq $state.update -and $null -eq $state.lastError) "$($state.update.version), $($state.lastError)"
        $trapPort = @($trapPorts | Where-Object { Test-PortFree $_ })[0]
        if ($null -eq $trapPort) { throw "None of the ports $($trapPorts -join ', ') is free for the download address outside the mock." }
        $trap = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, $trapPort)
        $trap.Start()
        $outside = "http://127.0.0.1:$trapPort/x.exe"
        $files = Get-FileRequestCount
        Set-Release ("release?version=$Second&file=$setupName&url=" + [uri]::EscapeDataString($outside))
        $state = Invoke-Backend 'check_for_update'
        Check "(c) $Second announced with a download at $outside, outside the mock: Check now offers no update, and says why" ($null -eq $state.update -and $state.lastError -eq 'The update information points to a download outside the mock update server, so Tickpane did not use it. Nothing was installed.') "$($state.update.version), $($state.lastError)"
        Start-Install
        $answer = Get-InstallAnswer
        Check 'and Install has nothing to install' ($answer -eq 'refused: No update has been found since Tickpane started. Check for updates first.') $answer
        Start-Sleep -Seconds 1
        Check "nothing was fetched: no connection reached $outside (a listener that accepts nothing waits there), and no file was asked of the mock" (-not $trap.Pending() -and (Get-FileRequestCount) -eq $files) "pending $($trap.Pending()), file requests $files -> $(Get-FileRequestCount)"
        $trap.Stop()
        $trap = $null
        Check-NotInstalled '(c)' $copy.Id

        $files = Get-FileRequestCount
        $manifests = Get-ManifestRequestCount
        Set-Release "release?version=$Previous&file=$setupName"
        $state = Invoke-Backend 'check_for_update'
        Check "(d) the refused downgrade: with $Previous announced (an older version, the setup and signature of $Second), Check now offers no update" ($null -eq $state.update -and $null -eq $state.lastError) "$($state.update.version), $($state.lastError)"
        Set-Release "release?version=$First&file=$setupName"
        $state = Invoke-Backend 'check_for_update'
        Check "and with $First announced, the version installed, none either" ($null -eq $state.update -and $null -eq $state.lastError) "$($state.update.version), $($state.lastError)"
        Start-Install
        $answer = Get-InstallAnswer
        Check 'and Install has nothing to install' ($answer -eq 'refused: No update has been found since Tickpane started. Check for updates first.') $answer
        Check 'the mock was asked for latest.json twice and for no file' ((Get-ManifestRequestCount) -eq $manifests + 2 -and (Get-FileRequestCount) -eq $files) "latest.json $manifests -> $(Get-ManifestRequestCount), files $files -> $(Get-FileRequestCount)"
        Check-NotInstalled '(d)' $copy.Id

        if (Update-ThroughApp $copy $Second) {
            Check-UpdateRequests $Second 3 'for (a) and (b), refused after the download, and for the update'
        } else {
            Check-UpdateRequests $Second 2 'for (a) and (b), refused after the download, and not again (the update was skipped)'
        }
    } finally {
        if ($trap) { $trap.Stop() }
        Stop-UpdateMock
    }
    Remove-TestTraces
}

# $Previous updating itself to $First, as the user's copy will once $First is
# published: the program built from the released code finds it, takes its
# signature and hands over to its setup. Installed as the user has it, with
# Windows starting it at sign-in.
function Test-PreviousAppUpdate {
    Section "$Previous, the version the user has installed, updating itself to $First through the app: in a folder with spaces in its path, Windows starting it at sign-in"
    try {
        $copy = Start-CopyToUpdate -version $Previous -folder "previous-$Previous" -to $First -noteByte 2 -opacity 43 -log 'previous-update'
        if (Update-ThroughApp $copy $First) { Check-UpdateRequests $First 1 'for the update' }
    } finally {
        Stop-UpdateMock
    }
    Remove-TestTraces
}

# $Second's setup run by hand in update mode (/UPDATE, as the updater runs it)
# over $First, with the startup entry in each state: the hooks must keep it.
function Test-UpdateModes {
    $cases = @(
        @{ Name = "switched on in Windows' list (an even note) and starting another copy"; Flags = '/S'; Entry = 'other'; Note = 2 }
        @{ Name = "switched off in Windows' list (an odd note)"; Flags = '/S'; Entry = 'this'; Note = 3 }
        @{ Name = "absent (switched off in Tickpane's settings), with a desktop shortcut the user made"; Flags = '/S'; Entry = 'none'; Note = $null; Desktop = $true }
        @{ Name = "switched on in Windows' list (an even note)"; Flags = '/P'; Entry = 'this'; Note = 2 }
        @{ Name = "absent (switched off in Tickpane's settings)"; Flags = '/P'; Entry = 'none'; Note = $null }
    )
    foreach ($case in $cases) {
        $how = "$Second's setup with $($case.Flags) /UPDATE"
        Section "$how over $First, the startup entry $($case.Name)"
        if ($case.Flags -eq '/P' -and -not (Wait-Idle "$how, the startup entry $($case.Name)")) { continue }
        Remove-TestTraces
        $code = Invoke-Setup $First "/S /D=$customDir"
        Check "the $First installer finishes" ($code -eq 0) "exit code $code"
        switch ($case.Entry) {
            'this' { Set-Entry $customProgram }
            'other' { Set-Entry (Join-Path $oldDir $exeName) }
            'none' { Remove-ItemProperty -LiteralPath $runKey -Name $runValue -ErrorAction SilentlyContinue }
        }
        if ($null -ne $case.Note) { Set-Note $case.Note } else { Remove-ItemProperty -LiteralPath $approvedKey -Name $runValue -ErrorAction SilentlyContinue }
        if ($case.Desktop) {
            $link = (New-Object -ComObject WScript.Shell).CreateShortcut($desktopShortcut)
            $link.TargetPath = $customProgram
            $link.Save()
        }
        $startup = Get-StartupState
        Note "before: the Run value: $(if ($startup[0]) { $startup[0] } else { 'none' }); the note: $(if ($startup[1]) { $startup[1] } else { 'none' })"
        $code = Invoke-Setup $Second "$($case.Flags) /UPDATE"
        Check "$how finishes" ($code -eq 0) "exit code $code"
        Test-Installed $Second $customDir
        Check-StartupKept $startup $how
        if ($case.Desktop) {
            Check 'the desktop shortcut the user had is kept' ((Get-ShortcutTarget $desktopShortcut) -eq $customProgram) (Get-ShortcutTarget $desktopShortcut)
        } else {
            Check 'no desktop shortcut was made' (-not (Test-Path -LiteralPath $desktopShortcut))
        }
        Check 'and no copy was started (no /R)' ((Get-TestCopies).Count -eq 0)
    }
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
        Skip 'the pages' "this PC was used $([int]$idle) s ago, and the installer's windows take the keyboard."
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
    # A key that a stopped run left goes first; nothing may point a build elsewhere.
    Remove-TestKey
    Clear-BuildVariables
    # The test key's password: random, and only ever in this process's memory
    # (and in the environment of the two builds and the one signing that use it).
    $password = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(24))
    $updaterConfig = Join-Path $work 'updater.json'
    # Hides what a failing tool printed that could be a key.
    function Get-Printable($output) { @($output | ForEach-Object { "$_" -replace '[A-Za-z0-9+/=]{40,}', '<...>' }) }
    try {
        Section 'Making a throwaway test key pair for the updates'
        New-Item -ItemType Directory -Force -Path $keyDir, $setupDir | Out-Null
        Push-Location $root
        try {
            $output = & npx tauri signer generate --ci -p $password -w $keyFile 2>&1
            $code = $LASTEXITCODE
        } finally {
            Pop-Location
        }
        if ($code -ne 0 -or -not (Test-Path -LiteralPath $keyFile) -or -not (Test-Path -LiteralPath "$keyFile.pub")) {
            Get-Printable $output | Select-Object -Last 10
            throw "npx tauri signer generate failed (exit code $code)."
        }
        $publicKey = (Get-Content -LiteralPath "$keyFile.pub" -Raw).Trim()
        Copy-Item -LiteralPath "$keyFile.pub" -Destination $publicKeyFile -Force
        Write-Host "made a test key pair in $keyDir; its public half is kept as $publicKeyFile"

        # The decoy: a good signature by the test key, of another file than the setup.
        New-Item -ItemType Directory -Force -Path $decoyDir | Out-Null
        [IO.File]::WriteAllText($decoyFile, "A decoy for tools\installer-tests.ps1: the test key's signature of this file is good for this file only.`n")
        Remove-Item -LiteralPath "$decoyFile.sig" -ErrorAction SilentlyContinue
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $password
        Push-Location $root
        try {
            $output = & npx tauri signer sign -f $keyFile --app-version $Second $decoyFile 2>&1
            $code = $LASTEXITCODE
        } finally {
            Pop-Location
            Clear-BuildVariables
        }
        if ($code -ne 0 -or -not (Test-Path -LiteralPath "$decoyFile.sig")) {
            Get-Printable $output | Select-Object -Last 10
            throw "npx tauri signer sign failed for the decoy (exit code $code)."
        }
        Write-Host "signed the decoy: $decoyFile.sig"

        # Both are made as a release is: the setup signed for the updater (a .sig
        # beside it, bound to its version), here with the test key.
        [IO.File]::WriteAllText($updaterConfig, (@{ bundle = @{ createUpdaterArtifacts = $true }; plugins = @{ updater = @{ pubkey = $publicKey } } } | ConvertTo-Json -Depth 5))
        foreach ($version in $First, $Second) {
            Section "Building the test installer $version"
            $versionFile = Join-Path $work "version-$version.json"
            [IO.File]::WriteAllText($versionFile, "{ `"version`": `"$version`" }")
            $log = Join-Path $logDir "build-$version.txt"
            $configs = @('--config', (Join-Path $PSScriptRoot 'installer-test\tauri.test.json'), '--config', $versionFile, '--config', $updaterConfig)
            $debug = Join-Path $root 'src-tauri\target\debug'
            $built = Join-Path $debug "bundle\nsis\$($product)_$($version)_x64-setup.exe"
            # A signature that an earlier -Build left there must not pass for this one's.
            Remove-Item -LiteralPath "$built.sig" -ErrorAction SilentlyContinue
            # Notion, Google and Microsoft get no stand-in (Clear-BuildVariables):
            # in a test build their requests fail without reaching anything.
            Clear-BuildVariables
            $env:TICKPANE_BUILT_IN_API_BASE = $mockBase
            # Its only update server, and the key the setups it downloads must be signed with.
            $env:TICKPANE_BUILT_IN_UPDATE_BASE = $updateBase
            $env:TICKPANE_BUILT_IN_UPDATE_PUBKEY = $publicKey
            $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -LiteralPath $keyFile -Raw).Trim()
            $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $password
            Push-Location $root
            try {
                & npx tauri build --debug @configs *> $log
                $code = $LASTEXITCODE
            } finally {
                Pop-Location
                Clear-BuildVariables
            }
            # The log must hold neither the private key nor its password.
            $logText = Get-Content -LiteralPath $log -Raw
            $secret = (Get-Content -LiteralPath $keyFile -Raw).Trim()
            if ($logText.Contains($password) -or $logText.Contains($secret)) {
                Remove-Item -LiteralPath $log -Force
                throw "The build log of $version showed the test key or its password; it was deleted."
            }
            if ($code -ne 0) { Get-Content -LiteralPath $log -Tail 30; throw "The build of $version failed; see $log." }
            $target = Join-Path $setupDir $version
            New-Item -ItemType Directory -Force -Path $target | Out-Null
            Copy-Item -LiteralPath $built -Destination (Join-Path $target 'setup.exe') -Force
            Copy-Item -LiteralPath (Join-Path $debug 'nsis\x64\installer.nsi') -Destination $target -Force
            Copy-Item -LiteralPath (Join-Path $debug $exeName) -Destination $target -Force
            Remove-Item -LiteralPath (Join-Path $target 'setup.exe.sig') -ErrorAction SilentlyContinue
            if (-not (Test-Path -LiteralPath "$built.sig")) { throw "The build of $version made no updater signature ($built.sig)." }
            Copy-Item -LiteralPath "$built.sig" -Destination (Join-Path $target 'setup.exe.sig') -Force
            Write-Host "built $target"
        }
        if (Test-Path -LiteralPath (Join-Path $setupDir "previous-$Previous\setup.exe")) {
            Write-Host "the $Previous test build was made before this test key: run -BuildPrevious again, or its update of itself is SKIPPED"
        }
    } finally {
        Clear-BuildVariables
        $password = $null
        Remove-Item -LiteralPath $updaterConfig -ErrorAction SilentlyContinue
        Remove-TestKey
        Write-Host "the test key's password is dropped from memory; it was never written to a file"
    }
    exit 0
}

if ($BuildPrevious) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        $toolchain = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
        if (Test-Path -LiteralPath $toolchain) { $env:PATH = "$toolchain;$env:PATH" }
    }
    Section "Building the test installer $Previous from commit $PreviousCommit"
    # The key it checks updates with is built in, and it must be the one that
    # signed the setups it is to take, so -Build has to have made it by now.
    if (-not (Test-Path -LiteralPath $publicKeyFile)) {
        throw "Run tools\installer-tests.ps1 -Build first: it makes the test key, signs the $First setup with it and keeps its public half in $publicKeyFile, which is not there. $Previous takes an update only when it is signed with the key built into it."
    }
    $publicKey = (Get-Content -LiteralPath $publicKeyFile -Raw).Trim()
    # The version alone does not make it the released code: the commits after a
    # release carry its number too, until the next one.
    $commit = "$(& git -C $root rev-parse --verify --quiet "$PreviousCommit^{commit}")"
    $released = "$(& git -C $root rev-parse --verify --quiet "refs/tags/v$Previous^{commit}")"
    if (-not $commit) { throw "There is no commit $PreviousCommit in $root." }
    if (-not $released) {
        Write-Host "there is no tag v$Previous here, so nothing shows that commit $PreviousCommit is the one released"
    } elseif ($released -ne $commit) {
        throw "Commit $PreviousCommit is not the one released as ${Previous}: the tag v$Previous names $released."
    }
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
        Clear-BuildVariables
        $env:TICKPANE_BUILT_IN_API_BASE = $mockBase
        # As in this tree's test builds: its only update server, and the key
        # of the setups it may take.
        $env:TICKPANE_BUILT_IN_UPDATE_BASE = $updateBase
        $env:TICKPANE_BUILT_IN_UPDATE_PUBKEY = $publicKey
        $env:CARGO_TARGET_DIR = $previousTarget
        Push-Location $tree
        try {
            & npx tauri build --debug --config (Join-Path $tree 'tools\installer-test\tauri.test.json') *> $log
            $code = $LASTEXITCODE
        } finally {
            Pop-Location
            Clear-BuildVariables
            Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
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
    Remove-TestKey
    Write-Host 'Removed what the installer tests leave.'
    exit 0
}

Section 'Proving that the tests cannot reach the real Tickpane'
# The test key's public half, which the test build has built in (kept by -Build).
$script:publicKey = if (Test-Path -LiteralPath $publicKeyFile) { (Get-Content -LiteralPath $publicKeyFile -Raw).Trim() } else { '' }
Assert-TestBuild $First
Assert-TestBuild $Second
$previousDir = Join-Path $setupDir "previous-$Previous"
$hasPrevious = Test-Path -LiteralPath (Join-Path $previousDir 'setup.exe')
if ($hasPrevious) { Assert-TestBuild $Previous "previous-$Previous" }
Check "the tests install into $appDir and $customDir, inside the project" ($appDir.StartsWith($root) -and $customDir.StartsWith($root))
Check 'no test key is left from the build: only its public half' (-not (Test-Path -LiteralPath $keyDir))
# What the update tests need: both setups' signatures and the decoy's.
$signatures = (Join-Path $setupDir "$First\setup.exe.sig"), (Join-Path $setupDir "$Second\setup.exe.sig"), "$decoyFile.sig"
$hasUpdateFiles = $script:publicKey -and @($signatures | Where-Object { -not (Test-Path -LiteralPath $_) }).Count -eq 0
if ($hasUpdateFiles) {
    $verifier = Join-Path $PSScriptRoot 'verify-update-sig.mjs'
    foreach ($version in $First, $Second) {
        $setup = Join-Path $setupDir "$version\setup.exe"
        $output = & node $verifier $setup "$setup.sig" --pubkey $script:publicKey --version $version 2>&1
        Check "the $version setup's signature is good for the test key and made for $version (what requireSignedVersion checks)" ($LASTEXITCODE -eq 0) ($output -join ' ')
    }
    $output = & node $verifier $decoyFile "$decoyFile.sig" --pubkey $script:publicKey 2>&1
    Check "the decoy's signature is good for the test key" ($LASTEXITCODE -eq 0) ($output -join ' ')
    $output = & node $verifier (Join-Path $setupDir "$Second\setup.exe") "$decoyFile.sig" --pubkey $script:publicKey 2>&1
    Check "and does not fit the $Second setup" ($LASTEXITCODE -eq 1) ($output -join ' ')
}
# Why $Previous cannot be seen updating itself to $First, or nothing if it can:
# it takes only setups signed with the key it has built in, and every -Build
# signs with a new one.
$previousProblem = if (-not $hasPrevious) {
    'no test installer of it; run tools\installer-tests.ps1 -BuildPrevious first.'
} elseif (-not $hasUpdateFiles) {
    "no signed $First setup, decoy signature or test key's public half; run tools\installer-tests.ps1 -Build and then -BuildPrevious first."
} elseif (-not (Test-UpdateBuiltIn (Join-Path $previousDir $exeName) $script:publicKey)) {
    "the $Previous test build has another test key built in than the one that signed the $First setup (-Build has run since and made a new one), so it would refuse that setup; run tools\installer-tests.ps1 -BuildPrevious again."
}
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
            Skip "the update from $Previous" $previousProblem
        }
        if (-not $previousProblem) {
            Test-PreviousAppUpdate
        } else {
            Write-Host ''
            Skip "$Previous updating itself to $First through the app" $previousProblem
        }
        if ($hasUpdateFiles) {
            Test-AppUpdate
            Test-UpdateModes
        } else {
            Write-Host ''
            Skip 'the updates through the app and with /UPDATE' "no signed $First and $Second setups, decoy signature or test key's public half; run tools\installer-tests.ps1 -Build first."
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
    Stop-UpdateMock
    Remove-TestTraces
    Stop-Mock
    $after = Get-RealSetup
    foreach ($item in $before.GetEnumerator()) {
        Check "unchanged: $($item.Key)" ($item.Value -eq $after[$item.Key]) "before: $($item.Value); after: $($after[$item.Key])"
    }
    Check 'no test entry is left' (-not (Test-Path -LiteralPath $uninstallKey) -and $null -eq (Get-Value $runKey $runValue) -and -not ((Get-CredentialNames) -contains $tokenEntry) -and -not ((Get-CredentialNames) -contains $notionTokenEntry) -and -not ((Get-CredentialNames) -contains $googleTokenEntry) -and -not ((Get-CredentialNames) -contains $googleClientEntry) -and -not ((Get-CredentialNames) -contains $microsoftTokenEntry) -and -not ((Get-CredentialNames) -contains $microsoftClientEntry))
    $updateMocks = @(Get-CimInstance Win32_Process -Filter "Name='node.exe'" | Where-Object { $_.CommandLine -and $_.CommandLine.Contains('mock-updates.mjs') -and $_.CommandLine.Contains($updatesDir) })
    Check 'no mock update server is left, nor its folder, nor the custom install folder, nor an update setup in the temporary folder' ($updateMocks.Count -eq 0 -and -not (Test-Path -LiteralPath $updatesDir) -and -not (Test-Path -LiteralPath (Split-Path -Parent $customDir)) -and @(Get-ChildItem -LiteralPath ([IO.Path]::GetTempPath()) -Directory -Filter "$product-*-updater-*" -ErrorAction SilentlyContinue).Count -eq 0)
    Check 'no test key is left (only its public half, in .installer-test\setup)' (-not (Test-Path -LiteralPath $keyDir))
}

Write-Host ''
Write-Host "$script:passed passed, $script:failed failed, $script:skipped skipped."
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
