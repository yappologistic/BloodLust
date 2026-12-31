; The setup for one user, without administrator rights.
;
; With /S there is no window at all. uninstall.exe then keeps the settings and the list, and deletes
; them with /ALL, which answers its question.
;
; Built by `cargo xtask package`, which defines VERSION, FILES, ICON and OUT, and optionally
; HAS_FFMPEG, HAS_FFPROBE and HAS_YTDLP.

Unicode true
ManifestDPIAware true
ManifestSupportedOS Win10
SetCompressor /SOLID lzma
; As much as there is to pack, in megabytes, so the end can repeat what was at the start.
SetCompressorDictSize 32
RequestExecutionLevel user

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include WordFunc.nsh
!include WinVer.nsh
!include x64.nsh
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"

!define NAME "BloodLust"
!define ID "io.github.yappologistic.BloodLust"
!define HOMEPAGE "https://github.com/yappologistic/BloodLust"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define FOLDER_KEY "Software\bloodlust\${NAME}"
!define EXPLORER_KEY "Software\Microsoft\Windows\CurrentVersion\Explorer"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${NAME}"
BrandingText "${NAME} ${VERSION}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\${NAME}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GPL-3.0-only"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION StartApp
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; The taskbar puts a window and a pinned shortcut together when both carry the same id.
!macro SetAppId shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call 'Oleaut32::SysAllocString(w "${ID}") i.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'
        System::Call 'Oleaut32::SysFreeString($3)'
        System::Free $4
        System::Free $5
        ${IPropertyStore::Commit} $2 ""
        ${IUnknown::Release} $2 ""
        ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; Leaves the error flag set when a program that is there cannot be written to: it runs.
!macro TryOpen file
  ${If} ${FileExists} "${file}"
    FileOpen $R1 "${file}" a
    ; Asking for the flag clears it.
    ${If} ${Errors}
      SetErrors
    ${Else}
      FileClose $R1
    ${EndIf}
  ${EndIf}
!macroend

; Ends every process that was started from this file. One of the same name in another folder, such as
; the portable one, goes on.
!macro End file
  System::Call '*(&i16384)p.r1'
  System::Call 'psapi::EnumProcesses(p r1, i 16384, *i .r2)'
  ${While} $2 > 0
    IntOp $2 $2 - 4
    IntPtrOp $3 $1 + $2
    System::Call '*$3(i.r3)'
    ; PROCESS_TERMINATE and PROCESS_QUERY_LIMITED_INFORMATION
    System::Call 'kernel32::OpenProcess(i 0x1001, i 0, i r3)p.r3'
    ${If} $3 P<> 0
      System::Call 'kernel32::QueryFullProcessImageNameW(p r3, i 0, w .r4, *i ${NSIS_MAX_STRLEN})i.r5'
      ${If} $5 <> 0
      ${AndIf} $4 == "${file}"
        System::Call 'kernel32::TerminateProcess(p r3, i 1)'
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r3)'
    ${EndIf}
  ${EndWhile}
  System::Free $1
!macroend

; A program that runs cannot be replaced. One that is just closing gets five seconds. After that this
; asks, or ends it when there is nobody to ask.
!macro WaitUntilClosed
  StrCpy $R0 0
  ${Do}
    ClearErrors
    !insertmacro TryOpen "$INSTDIR\bloodlust.exe"
    !insertmacro TryOpen "$INSTDIR\bloodlust-core.exe"
    !insertmacro TryOpen "$INSTDIR\yt-dlp.exe"
    !insertmacro TryOpen "$INSTDIR\ffmpeg.exe"
    !insertmacro TryOpen "$INSTDIR\ffprobe.exe"
    ${IfNot} ${Errors}
      ${Break}
    ${EndIf}
    IntOp $R0 $R0 + 1
    ${If} $R0 > 40
      SetErrorLevel 2
      Abort "${NAME} is still running."
    ${ElseIf} $R0 > 20
      ${IfNot} ${Silent}
        ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${NAME} is still running. Close it, then choose Retry." IDCANCEL`
          Abort "${NAME} is still running."
        ${EndIf}
        StrCpy $R0 20
      ${Else}
        ; In this order: an app without its core starts another.
        !insertmacro End "$INSTDIR\bloodlust.exe"
        !insertmacro End "$INSTDIR\bloodlust-core.exe"
        !insertmacro End "$INSTDIR\yt-dlp.exe"
        !insertmacro End "$INSTDIR\ffmpeg.exe"
        !insertmacro End "$INSTDIR\ffprobe.exe"
      ${EndIf}
    ${EndIf}
    Sleep 250
  ${Loop}
  ClearErrors
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "${NAME} needs 64-bit Windows 10 or newer." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  SetRegView 64
  SetShellVarContext current

  ; Where the last setup put it, unless /D= names a folder.
  ${If} $INSTDIR == "$LOCALAPPDATA\${NAME}"
    ReadRegStr $R0 HKCU "${FOLDER_KEY}" ""
    ${If} $R0 != ""
      StrCpy $INSTDIR $R0
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext current
FunctionEnd

Function StartApp
  ; Windows marks what a "setup" program starts, and the mark slows the app down.
  System::Call 'kernel32::SetEnvironmentVariable(t "__COMPAT_LAYER", p 0)'
  SetOutPath $INSTDIR
  Exec '"$INSTDIR\bloodlust.exe"'
FunctionEnd

Function DesktopShortcut
  SetOutPath $INSTDIR
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\bloodlust.exe"
  !insertmacro SetAppId "$DESKTOP\${NAME}.lnk"
FunctionEnd

Section
  !insertmacro WaitUntilClosed
  SetOutPath $INSTDIR
  ClearErrors
  File "${FILES}\bloodlust.exe"
  File "${FILES}\bloodlust-core.exe"
  File "${FILES}\vcruntime140.dll"
  !ifdef HAS_FFMPEG
    File "${FILES}\ffmpeg.exe"
  !endif
  !ifdef HAS_FFPROBE
    File "${FILES}\ffprobe.exe"
  !endif
  !ifdef HAS_YTDLP
    File "${FILES}\yt-dlp.exe"
  !endif
  ; Without a window nobody sees a file fail, and an old app beside a new core would not work.
  ${If} ${Errors}
    SetErrorLevel 2
    Abort "The files of ${NAME} could not be written."
  ${EndIf}
  File "${FILES}\THIRD_PARTY_NOTICES.md"
  File "${FILES}\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${FOLDER_KEY}" "" $INSTDIR
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$\"$INSTDIR\bloodlust.exe$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "bloodlust"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "MainBinaryName" "bloodlust.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" "$\"$INSTDIR\uninstall.exe$\" /S"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${HOMEPAGE}"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\bloodlust.exe"
  !insertmacro SetAppId "$SMPROGRAMS\${NAME}.lnk"

  WriteRegStr HKCU "Software\Classes\bloodlust" "" "URL:${NAME}"
  WriteRegStr HKCU "Software\Classes\bloodlust" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\bloodlust\shell\open\command" "" '"$INSTDIR\bloodlust.exe" "%1"'
SectionEnd

; A file of the app in the folder $R0, and what a crash or damage has left beside it.
!macro DeleteOwn file
  Delete "$R0\${file}"
  Delete "$R0\${file}.*"
  Delete "$R0\.${file}.*"
!macroend

; The passwords stand in the Credential Manager, each under a name that starts like this. The 9 is the
; length of "${NAME}". Those of a portable one have a longer name there, and stay.
!macro ForgetPasswords
  System::Call 'advapi32::CredEnumerateW(w "rune:acct:9:${NAME}:*", i 0, *i .r1, *p .r2)i.r0'
  ${If} $0 <> 0
    ${While} $1 > 0
      IntOp $1 $1 - 1
      IntOp $3 $1 * ${NSIS_PTR_SIZE}
      IntPtrOp $3 $2 + $3
      ; An array of pointers to CREDENTIALW, which starts with flags, type and name.
      System::Call '*$3(p.r3)'
      System::Call '*$3(i, i.r4, w.r5)'
      System::Call 'advapi32::CredDeleteW(w r5, i r4, i 0)'
    ${EndWhile}
    System::Call 'advapi32::CredFree(p r2)'
  ${EndIf}
!macroend

; Windows reads a shortcut that is new, and nothing deletes it meanwhile. It gets five seconds.
!macro DeleteShortcut file
  StrCpy $R0 0
  ${Do}
    Delete "${file}"
    ${IfNot} ${FileExists} "${file}"
    ${OrIf} $R0 >= 20
      ${Break}
    ${EndIf}
    IntOp $R0 $R0 + 1
    Sleep 250
  ${Loop}
!macroend

Section Uninstall
  !insertmacro WaitUntilClosed
  Delete "$INSTDIR\bloodlust.exe"
  Delete "$INSTDIR\bloodlust-core.exe"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\ffmpeg.exe"
  Delete "$INSTDIR\ffprobe.exe"
  Delete "$INSTDIR\yt-dlp.exe"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  !insertmacro DeleteShortcut "$SMPROGRAMS\${NAME}.lnk"
  !insertmacro DeleteShortcut "$DESKTOP\${NAME}.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${FOLDER_KEY}"
  DeleteRegKey /ifempty HKCU "Software\bloodlust"
  DeleteRegKey HKCU "Software\Classes\bloodlust"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\${ID}"

  ; The start with the system, unless it is that of a portable one.
  ReadRegStr $R0 HKCU "${RUN_KEY}" "${ID}"
  ${WordFind} $R0 '"' "+1" $R0
  ${IfNot} ${FileExists} $R0
    DeleteRegValue HKCU "${RUN_KEY}" "${ID}"
    DeleteRegValue HKCU "${EXPLORER_KEY}\StartupApproved\Run" "${ID}"
  ${EndIf}

  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ALL" $R1
  ${If} ${Errors}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Delete the settings, the list and the saved passwords of ${NAME} too? Your files stay where they are." /SD IDNO IDNO keep
  ${EndIf}
  ; Whoever has named another folder for them has to delete that one: its passwords have other names.
  StrCpy $R0 "$APPDATA\${NAME}"
  !insertmacro DeleteOwn settings.json
  !insertmacro DeleteOwn realm.json
  !insertmacro DeleteOwn ledger.log
  !insertmacro DeleteOwn window.json
  Delete "$R0\door.json"
  Delete "$R0\door.new"
  Delete "$R0\lock"
  ; Only when it is empty: somebody may have downloaded into it.
  RMDir $R0
  !insertmacro ForgetPasswords
  keep:
SectionEnd