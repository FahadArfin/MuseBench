; Experimental only. This script never registers the stable protocol, file
; associations, updater identity, or stable app-data path. Compile is opt-in.
Unicode true
RequestExecutionLevel user
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!insertmacro VersionCompare
!ifndef PAYLOAD
 !error "Exact validated PAYLOAD required"
!endif
!ifndef OUTPUT
 !error "Unique owned OUTPUT required"
!endif
!ifndef VERSION
 !error "Exact candidate VERSION required"
!endif
!ifndef MIN_WEBVIEW_VERSION
 !error "Explicit WebView2 prerequisite version required"
!endif
!ifndef UNINSTALL_FILES
 !error "Exact payload uninstall list required"
!endif
Name "MuseBench Native Experimental"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\MuseBench Native Experimental"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "MuseBench Native Experimental"
VIAddVersionKey "FileDescription" "MuseBench Native Experimental installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MuseBench contributors"
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
Var WebViewFound
Var RuntimeRoot

; Compile this hook only into a separately labeled experimental acceptance
; artifact. The existing compiler invocation never defines this flag.
; Every hook pauses at a completed in-place installer boundary. The hooks
; do not imply a staged update, atomic activation or rollback capability.
!ifdef MUSEBENCH_INSTALLER_STAGE_TELEMETRY
 Var StageNonce
 Var StageName
 Var StageCheckOnly

 ; The only acceptance invocation is /S /MUSEBENCH_STAGE_NONCE=<32 hex>.
 ; Derive event names locally. No caller-supplied path, endpoint or process ID.
 Function AcceptStageInvocation
  ${GetParameters} $0
  StrCpy $1 "/S /MUSEBENCH_STAGE_NONCE="
  StrLen $2 $1
  StrCpy $3 $0 $2
  StrCmpS $3 $1 0 invalid
  StrCpy $StageNonce $0 "" $2
  StrLen $3 $StageNonce
  IntCmp $3 32 check invalid invalid
  check:
   StrCpy $4 0
   StrCpy $6 "0123456789abcdef"
  character:
   StrCpy $5 $StageNonce 1 $4
   StrCpy $7 0
  lookup:
   StrCpy $8 $6 1 $7
   StrCmpS $5 $8 next
   IntOp $7 $7 + 1
   IntCmp $7 16 invalid lookup invalid
  next:
   IntOp $4 $4 + 1
   IntCmp $4 32 valid character invalid
  invalid:
   SetErrorLevel 1603
   Abort
  valid:
 FunctionEnd

 ; The external acceptance harness precreates both events in the same
 ; Windows session, with its dedicated test account's restricted DACL.
 ; Only that harness can decide when to advance or stop its retained Job.
 ; Refuse missing or presignaled events and impose a finite wait deadline.
 Function ObserveInstallerStage
  Pop $StageName
  Push $0
  Push $1
  Push $2
  Push $3
  StrCpy $1 0
  StrCpy $2 0
  StrCpy $0 "Local\MuseBench.NativeInstallerAcceptance.v1.$StageNonce.$StageName.reached"
  System::Call 'kernel32::OpenEventW(i 0x00100002, i 0, w r0) p .r1'
  StrCmp $1 0 failed
  StrCpy $0 "Local\MuseBench.NativeInstallerAcceptance.v1.$StageNonce.$StageName.advance"
  System::Call 'kernel32::OpenEventW(i 0x00100000, i 0, w r0) p .r2'
  StrCmp $2 0 failed
  System::Call 'kernel32::WaitForSingleObject(p r1, i 0) i .r3'
  IntCmp $3 258 0 failed failed
  System::Call 'kernel32::WaitForSingleObject(p r2, i 0) i .r3'
  IntCmp $3 258 0 failed failed
  StrCmp $StageCheckOnly 1 observed
  System::Call 'kernel32::SetEvent(p r1) i .r3'
  StrCmp $3 0 failed
  System::Call 'kernel32::WaitForSingleObject(p r2, i 30000) i .r3'
  StrCmp $3 0 observed failed
  observed:
   System::Call 'kernel32::CloseHandle(p r2) i .r3'
   System::Call 'kernel32::CloseHandle(p r1) i .r3'
   Pop $3
   Pop $2
   Pop $1
   Pop $0
   Return
  failed:
   StrCmp $2 0 close_reached
   System::Call 'kernel32::CloseHandle(p r2) i .r3'
  close_reached:
   StrCmp $1 0 abort_stage
   System::Call 'kernel32::CloseHandle(p r1) i .r3'
  abort_stage:
   Pop $3
   Pop $2
   Pop $1
   Pop $0
   SetErrorLevel 1603
   Abort
 FunctionEnd
!endif

!macro ObserveStage STAGE
 !ifdef MUSEBENCH_INSTALLER_STAGE_TELEMETRY
  Push "${STAGE}"
  Call ObserveInstallerStage
 !endif
!macroend
!macro BeginObservedEffect
 !ifdef MUSEBENCH_INSTALLER_STAGE_TELEMETRY
  ClearErrors
 !endif
!macroend
!macro RequireObservedEffect
 !ifdef MUSEBENCH_INSTALLER_STAGE_TELEMETRY
  ${If} ${Errors}
   SetErrorLevel 1603
   Abort
  ${EndIf}
 !endif
!macroend

; Check actual installed executable version. No bootstrapper/download/install.
Function CheckWebViewRoot
 FindFirst $0 $1 "$RuntimeRoot\*"
 loop:
  StrCmp $1 "" done
  IfFileExists "$RuntimeRoot\$1\msedgewebview2.exe" 0 next
  ${GetFileVersion} "$RuntimeRoot\$1\msedgewebview2.exe" $2
  ${VersionCompare} $2 "${MIN_WEBVIEW_VERSION}" $3
  StrCmp $3 "2" next
  StrCpy $WebViewFound "yes"
 next:
  FindNext $0 $1
  Goto loop
 done:
  FindClose $0
FunctionEnd
Function .onInit
 !ifdef MUSEBENCH_INSTALLER_STAGE_TELEMETRY
  Call AcceptStageInvocation
  ; Qualify every event pair before the first installation effect. The
  ; harness must retain its original event handles throughout the run.
  StrCpy $StageCheckOnly 1
  !insertmacro ObserveStage "prerequisites-checked"
  !insertmacro ObserveStage "payload-directory-ready"
  !insertmacro ObserveStage "payload-copy-complete"
  !insertmacro ObserveStage "uninstaller-written"
  !insertmacro ObserveStage "registry-updated"
  StrCpy $StageCheckOnly 0
 !endif
 StrCmp $INSTDIR "$LOCALAPPDATA\Programs\MuseBench Native Experimental" destination_ok
 MessageBox MB_OK|MB_ICONSTOP "This experimental installer requires its isolated per-user directory."
 Abort
 destination_ok:
 StrCpy $WebViewFound "no"
 StrCpy $RuntimeRoot "$PROGRAMFILES32\Microsoft\EdgeWebView\Application"
 Call CheckWebViewRoot
 StrCpy $RuntimeRoot "$LOCALAPPDATA\Microsoft\EdgeWebView\Application"
 Call CheckWebViewRoot
 StrCmp $WebViewFound "yes" ready
 MessageBox MB_OK|MB_ICONSTOP "Microsoft Edge WebView2 ${MIN_WEBVIEW_VERSION} or newer is required. Install it separately, then rerun this experimental installer."
 Abort
 ready:
 !insertmacro ObserveStage "prerequisites-checked"
FunctionEnd
Function un.onInit
 StrCmp $INSTDIR "$LOCALAPPDATA\Programs\MuseBench Native Experimental" destination_ok
 MessageBox MB_OK|MB_ICONSTOP "This experimental uninstaller requires its isolated per-user directory."
 Abort
 destination_ok:
FunctionEnd
Section "Experimental native client"
 SetShellVarContext current
 !insertmacro BeginObservedEffect
 SetOutPath "$INSTDIR"
 !insertmacro RequireObservedEffect
 !insertmacro ObserveStage "payload-directory-ready"
 !insertmacro BeginObservedEffect
 File /r "${PAYLOAD}\*"
 !insertmacro RequireObservedEffect
 !insertmacro ObserveStage "payload-copy-complete"
 !insertmacro BeginObservedEffect
 WriteUninstaller "$INSTDIR\Uninstall.exe"
 !insertmacro RequireObservedEffect
 !insertmacro ObserveStage "uninstaller-written"
 !insertmacro BeginObservedEffect
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\local.musebench.native.experimental" "DisplayName" "MuseBench Native Experimental"
 !insertmacro RequireObservedEffect
 !insertmacro BeginObservedEffect
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\local.musebench.native.experimental" "DisplayVersion" "${VERSION}"
 !insertmacro RequireObservedEffect
 !insertmacro BeginObservedEffect
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\local.musebench.native.experimental" "UninstallString" '"$INSTDIR\Uninstall.exe"'
 !insertmacro RequireObservedEffect
 !insertmacro ObserveStage "registry-updated"
 ; Launch/fixture-profile qualification belongs to the separate acceptance gate.
 ; Deliberately no launch shortcut, Exec/ExecWait, protocol or file registrations.
SectionEnd
Section "Uninstall"
 SetShellVarContext current
 ; Only installed payload is removed. App-data/profile paths are never touched.
 !include "${UNINSTALL_FILES}"
 Delete "$INSTDIR\Uninstall.exe"
 RMDir "$INSTDIR"
 DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\local.musebench.native.experimental"
SectionEnd
