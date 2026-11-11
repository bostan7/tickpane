; The installer hooks for the test build that tools/installer-tests.ps1 makes:
; the same hooks as the real installer, with the test build's program file and
; the startup entry of test runs. A test install therefore cannot write, move
; or remove the real "Tickpane" entry, and the copy it installs reads the
; entry it was given (src-tauri/src/autostart.rs, MOCK_ENTRY).
!define TICKPANE_EXE "tickpane-installer-test.exe"
!define TICKPANE_RUN_VALUE "Tickpane (mock API)"
!include "${__FILEDIR__}\..\..\src-tauri\installer\hooks.nsh"
