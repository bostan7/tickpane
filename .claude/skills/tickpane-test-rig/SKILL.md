---
name: tickpane-test-rig
description: Run Tickpane safely against the mock Todoist API, read the real files and registry through WMI, and clean up afterwards. Use before starting any debug build, the installer test build or a screenshot run, and whenever you need to know what the user's real copy has on disk or in the registry.
---

# Tickpane test rig

The user's real Todoist account is connected, and the Code shell is sandboxed.
This skill keeps tests away from the real account and gets true readings
despite the sandbox. The full history and the traps met so far are in the
memory note `tickpane-test-rig.md`; read it when something below doesn't
behave.

## 1. Before a run

1. Check nothing of yours is running:
   `Get-CimInstance Win32_Process -Filter "Name like 'tickpane%'"`, which
   shows each `ExecutablePath`.
2. If the user's installed copy is running, only one copy can run (single
   instance by identifier). Close it with
   `src-tauri\target\release\tickpane.exe --quit`; any copy's `--quit`
   reaches it. Note the time, and tell the user in your final message that
   it is stopped. Never start it again from the shell.
3. Check whether the user is at the PC (`GetLastInputInfo`) before anything
   that injects input, opens windows on their screen or toggles Show desktop.

## 2. The mock and a debug build

- Mock: `node tools/mock-todoist.mjs 8787`, or with `demo` for ordinary-looking
  tasks. The token is `test-token`. Control endpoints are under `/control/`
  (`add`, `complete`, `fail`, `echo`, `slow`, `refuse`, `overdue`, `state`,
  `log`, `reset`); see the top of the file.
- Build: `npx tauri build --debug --no-bundle` (Rust on PATH, see `CLAUDE.md`).
- Start the build only through .NET `ProcessStartInfo`, with
  `CreateNoWindow = true` and per-process `Environment` holding:
  - `TICKPANE_API_BASE=http://127.0.0.1:8787` (never leave it out)
  - `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`

  Run it as `cmd /c "<exe> > out 2> err"` to capture stderr. Then:
- Connect: `node tools/cdp.mjs "fill:Todoist API token=test-token" "click:Connect"`.
- Park the hotkeys so the user's presses don't reach the test copy, using
  `set_hotkey` through `cdp.mjs eval:`: quick add on `Ctrl+Alt+Shift+F17`,
  peek on `Ctrl+Alt+Shift+F16`.
- Before pressing Disconnect or the startup switch, prove which entries the
  run touches. `get_ui_state` gives `tokenEntry` and `mockApi`;
  `get_autostart` gives `entry`. Both must name the mock entries.

A mock run uses its own entries:
- the credential "Tickpane (mock API): Todoist API token"
- the Run value "Tickpane (mock API)"
- settings and cache in `mock` subfolders of the app-data folders

## 3. Tools in `tools/`

| Tool | What it does |
|---|---|
| `cdp.mjs` | Drives a page through the DevTools port. `CDP_PAGE=quick-add` or `settings` picks the page. |
| `widget-tests.ps1` | UI Automation tests; `-Mode endsession` plays a Windows shutdown. |
| `peek-tests.ps1` | Peek exits. Real input only with `-RealInput`. |
| `hotkey-tests.ps1` | Injects real keys, so only while the user is away. |
| `verify-pinning.ps1` | Must report `directly-above-host=True`. |
| `installer-tests.ps1` | `-Build`, then the silent tests, `-Gui`, `-Cleanup`. Builds "Tickpane Installer Test" with the mock built in. |
| `screenshots.ps1` | README pictures. Needs the user's copy closed and covers the screen for a minute, so ask first. |

## 4. Reading the real files and registry (WMI, outside the sandbox)

Files (metadata only):

```powershell
$p = '\Users\<user>\AppData\Local\com.bostan7.tickpane\'.Replace('\','\\')
Get-CimInstance CIM_DataFile -Filter "Drive='C:' AND Path='$p'" |
  Select-Object Name, FileSize, LastModified
Get-CimInstance Win32_Directory -Filter "Name='C:\\Users\\<user>\\AppData\\Local\\Some Folder'"
```

Registry (HKCU = `[uint32]2147483649`):

```powershell
$a = @{ hDefKey = [uint32]2147483649
        sSubKeyName = 'Software\Microsoft\Windows\CurrentVersion\Run'
        sValueName = 'Tickpane' }
(Invoke-CimMethod -Namespace root/cimv2 -ClassName StdRegProv -MethodName GetStringValue -Arguments $a).sValue
```

- `GetBinaryValue` on `...\Explorer\StartupApproved\Run` reads Task Manager's
  note: an odd first byte means switched off.
- `EnumValues` and `EnumKey` list names.
- The uninstall entry is under
  `Software\Microsoft\Windows\CurrentVersion\Uninstall`, with `DisplayName`,
  `DisplayVersion` and `InstallLocation`.
- `Get-ItemProperty` in the shell is not proof: once the shell has written to
  a key, it keeps seeing its own stale copy.

## 5. Cleanup after a run

- Quit the test copy (`--quit`) and stop the mock.
- Delete the mock credential with `CredDeleteW(target, 1, 0)` through
  `Add-Type`. `cmdkey /delete` fails on the name.
- Delete the two `mock` folders, and the "Tickpane (mock API)" Run value with
  its StartupApproved note if the run made them.
- Run `tools\installer-tests.ps1 -Cleanup` after installer tests.
- Clear test notifications from the notification history.
- Check with `GetAsyncKeyState` that no modifier key was left down after
  injected input.
- Finally, use WMI to confirm that the real Run value, the uninstall entry and
  the token entry's name are as they were before.
