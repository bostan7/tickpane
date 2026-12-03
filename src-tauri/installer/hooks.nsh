; Tickpane's additions to the installer that Tauri's bundler makes
; (tauri.conf.json > bundle > windows > nsis > installerHooks). Written for
; Tickpane; nothing in it is copied from Tauri's template or elsewhere.
;
; What it adds:
; 1. "Start Tickpane with Windows" on the welcome page. It starts ticked,
;    unless an earlier install was told not to start (see TickpaneDecideStartup).
;    Ticked, it writes the startup entry that the settings screen reads
;    (src-tauri/src/autostart.rs), pointing at the installed program, so an
;    entry that starts a copy from somewhere else is moved here. Unticked, it
;    removes the entry, so that what Windows does at sign-in is what the box
;    said. A silent install, which shows no page, does what the box would
;    have started as.
; 2. An update leaves the startup entry and Windows' note about it exactly as
;    they are: on, switched off in Task Manager, or absent because it was
;    switched off in Tickpane's settings. Nothing is written or removed. An
;    update is a run with /UPDATE, which Tickpane's updater
;    (src-tauri/src/updates.rs, through Tauri's updater plugin) always passes,
;    together with /P (passive: only a progress window) or /S. The install
;    folder is kept by the template itself in an update: it installs into the
;    folder it noted at the last install (RestorePreviousInstallLocation).
; 3. The desktop shortcut box on the last page starts unticked, and a passive
;    or silent run, which shows no box, makes no desktop shortcut: one that
;    was there before stays, in an update too.
; 4. A running Tickpane is closed with `tickpane.exe --quit` before files are
;    replaced and before uninstalling. That is Quit in its tray menu: tasks
;    ticked off a moment ago are sent to the task source first. Tauri's own check,
;    which offers to end the program by force, then finds nothing running. (The
;    updater has done that work already and ended the program before the setup
;    starts; then nothing is running and the --quit finds nothing to close.)
; 5. Uninstalling removes the startup entry, Windows' note about it and the
;    template's note of the install folder. When "Delete the application
;    data" is ticked (the template's box, whose label a hooks file cannot
;    change), the tokens of every task source are removed too, by `tickpane.exe
;    --remove-token`, which is the code Disconnect uses.
;
; What the template does in an update (/UPDATE), checked against the template
; of Tauri CLI 2.11.5: it does not uninstall the older version first (its
; reinstall page goes straight on), installs no WebView2, takes the folder from
; its note under HKCU\Software\<publisher>\<product> (written by every
; install), makes no Start menu or desktop shortcut that is not there already,
; runs PREINSTALL and POSTINSTALL as in any install, and with /R starts the
; installed program again when it is done.
;
; Where this file sits: Tauri's template reads it near its top, before it
; defines its own names (PRODUCTNAME, MAINBINARYNAME, ...) and its variables,
; and before its first page. Hence:
; - the functions below use only names defined in this file;
; - the four NSIS_HOOK_ macros at the end are expanded later, inside the
;   template's install and uninstall sections, where its names and variables
;   ($PassiveMode, $UpdateMode, $DeleteAppDataCheckboxState) exist;
; - a page setting defined here belongs to the first page, the welcome page.
; Checked against the template of Tauri CLI 2.11.5.

; ---------------------------------------------------------------------------
; Names

; The program file. Checked against the template's name for it in the hooks.
!define /ifndef TICKPANE_EXE "tickpane.exe"
; The startup entry: a value under the current user's Run key, so it needs no
; administrator rights; Task Manager lists it under "Startup apps". The names
; are the ones autostart.rs uses, which a test there checks.
!define /ifndef TICKPANE_RUN_VALUE "Tickpane"
!define TICKPANE_RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
; Where Windows notes that the user switched an entry off. The entry stays
; under TICKPANE_RUN_KEY; the note's first byte is odd while it is off.
!define TICKPANE_APPROVED_KEY "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
; HKEY_CURRENT_USER for a call into the registry API (the installer is a
; 32-bit program).
!define TICKPANE_HKCU 0x80000001
!define TICKPANE_RRF_RT_REG_BINARY 0x08
; How long a closing copy gets, in quarter seconds. Sending the ticked tasks
; gives up after 4 seconds (EXIT_TIMEOUT in src-tauri/src/sync/actions.rs).
!define TICKPANE_CLOSE_STEPS 60

; "1" when Windows is to start Tickpane at sign-in, "0" when not, "" until decided.
Var TickpaneStartup
Var TickpaneStartupBox
; "1" when the desktop shortcut was there before this install began.
Var TickpaneHadDesktopShortcut

; ---------------------------------------------------------------------------
; Pages (Modern UI settings, read when the template inserts its pages)

; The welcome page carries the startup box.
!define MUI_WELCOMEPAGE_TEXT "Setup will install $(^NameDA) for your Windows account only. It does not need administrator rights.$\r$\n$\r$\nIf $(^NameDA) is running, Setup closes it first. A task you ticked off a moment ago is still sent to Todoist, Notion, Google Tasks or Microsoft To Do.$\r$\n$\r$\n$_CLICK"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW TickpaneWelcomeShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE TickpaneWelcomeLeave
; Before the first page, so before an older version is removed (the page that
; offers that comes after the welcome page).
!define MUI_CUSTOMFUNCTION_GUIINIT TickpaneGuiInit
; The last page's "Create desktop shortcut" box starts unticked.
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED

Function TickpaneGuiInit
  Call TickpaneDecideStartup
FunctionEnd

Function TickpaneWelcomeShow
  Call TickpaneDecideStartup
  ; In the white part of the page, under the text, aligned with it.
  ${NSD_CreateCheckbox} 120u 132u 195u 12u "Start $(^NameDA) with Windows"
  Pop $TickpaneStartupBox
  ; The colours Modern UI gives its own welcome page.
  SetCtlColors $TickpaneStartupBox "000000" "FFFFFF"
  ${If} $TickpaneStartup = 1
    ${NSD_Check} $TickpaneStartupBox
  ${EndIf}
  ; The page's text label is taller than its text and overlaps the box;
  ; above it in the window order, the box is drawn whole.
  System::Call "user32::SetWindowPos(p $TickpaneStartupBox, p 0, i 0, i 0, i 0, i 0, i 0x13)"
FunctionEnd

Function TickpaneWelcomeLeave
  ${NSD_GetState} $TickpaneStartupBox $0
  ${If} $0 = ${BST_CHECKED}
    StrCpy $TickpaneStartup 1
  ${Else}
    StrCpy $TickpaneStartup 0
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------
; The startup entry

; Decides, once, whether Windows is to start Tickpane, from what is set up now:
; - an entry that Windows acts on: yes, and it is moved to this install;
; - an entry the user switched off in Windows' list of startup apps: no;
; - no entry, but Tickpane is already installed in the chosen folder: no, the
;   user switched it off in Tickpane's settings and an upgrade keeps that;
; - no entry and no earlier install: yes, the user asked for it by default.
; It only reads. An update decides it too (this file cannot see $UpdateMode
; outside the hooks), but POSTINSTALL does not act on it then.
Function TickpaneDecideStartup
  ${If} $TickpaneStartup != ""
    Return
  ${EndIf}
  Push $0
  ClearErrors
  ReadRegStr $0 HKCU "${TICKPANE_RUN_KEY}" "${TICKPANE_RUN_VALUE}"
  ${If} ${Errors}
    ${If} ${FileExists} "$INSTDIR\${TICKPANE_EXE}"
      StrCpy $TickpaneStartup 0
    ${Else}
      StrCpy $TickpaneStartup 1
    ${EndIf}
  ${Else}
    Call TickpaneSwitchedOff
    Pop $0
    ${If} $0 = 1
      StrCpy $TickpaneStartup 0
    ${Else}
      StrCpy $TickpaneStartup 1
    ${EndIf}
  ${EndIf}
  Pop $0
FunctionEnd

; Leaves 1 on the stack when Windows' note says the entry is switched off,
; 0 when it is on or there is no note.
Function TickpaneSwitchedOff
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  StrCpy $3 0
  ; In variables rather than written into the call, which the System plugin
  ; would read with its own rules for brackets.
  StrCpy $4 "${TICKPANE_APPROVED_KEY}"
  StrCpy $0 "${TICKPANE_RUN_VALUE}"
  ; The note is 12 bytes; the buffer has room to spare.
  System::Alloc 64
  Pop $1
  System::Call "*(i 64)p.r2"
  System::Call "advapi32::RegGetValueW(p ${TICKPANE_HKCU}, w r4, w r0, i ${TICKPANE_RRF_RT_REG_BINARY}, p 0, p r1, p r2) i .r0"
  ${If} $0 = 0
    System::Call "*$1(&i1 .r0)"
    IntOp $3 $0 & 1
  ${EndIf}
  System::Free $1
  System::Free $2
  StrCpy $0 $3
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Exch $0
FunctionEnd

; ---------------------------------------------------------------------------
; Closing a running copy

; Asks a running Tickpane to quit, as Quit in its tray menu does, then waits
; until no copy is left or TICKPANE_CLOSE_STEPS have passed. Any copy of the
; program can ask, from whatever folder: the running one is found by the
; app's identifier, not by its place.
!macro TickpaneCloseRunning PROGRAM
  DetailPrint "Closing ${PRODUCTNAME} if it is running..."
  ; A copy that does not answer must not hold up Setup for ever.
  nsExec::Exec /TIMEOUT=15000 '"${PROGRAM}" --quit'
  Pop $0
  StrCpy $1 0
  ${Do}
    nsis_tauri_utils::FindProcessCurrentUser "${TICKPANE_EXE}"
    Pop $0
    ${If} $0 <> 0
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 > ${TICKPANE_CLOSE_STEPS}
      ; Tauri's check comes next and offers to end it.
      DetailPrint "${PRODUCTNAME} is still running."
      ${Break}
    ${EndIf}
    Sleep 250
  ${Loop}
!macroend

; ---------------------------------------------------------------------------
; The hooks

!macro NSIS_HOOK_PREINSTALL
  !if "${MAINBINARYNAME}.exe" != "${TICKPANE_EXE}"
    !error "installer/hooks.nsh is written for ${TICKPANE_EXE}, but the program is ${MAINBINARYNAME}.exe."
  !endif

  ; A silent install shows no page, so nothing has been decided yet.
  Call TickpaneDecideStartup

  ${If} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    StrCpy $TickpaneHadDesktopShortcut 1
  ${EndIf}

  ; The program about to be installed asks. On a first install that reaches a
  ; copy started from elsewhere, such as a build folder.
  InitPluginsDir
  File "/oname=$PLUGINSDIR\${TICKPANE_EXE}" "${MAINBINARYSRCPATH}"
  !insertmacro TickpaneCloseRunning "$PLUGINSDIR\${TICKPANE_EXE}"
  Delete "$PLUGINSDIR\${TICKPANE_EXE}"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $UpdateMode = 1
    ; An update keeps what the user set up: the entry, its text and Windows'
    ; note about it stay exactly as they are, or stay absent.
    DetailPrint "The update keeps whether Windows starts ${PRODUCTNAME} when you sign in."
  ${ElseIf} $TickpaneStartup = 1
    ; The same command the settings screen writes: the program, in quotes.
    WriteRegStr HKCU "${TICKPANE_RUN_KEY}" "${TICKPANE_RUN_VALUE}" '"$INSTDIR\${TICKPANE_EXE}"'
    ; Ticked means started, also when it was switched off in Windows' list.
    DeleteRegValue HKCU "${TICKPANE_APPROVED_KEY}" "${TICKPANE_RUN_VALUE}"
    DetailPrint "Windows will start ${PRODUCTNAME} when you sign in."
  ${Else}
    DeleteRegValue HKCU "${TICKPANE_RUN_KEY}" "${TICKPANE_RUN_VALUE}"
    DeleteRegValue HKCU "${TICKPANE_APPROVED_KEY}" "${TICKPANE_RUN_VALUE}"
    DetailPrint "Windows will not start ${PRODUCTNAME} when you sign in."
  ${EndIf}

  ; Tauri's template makes a desktop shortcut whenever it shows no last page,
  ; where the box would be (not in an update). Nobody ticked it, so only one
  ; that was there before stays.
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${If} $TickpaneHadDesktopShortcut != 1
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro TickpaneCloseRunning "$INSTDIR\${TICKPANE_EXE}"

  ; The box on the first page, "Delete the application data". The template
  ; removes the folders with the settings and the cache; the token is kept in
  ; Credential Manager, which only the program itself knows how to address.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    nsExec::ExecToLog /TIMEOUT=15000 '"$INSTDIR\${TICKPANE_EXE}" --remove-token'
    Pop $0
    ${If} $0 == 0
      DetailPrint "Removed the saved Todoist, Notion, Google and Microsoft sign-ins from Windows Credential Manager."
    ${Else}
      DetailPrint "Could not remove every saved Tickpane sign-in from Windows Credential Manager ($0)."
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; An update keeps these, as the template does with its own.
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "${TICKPANE_RUN_KEY}" "${TICKPANE_RUN_VALUE}"
    DeleteRegValue HKCU "${TICKPANE_APPROVED_KEY}" "${TICKPANE_RUN_VALUE}"
    ; The template's note of where it installed, which it otherwise keeps
    ; unless the data goes too. An installer that runs this uninstaller
    ; first has read it already.
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"
  ${EndIf}
!macroend
