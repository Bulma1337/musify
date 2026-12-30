; Installer of Musify for Windows (NSIS 3). Installs for the current user, also over version 1,
; which Tauri's NSIS template installed: same folder, registry keys and shortcuts.
;
; makensis /DVERSION=2.0.0 /DINPUT=<musify.exe> /DOUTPUT=<setup.exe> installer.nsi
;
; Options of the setup: /S silent, /P passive (progress only), /UPDATE, /R start afterwards,
; /D=<folder> (last, without quotes).
;
; This file is plain ASCII so its encoding never matters; ${U+...} stands for umlauts.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "VERSION is missing (/DVERSION=x.y.z)"
!endif
!ifndef INPUT
  !error "INPUT is missing (/DINPUT=path of musify.exe)"
!endif
!ifndef OUTPUT
  !error "OUTPUT is missing (/DOUTPUT=path of the setup)"
!endif

!define PRODUCT "Musify"
!define PUBLISHER "Musify contributors"
!define IDENTIFIER "io.github.bulma1337.musify"
!define HOMEPAGE "https://github.com/Bulma1337/musify"
!define EXE "musify.exe"
!define PRODUCT_KEY "Software\${PUBLISHER}\${PRODUCT}"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define APPROVED_KEY "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
!define ROOT "..\.."

Name "${PRODUCT}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\${PRODUCT}"
; Version 1 let the user choose the folder; stay where it is.
InstallDirRegKey HKCU "${PRODUCT_KEY}" ""
RequestExecutionLevel user

; The fourth number is required by Windows; a suffix like "-beta.1" is not allowed here.
!searchparse "${VERSION}-" "" VERSION_CORE "-"
VIProductVersion "${VERSION_CORE}.0"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT} Setup"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "${U+00A9} 2026 Bulma1337"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

Var Passive
Var UpdateMode
Var Restart

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_LICENSE "${ROOT}\LICENSE"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
; The "show readme" box serves as the "desktop shortcut" box, as in Tauri's template.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopShortcut)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FinishShown
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; The first one is used where Windows has neither; version 1 did the same.
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "English"

LangString DesktopShortcut ${LANG_GERMAN} "Desktopverkn${U+00FC}pfung erstellen"
LangString DesktopShortcut ${LANG_ENGLISH} "Create desktop shortcut"
LangString AskClose ${LANG_GERMAN} "Musify l${U+00E4}uft noch. Jetzt beenden?"
LangString AskClose ${LANG_ENGLISH} "Musify is still running. Close it now?"
LangString StillRunning ${LANG_GERMAN} "Musify konnte nicht beendet werden. Bitte beende es und versuche es erneut."
LangString StillRunning ${LANG_ENGLISH} "Musify could not be closed. Please close it and try again."
LangString DeleteData ${LANG_GERMAN} "Auch Einstellungen und Daten von Musify l${U+00F6}schen (Server, Verlauf, Zwischenspeicher)?"
LangString DeleteData ${LANG_ENGLISH} "Also delete Musify's settings and data (servers, history, cache)?"

; ---------------------------------------------------------------------------------------------
; Shared by installer and uninstaller

!macro ReadOptions
  Push $0
  Push $1
  ${GetParameters} $0
  StrCpy $Passive 0
  StrCpy $UpdateMode 0
  StrCpy $Restart 0
  ClearErrors
  ${GetOptions} $0 "/P" $1
  ${IfNot} ${Errors}
    StrCpy $Passive 1
    SetAutoClose true
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/R" $1
  ${IfNot} ${Errors}
    StrCpy $Restart 1
  ${EndIf}
  ClearErrors
  Pop $1
  Pop $0
!macroend

; Sets $0 to 1 while the installed program runs: Windows does not let a running exe be opened
; for writing. This finds exactly our copy, not another musify.exe elsewhere.
!macro RunningFunctions un
Function ${un}IsRunning
  StrCpy $0 0
  ${If} ${FileExists} "$INSTDIR\${EXE}"
    ClearErrors
    FileOpen $1 "$INSTDIR\${EXE}" a
    ${If} ${Errors}
      StrCpy $0 1
    ${Else}
      FileClose $1
    ${EndIf}
    ClearErrors
  ${EndIf}
FunctionEnd

; Waits up to $2 quarter seconds; $0 is 1 if it still runs then.
Function ${un}WaitForExit
  ${Do}
    Call ${un}IsRunning
    ${If} $0 = 0
    ${OrIf} $2 <= 0
      ${ExitDo}
    ${EndIf}
    Sleep 250
    IntOp $2 $2 - 1
  ${Loop}
FunctionEnd

; The updater starts the setup right before Musify ends, so give it time to leave by itself.
Function ${un}CloseApp
  Push $0
  Push $1
  Push $2
  StrCpy $2 40
  Call ${un}WaitForExit
  ${If} $0 = 1
    ${If} $Passive = 0
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(AskClose)" /SD IDOK IDOK +2
      Abort
    ${EndIf}
    ${Do}
      nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM ${EXE}'
      Pop $1
      StrCpy $2 20
      Call ${un}WaitForExit
      ${If} $0 = 0
        ${ExitDo}
      ${EndIf}
      ; Nobody to ask: give up instead of looping.
      ${If} $Passive = 1
      ${OrIf} ${Silent}
        SetErrorLevel 1
        Abort "$(StillRunning)"
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONSTOP "$(StillRunning)" IDRETRY +2
      Abort
    ${Loop}
  ${EndIf}
  Pop $2
  Pop $1
  Pop $0
FunctionEnd
!macroend

!insertmacro RunningFunctions ""
!insertmacro RunningFunctions "un."

; Windows caches program icons, also of pinned shortcuts; this makes it load them again.
!macro RefreshIcons
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

; ---------------------------------------------------------------------------------------------
; Installer

; Windows shows notifications of a desktop app only if a shortcut carries its application id
; (System.AppUserModel.ID); version 1 set it to the identifier.
; Stack: path of the .lnk file.
Function SetShortcutAppId
  Exch $9
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  ; CLSID_ShellLink as IShellLinkW
  System::Call 'ole32::CoCreateInstance(g "{00021401-0000-0000-C000-000000000046}", p 0, i 1, g "{000214F9-0000-0000-C000-000000000046}", *p .r0) i .r1'
  ${If} $1 = 0
    ; IPersistFile::Load (read and write)
    System::Call '$0->0(g "{0000010B-0000-0000-C000-000000000046}", *p .r2) i .r1'
    System::Call '$2->5(w r9, i 2) i .r1'
    ${If} $1 = 0
      ; IPropertyStore: PKEY_AppUserModel_ID, a PROPVARIANT of type VT_LPWSTR
      System::Call '$0->0(g "{886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}", *p .r3) i .r1'
      System::Call '*(&g16 "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}", i 5) p .r4'
      System::Call '*(&w128 "${IDENTIFIER}") p .r6'
      System::Call '*(i 31, i 0, p r6, p 0) p .r5'
      System::Call '$3->6(p r4, p r5) i .r1'
      System::Call '$3->7() i .r1'
      System::Call '$2->6(w r9, i 1) i .r1'
      System::Call '$3->2()'
      System::Free $4
      System::Free $5
      System::Free $6
    ${EndIf}
    System::Call '$2->2()'
    System::Call '$0->2()'
  ${EndIf}
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
  Pop $9
FunctionEnd

!macro CreateAppShortcut path
  SetOutPath "$INSTDIR"
  CreateShortcut "${path}" "$INSTDIR\${EXE}"
  Push "${path}"
  Call SetShortcutAppId
!macroend

Function CreateDesktopShortcut
  !insertmacro CreateAppShortcut "$DESKTOP\${PRODUCT}.lnk"
FunctionEnd

Function .onInit
  !insertmacro ReadOptions
FunctionEnd

Function SkipIfPassive
  ${If} $Passive = 1
    Abort
  ${EndIf}
FunctionEnd

Function FinishShown
  ; An update must not bring back a shortcut the user deleted.
  ${If} $UpdateMode = 1
    ${NSD_Uncheck} $mui.FinishPage.ShowReadme
  ${EndIf}
FunctionEnd

Section "Install"
  Call CloseApp

  SetOutPath "$INSTDIR"
  File "/oname=${EXE}" "${INPUT}"
  File "${ROOT}\LICENSE"
  File "${ROOT}\assets\fonts\LICENSE-Figtree.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${PRODUCT_KEY}" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\${EXE}"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "MainBinaryName" "${EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${HOMEPAGE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "HelpLink" "${HOMEPAGE}"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  ; During an update the shortcuts stay as they are: the path has not changed, and deleted ones
  ; stay deleted.
  ${If} $UpdateMode = 0
    !insertmacro CreateAppShortcut "$SMPROGRAMS\${PRODUCT}.lnk"
    ; With pages, the box on the last one decides about the desktop.
    ${If} $Passive = 1
    ${OrIf} ${Silent}
      Call CreateDesktopShortcut
    ${EndIf}
  ${EndIf}

  !insertmacro RefreshIcons
SectionEnd

Function .onInstSuccess
  ; With pages, the last one offers to start Musify.
  ${If} $Restart = 1
    ${If} $Passive = 1
    ${OrIf} ${Silent}
      SetOutPath "$INSTDIR"
      Exec '"$INSTDIR\${EXE}"'
    ${EndIf}
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------------------------
; Uninstaller

Function un.onInit
  !insertmacro ReadOptions
FunctionEnd

Section "Uninstall"
  Call un.CloseApp

  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\LICENSE-Figtree.txt"
  Delete "$INSTDIR\uninstall.exe"
  ; Not recursive: whatever else the user put there stays.
  RMDir "$INSTDIR"

  ${If} $UpdateMode = 0
    Delete "$SMPROGRAMS\${PRODUCT}.lnk"
    Delete "$DESKTOP\${PRODUCT}.lnk"
    DeleteRegValue HKCU "${RUN_KEY}" "${PRODUCT}"
    DeleteRegValue HKCU "${APPROVED_KEY}" "${PRODUCT}"
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\${IDENTIFIER}"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    DeleteRegKey HKCU "${PRODUCT_KEY}"
    DeleteRegKey /ifempty HKCU "Software\${PUBLISHER}"

    ${If} $Passive = 0
      ; The default, also when silent, keeps the data.
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(DeleteData)" /SD IDNO IDNO keep_data
      RMDir /r "$APPDATA\${IDENTIFIER}"
      RMDir /r "$LOCALAPPDATA\${IDENTIFIER}"
      keep_data:
    ${EndIf}
  ${EndIf}

  !insertmacro RefreshIcons
SectionEnd
