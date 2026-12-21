; Standalone native experimental installer. Fresh per-user install only.
; All package operations originate from exact manifest-derived includes.
Unicode true
RequestExecutionLevel user
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!insertmacro VersionCompare
!ifndef INSTALL_FILES
 !error "Exact manifest-derived INSTALL_FILES required"
!endif
!ifndef UNINSTALL_FILES
 !error "Exact manifest-derived UNINSTALL_FILES required"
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

!define EXPERIMENTAL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\local.musebench.native.experimental"
Name "MuseBench Native Experimental"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\MuseBench Native Experimental"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "MuseBench Native Experimental"
VIAddVersionKey "FileDescription" "MuseBench Native Experimental standalone installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MuseBench contributors"
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
Var WebViewFound
Var RuntimeRoot

!macro StandaloneFail MESSAGE
 MessageBox MB_OK|MB_ICONSTOP "${MESSAGE}" /SD IDOK
 SetErrorLevel 1603
 Abort
!macroend

; The generated per-file include uses this macro after each effect.
!macro RequireStandaloneEffect
 ${If} ${Errors}
  !insertmacro StandaloneFail "A standalone file or registration operation failed. The experimental directory or registration may be incomplete. Preserve the remaining files and registration for review before retrying."
 ${EndIf}
!macroend

; Reject reparse points and wrong object types, including every declared
; payload parent before uninstall. These checks do not grant recursive removal.
!macro RequireStandaloneDirectory NAME
 System::Call 'kernel32::GetFileAttributesW(w "${NAME}") i .r0'
 ${If} $0 == -1
  !insertmacro StandaloneFail "A required experimental directory is unavailable."
 ${EndIf}
 IntOp $0 $0 & 0x410
 ${If} $0 != 16
  !insertmacro StandaloneFail "An experimental directory is a link or has an unexpected type."
 ${EndIf}
!macroend
!macro RequireStandaloneFile NAME
 System::Call 'kernel32::GetFileAttributesW(w "${NAME}") i .r0'
 ${If} $0 == -1
  !insertmacro StandaloneFail "A required experimental file is unavailable. An interrupted operation may have left incomplete files or registration. Preserve the remaining experimental state for review before retrying."
 ${EndIf}
 IntOp $0 $0 & 0x410
 ${If} $0 != 0
  !insertmacro StandaloneFail "An experimental file is a link or has an unexpected type."
 ${EndIf}
!macroend
!macro RequireStandaloneMissing NAME
 System::Call 'kernel32::GetFileAttributesW(w "${NAME}") i .r0 ?e'
 Pop $1
 ${If} $0 != -1
  !insertmacro StandaloneFail "An earlier experimental directory or file is present. A previous operation may be incomplete. This installer requires a fresh destination. Preserve the remaining experimental state for review before retrying."
 ${EndIf}
 ${If} $1 != 2
 ${AndIf} $1 != 3
  !insertmacro StandaloneFail "The experimental destination could not be verified."
 ${EndIf}
!macroend

; Examine actual installed executable versions. No downloader or bootstrapper.
Function CheckWebViewRoot
 StrCpy $1 ""
 ClearErrors
 FindFirst $0 $1 "$RuntimeRoot\*"
 IfErrors done
 loop:
  StrCmp $1 "" close
  IfFileExists "$RuntimeRoot\$1\msedgewebview2.exe" 0 next
  ClearErrors
  ${GetFileVersion} "$RuntimeRoot\$1\msedgewebview2.exe" $2
  IfErrors next
  ${VersionCompare} $2 "${MIN_WEBVIEW_VERSION}" $3
  StrCmp $3 "2" next
  StrCpy $WebViewFound "yes"
 next:
  FindNext $0 $1
  IfErrors close
  Goto loop
 close:
  FindClose $0
 done:
FunctionEnd

Function RequireMissingRegistration
 ; Open the exact key read-only. Even an empty existing key is a conflict.
 System::Call 'advapi32::RegOpenKeyExW(p 0x80000001, w "${EXPERIMENTAL_KEY}", i 0, i 0x20019, *p .r1) i .r0'
 ${If} $0 == 0
  System::Call 'advapi32::RegCloseKey(p r1) i .r0'
  !insertmacro StandaloneFail "An experimental registration already exists, possibly from an incomplete operation. This installer requires a fresh destination and absent registration. Preserve the existing registration and any remaining files for review before retrying."
 ${ElseIf} $0 != 2
  !insertmacro StandaloneFail "The experimental registration could not be verified."
 ${EndIf}
FunctionEnd

Function .onInit
 SetShellVarContext current
 StrCmpS $INSTDIR "$LOCALAPPDATA\Programs\MuseBench Native Experimental" destination_ok
 !insertmacro StandaloneFail "This experimental installer requires its isolated per-user directory."
 destination_ok:
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA"
 !insertmacro RequireStandaloneMissing "$INSTDIR"
 Call RequireMissingRegistration
 StrCpy $WebViewFound "no"
 StrCpy $RuntimeRoot "$PROGRAMFILES32\Microsoft\EdgeWebView\Application"
 Call CheckWebViewRoot
 StrCpy $RuntimeRoot "$LOCALAPPDATA\Microsoft\EdgeWebView\Application"
 Call CheckWebViewRoot
 StrCmp $WebViewFound "yes" ready
 !insertmacro StandaloneFail "Microsoft Edge WebView2 ${MIN_WEBVIEW_VERSION} or newer is required. Install it separately, then rerun this experimental installer."
 ready:
FunctionEnd

Section "Experimental standalone native client"
 SetShellVarContext current
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA"
 ; Programs may be absent in a new account. Qualify its actual type even if
 ; another benign installer created the directory between these calls.
 System::Call 'kernel32::GetFileAttributesW(w "$LOCALAPPDATA\Programs") i .r0 ?e'
 Pop $1
 ${If} $0 == -1
  ${If} $1 != 2
  ${AndIf} $1 != 3
   !insertmacro StandaloneFail "The Programs directory could not be verified."
  ${EndIf}
  System::Call 'kernel32::CreateDirectoryW(w "$LOCALAPPDATA\Programs", p 0) i .r0 ?e'
  Pop $1
  ${If} $0 == 0
  ${AndIf} $1 != 183
   !insertmacro StandaloneFail "The Programs directory could not be created."
  ${EndIf}
 ${EndIf}
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA\Programs"
 Call RequireMissingRegistration
 ; Exclusive creation refuses concurrent or stale experimental installs.
 !insertmacro RequireStandaloneMissing "$INSTDIR"
 System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p 0) i .r0'
 ${If} $0 == 0
  !insertmacro StandaloneFail "The fresh experimental install directory could not be created."
 ${EndIf}
 !insertmacro RequireStandaloneDirectory "$INSTDIR"
 ; The installed application's exact sealed package is isolated from the
 ; installer-owned uninstaller at the experimental installation root.
 !insertmacro RequireStandaloneMissing "$INSTDIR\app"
 System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR\app", p 0) i .r0'
 ${If} $0 == 0
  !insertmacro StandaloneFail "The fresh experimental application directory could not be created. Preserve the remaining experimental state for review before retrying."
 ${EndIf}
 !insertmacro RequireStandaloneDirectory "$INSTDIR\app"
 ClearErrors
 !include "${INSTALL_FILES}"
 !insertmacro RequireStandaloneEffect
 !insertmacro RequireStandaloneFile "$INSTDIR\app\MuseBenchPilot.exe"
 !insertmacro RequireStandaloneFile "$INSTDIR\app\manifest.json"
 ClearErrors
 WriteUninstaller "$INSTDIR\Uninstall.exe"
 !insertmacro RequireStandaloneEffect
 !insertmacro RequireStandaloneFile "$INSTDIR\Uninstall.exe"
 Call RequireMissingRegistration
 ClearErrors
 WriteRegStr HKCU "${EXPERIMENTAL_KEY}" "DisplayName" "MuseBench Native Experimental"
 !insertmacro RequireStandaloneEffect
 ClearErrors
 WriteRegStr HKCU "${EXPERIMENTAL_KEY}" "DisplayVersion" "${VERSION}"
 !insertmacro RequireStandaloneEffect
 ClearErrors
 WriteRegStr HKCU "${EXPERIMENTAL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
 !insertmacro RequireStandaloneEffect
 ; The standalone app is at $INSTDIR\app\MuseBenchPilot.exe. No automatic launch,
 ; updater, protocol association, or stable identity registration occurs.
SectionEnd

Function un.onInit
 SetShellVarContext current
 StrCmpS $INSTDIR "$LOCALAPPDATA\Programs\MuseBench Native Experimental" destination_ok
 !insertmacro StandaloneFail "This experimental uninstaller requires its isolated per-user directory."
 destination_ok:
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA"
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA\Programs"
 !insertmacro RequireStandaloneDirectory "$INSTDIR"
 !insertmacro RequireStandaloneDirectory "$INSTDIR\app"
 !insertmacro RequireStandaloneFile "$INSTDIR\app\MuseBenchPilot.exe"
 !insertmacro RequireStandaloneFile "$INSTDIR\app\manifest.json"
 !insertmacro RequireStandaloneFile "$INSTDIR\Uninstall.exe"
 Call un.RequireOwnedRegistration
FunctionEnd

Function un.RequireOwnedRegistration
 ClearErrors
 ReadRegStr $0 HKCU "${EXPERIMENTAL_KEY}" "DisplayName"
 IfErrors wrong_identity
 StrCmpS $0 "MuseBench Native Experimental" 0 wrong_identity
 ClearErrors
 ReadRegStr $0 HKCU "${EXPERIMENTAL_KEY}" "DisplayVersion"
 IfErrors wrong_identity
 StrCmpS $0 "${VERSION}" 0 wrong_identity
 ClearErrors
 ReadRegStr $0 HKCU "${EXPERIMENTAL_KEY}" "UninstallString"
 IfErrors wrong_identity
 StrCmpS $0 '"$INSTDIR\Uninstall.exe"' 0 wrong_identity
 Return
 wrong_identity:
 !insertmacro StandaloneFail "The experimental registration is incomplete or no longer matches this uninstaller. Preserve the remaining files and registration for review before retrying."
FunctionEnd

Section "Uninstall"
 SetShellVarContext current
 Call un.RequireOwnedRegistration
 !insertmacro RequireStandaloneDirectory "$LOCALAPPDATA\Programs"
 !insertmacro RequireStandaloneDirectory "$INSTDIR"
 !insertmacro RequireStandaloneDirectory "$INSTDIR\app"
 ClearErrors
 SetOutPath "$LOCALAPPDATA\Programs"
 !insertmacro RequireStandaloneEffect
 ; The manifest-derived include preflights its exact directories and files,
 ; and removes only those paths. Unknown content is never recursively removed.
 ClearErrors
 !include "${UNINSTALL_FILES}"
 !insertmacro RequireStandaloneEffect
 !insertmacro RequireStandaloneDirectory "$INSTDIR"
 !insertmacro RequireStandaloneDirectory "$INSTDIR\app"
 ClearErrors
 RMDir "$INSTDIR\app"
 !insertmacro RequireStandaloneEffect
 !insertmacro RequireStandaloneMissing "$INSTDIR\app"
 ; Preserve the uninstaller and registration if any unknown content remains.
 ClearErrors
 FindFirst $0 $1 "$INSTDIR\*"
 IfErrors unknown_contents
 remaining:
  StrCmp $1 "" finished
  StrCmp $1 "." next_remaining
  StrCmp $1 ".." next_remaining
  StrCmpS $1 "Uninstall.exe" next_remaining unknown_contents_close
 next_remaining:
  FindNext $0 $1
  IfErrors finished
  Goto remaining
 unknown_contents_close:
  FindClose $0
 unknown_contents:
  !insertmacro StandaloneFail "The experimental directory still contains unexpected content. Earlier payload removals may have completed. Preserve the remaining files, uninstaller and registration for review before retrying."
 finished:
  FindClose $0
 !insertmacro RequireStandaloneFile "$INSTDIR\Uninstall.exe"
 ClearErrors
 Delete "$INSTDIR\Uninstall.exe"
 !insertmacro RequireStandaloneEffect
 ClearErrors
 RMDir "$INSTDIR"
 !insertmacro RequireStandaloneEffect
 !insertmacro RequireStandaloneMissing "$INSTDIR"
 ; Delete only the three registration values this installer created. Preserve
 ; unrelated values or subkeys if they were added independently.
 Call un.RequireOwnedRegistration
 ClearErrors
 DeleteRegValue HKCU "${EXPERIMENTAL_KEY}" "DisplayName"
 !insertmacro RequireStandaloneEffect
 ClearErrors
 DeleteRegValue HKCU "${EXPERIMENTAL_KEY}" "DisplayVersion"
 !insertmacro RequireStandaloneEffect
 ClearErrors
 DeleteRegValue HKCU "${EXPERIMENTAL_KEY}" "UninstallString"
 !insertmacro RequireStandaloneEffect
 DeleteRegKey /ifempty HKCU "${EXPERIMENTAL_KEY}"
SectionEnd
