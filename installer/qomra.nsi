; Qomra's setup: for the signed-in user only, no administrator. Built by .github/workflows/build.yml from the folder of the build.
;   makensis -DVERSION=0.1.0 -DNUMERIC=0.1.0.0 -DSOURCE=out -DOUTPUT=Qomra-setup.exe installer/qomra.nsi
; The programs themselves undo what they changed in Windows (--veloapp-uninstall, --veloapp-obsolete); this script calls them, and
; removes the folder registration itself when they are gone (an antivirus may have taken them).
Unicode true
ManifestDPIAware true
ManifestSupportedOS all
SetCompressor /SOLID lzma
RequestExecutionLevel user
!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh
!include FileFunc.nsh

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Qomra"
!define ARGUS_DATA "app.qomra.taskmanager"
Name "Qomra"
OutFile "${OUTPUT}"
; (always a folder called Qomra: that is how the programs know what is theirs, rf_win::ours)
InstallDir "$LOCALAPPDATA\Programs\Qomra"
BrandingText "Qomra ${VERSION} · qomraos.app"
ShowInstDetails nevershow
ShowUninstDetails nevershow
VIProductVersion "${NUMERIC}"
VIAddVersionKey /LANG=0 "ProductName" "Qomra"
VIAddVersionKey /LANG=0 "FileDescription" "Qomra setup"
VIAddVersionKey /LANG=0 "CompanyName" "Qomra"
VIAddVersionKey /LANG=0 "LegalCopyright" "AGPL-3.0"
VIAddVersionKey /LANG=0 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=0 "ProductVersion" "${VERSION}"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
; the pictures of Figma SL-07; Pictures puts in the ones of the language and of the screen's scale
!define MUI_WELCOMEFINISHPAGE_BITMAP "${ART}/side-en-100.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "${ART}/head-en-100.bmp"
!define MUI_HEADERIMAGE_UNBITMAP "${ART}/head-en-100.bmp"
!define MUI_CUSTOMFUNCTION_GUIINIT Pictures
!define MUI_CUSTOMFUNCTION_UNGUIINIT un.Pictures
!define MUI_LANGDLL_ALLLANGUAGES
!define MUI_WELCOMEPAGE_TITLE "$(welcome)"
!define MUI_WELCOMEPAGE_TEXT "$(about)"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "$(done)"
!define MUI_FINISHPAGE_TEXT "$(doneText)"
!define MUI_FINISHPAGE_RUN "$INSTDIR\rustyfiles.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(open)"
!insertmacro MUI_PAGE_FINISH
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.AskSettings
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Arabic"
!insertmacro MUI_LANGUAGE "English"

; (-DTRIAL marks a test build)
!ifdef TRIAL
  !define TRIAL_AR "$\r$\n$\r$\nدي نسخة تجريبية."
  !define TRIAL_EN "$\r$\n$\r$\nThis is a trial version."
!else
  !define TRIAL_AR ""
  !define TRIAL_EN ""
!endif
LangString stays ${LANG_ARABIC} "مدير المهام مركّب خدمة في Windows، وما اتشالتش. وافق على طلب صلاحيات المسؤول وجرّب تاني."
LangString stays ${LANG_ENGLISH} "The task manager's Windows service was not removed. Allow the administrator request and try again."
LangString missing ${LANG_ARABIC} "ملف مدير المهام مش موجود، ولسه ليه أثر في Windows محتاج الملف ده عشان يتشال. ثبّت قمرة تاني وبعدين شيلها."
LangString missing ${LANG_ENGLISH} "The task manager's program is missing, and it is needed to remove what it set up in Windows. Install Qomra again, then remove it."
LangString welcome ${LANG_ARABIC} "أهلًا بيك في قمرة"
LangString welcome ${LANG_ENGLISH} "Welcome to Qomra"
LangString about ${LANG_ARABIC} "هنثبّت مدير الملفات ومدير المهام وكل أدوات قمرة لحسابك على الجهاز ده.$\r$\n$\r$\nمش محتاجة صلاحيات مسؤول، ومش هتغيّر أيقونات Windows ولا الثيم ولا البرامج الافتراضية. ولو قمرة مفتوحة هنقفلها ونحدّثها.${TRIAL_AR}"
LangString about ${LANG_ENGLISH} "This installs the file manager, the task manager and every Qomra tool for your account on this PC.$\r$\n$\r$\nIt needs no administrator rights, and changes no Windows icons, theme or default apps. If Qomra is open, it is closed and updated.${TRIAL_EN}"
LangString done ${LANG_ARABIC} "قمرة جاهزة"
LangString done ${LANG_ENGLISH} "Qomra is ready"
LangString doneText ${LANG_ARABIC} "هتلاقيها في قايمة Start باسم Qomra. وبتتشال في أي وقت من إعدادات Windows."
LangString doneText ${LANG_ENGLISH} "It is in the Start menu as Qomra. You can remove it at any time from Windows Settings."
LangString open ${LANG_ARABIC} "افتح قمرة"
LangString open ${LANG_ENGLISH} "Open Qomra"
LangString only64 ${LANG_ARABIC} "قمرة محتاجة Windows 10 أو 11 بنظام 64-bit."
LangString only64 ${LANG_ENGLISH} "Qomra needs 64-bit Windows 10 or 11."
LangString busy ${LANG_ARABIC} "ملف من قمرة لسه مفتوح. اقفل قمرة وجرّب تاني."
LangString busy ${LANG_ENGLISH} "A file of Qomra is still in use. Close Qomra and try again."
LangString keep ${LANG_ARABIC} "تمسح إعدادات قمرة كمان؟$\r$\n$\r$\nلو اخترت لا، هتلاقيها زي ما هي لما تثبّتها تاني."
LangString keep ${LANG_ENGLISH} "Delete Qomra's settings too?$\r$\n$\r$\nChoose No to find them as they were when you install it again."
LangString taskbar ${LANG_ARABIC} "قمرة - رجّع شريط المهام"
LangString taskbar ${LANG_ENGLISH} "Qomra - Bring the taskbar back"

Var Settings

!macro PICTURES_OF LANG SCALE
  File "/oname=$PLUGINSDIR\modern-header.bmp" "${ART}/head-${LANG}-${SCALE}.bmp"
  File "/oname=$PLUGINSDIR\modern-wizard.bmp" "${ART}/side-${LANG}-${SCALE}.bmp"
!macroend
!macro PICTURES LANG
  ${If} $0 >= 168
    !insertmacro PICTURES_OF ${LANG} 200
  ${ElseIf} $0 >= 132
    !insertmacro PICTURES_OF ${LANG} 150
  ${ElseIf} $0 >= 108
    !insertmacro PICTURES_OF ${LANG} 125
  ${Else}
    !insertmacro PICTURES_OF ${LANG} 100
  ${EndIf}
!macroend
!macro PICTURES_FUNCTION UN
Function ${UN}Pictures
  InitPluginsDir
  SetOverwrite on
  System::Call 'user32::GetDpiForSystem() i .r0'
  ${If} $LANGUAGE = ${LANG_ARABIC}
    !insertmacro PICTURES ar
  ${Else}
    !insertmacro PICTURES en
  ${EndIf}
  SetBrandingImage /IMGID=1046 /RESIZETOFIT "$PLUGINSDIR\modern-header.bmp"
FunctionEnd
!macroend
!insertmacro PICTURES_FUNCTION ""
!insertmacro PICTURES_FUNCTION "un."

; Counts in $5 a program file that is there and cannot be written yet (a check of the error flag also clears it)
!macro IN_USE FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    ClearErrors
    FileOpen $4 "$INSTDIR\${FILE}" a
    ${If} ${Errors}
      IntOp $5 $5 + 1
    ${Else}
      FileClose $4
    ${EndIf}
  ${EndIf}
!macroend

; Windows lets go of an ended program's file a moment later, and an antivirus may be reading it: up to 20 seconds are given. A file
; that stays in use stops the setup or the uninstall before it replaced or removed anything
!macro WAIT_FOR_FILES
  StrCpy $3 0
  ${Do}
    StrCpy $5 0
    !insertmacro IN_USE "rustyfiles.exe"
    !insertmacro IN_USE "rustyfiles-shellguard.exe"
    !insertmacro IN_USE "argus.exe"
    ${If} $5 = 0
      ${ExitDo}
    ${EndIf}
    IntOp $3 $3 + 1
    ${If} $3 > 80
      MessageBox MB_OK|MB_ICONSTOP "$(busy)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
    Sleep 250
  ${Loop}
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(only64)" /SD IDOK
    Abort
  ${EndIf}
  ; Arabic Windows starts in Arabic, every other one in English
  System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
  IntOp $0 $0 & 0x3ff
  ${If} $0 = 1
    StrCpy $LANGUAGE ${LANG_ARABIC}
  ${Else}
    StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${EndIf}
  ; (/LANG=1025 or /LANG=1033 answers the language question)
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "/LANG=" $2
  ${If} ${Errors}
    !insertmacro MUI_LANGDLL_DISPLAY
  ${Else}
    StrCpy $LANGUAGE $2
  ${EndIf}
FunctionEnd

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ${If} ${FileExists} "$INSTDIR\rustyfiles.exe"
    ExecWait '"$INSTDIR\rustyfiles.exe" --veloapp-obsolete ${VERSION}'
  ${Else}
    ; settings kept from an earlier install: the welcome and setup are for this one again
    Delete "$APPDATA\Qomra\qamra-setup-seen"
    Delete "$APPDATA\Qomra\qamra-setup-defaults"
  ${EndIf}
  ; (no file is replaced before all three can be, so a Qomra of two versions is never left behind)
  !insertmacro WAIT_FOR_FILES
  ClearErrors
  SetOverwrite try
  File "${SOURCE}\rustyfiles.exe"
  File "${SOURCE}\rustyfiles-shellguard.exe"
  File "${SOURCE}\argus.exe"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONSTOP "$(busy)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  SetOverwrite on
  SetOutPath "$INSTDIR\licenses"
  File "${SOURCE}\licenses\*.*"

  ; the look, and the first settings of a new install only
  SetOutPath "$APPDATA\Qomra\themes\qamra"
  File "${SOURCE}\data\rusty\themes\qamra\theme.toml"
  SetOutPath "$APPDATA\Qomra\themes\qamra\fonts"
  File "${SOURCE}\data\rusty\themes\qamra\fonts\*.*"
  ${IfNot} ${FileExists} "$APPDATA\Qomra\settings.toml"
    SetOutPath "$APPDATA\Qomra"
    ${If} $LANGUAGE = ${LANG_ARABIC}
      File "/oname=settings.toml" "${SOURCE}\first\ar\settings.toml"
    ${Else}
      File "/oname=settings.toml" "${SOURCE}\first\en\settings.toml"
    ${EndIf}
  ${EndIf}
  ${IfNot} ${FileExists} "$APPDATA\${ARGUS_DATA}\settings.json"
    SetOutPath "$APPDATA\${ARGUS_DATA}"
    ${If} $LANGUAGE = ${LANG_ARABIC}
      File "/oname=settings.json" "${SOURCE}\first\ar\settings.json"
    ${Else}
      File "/oname=settings.json" "${SOURCE}\first\en\settings.json"
    ${EndIf}
  ${EndIf}

  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateDirectory "$SMPROGRAMS"
  CreateShortcut "$SMPROGRAMS\Qomra.lnk" "$INSTDIR\rustyfiles.exe"
  Delete "$SMPROGRAMS\قمرة - رجّع شريط المهام.lnk"
  Delete "$SMPROGRAMS\Qomra - Bring the taskbar back.lnk"
  CreateShortcut "$SMPROGRAMS\$(taskbar).lnk" "$INSTDIR\rustyfiles-shellguard.exe" "--restore-taskbar"
  WriteRegStr HKCU "${KEY}" "DisplayName" "Qomra"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "Qomra"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\rustyfiles.exe,2"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "URLInfoAbout" "https://qomraos.app"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${KEY}" "Language" "$LANGUAGE"
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
  ExecWait '"$INSTDIR\rustyfiles.exe" --veloapp-install ${VERSION}'
SectionEnd

Function un.onInit
  ReadRegStr $0 HKCU "${KEY}" "Language"
  ${If} $0 != ""
    StrCpy $LANGUAGE $0
  ${EndIf}
  StrCpy $Settings 0
  ; (/DELETESETTINGS with a silent uninstall)
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "/DELETESETTINGS" $2
  ${IfNot} ${Errors}
    StrCpy $Settings 1
  ${EndIf}
FunctionEnd

Function un.AskSettings
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(keep)" /SD IDNO IDNO +2
  StrCpy $Settings 1
FunctionEnd

; Removes a verb of the user's classes when its command starts our program. $6 is that program in quotes, $7 its length, $8 becomes 1
!macro UNDO_VERB VERB
  ReadRegStr $2 HKCU "Software\Classes\${VERB}\command" ""
  StrCpy $3 $2 $7
  ${If} $3 == $6
    DeleteRegKey HKCU "Software\Classes\${VERB}"
    StrCpy $8 1
  ${EndIf}
!macroend
!macro UNDO_TYPE EXT
  DeleteRegValue HKCU "Software\Classes\${EXT}\OpenWithProgids" "Qomra.Archive"
!macroend

; The name Windows itself keeps for a program that was opened
!macro FORGET_NAME EXE
  DeleteRegValue HKCU "Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache" "$INSTDIR\${EXE}.FriendlyAppName"
  DeleteRegValue HKCU "Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache" "$INSTDIR\${EXE}.ApplicationCompany"
!macroend

; What rf_win::default_fm_undo::clean_up does, for when rustyfiles.exe is gone or was stopped before its end
Function un.Registration
  ; (32-bit programs are shown another CLSID key)
  SetRegView 64
  StrCpy $6 '"$INSTDIR\rustyfiles.exe"'
  StrLen $7 $6
  StrCpy $8 0
  !insertmacro UNDO_VERB "Folder\shell\open"
  !insertmacro UNDO_VERB "Folder\shell\explore"
  !insertmacro UNDO_VERB "CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow"
  !insertmacro UNDO_VERB "CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\shell\open"
  !insertmacro UNDO_VERB "CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\shell\open"
  !insertmacro UNDO_VERB "Directory\shell\open"
  !insertmacro UNDO_VERB "Drive\shell\open"
  ; Explorer's command beside our empty DelegateExecute: half of an undo, which stands in front of Windows' own
  ${If} $8 = 1
    ReadRegStr $2 HKCU "Software\Classes\Folder\shell\open\command" ""
    ClearErrors
    ReadRegStr $3 HKCU "Software\Classes\Folder\shell\open\command" "DelegateExecute"
    ${IfNot} ${Errors}
    ${AndIf} $3 == ""
      ${If} $2 == "%SystemRoot%\Explorer.exe"
      ${OrIf} $2 == "$WINDIR\Explorer.exe"
      ${OrIf} $2 == ""
        DeleteRegKey HKCU "Software\Classes\Folder\shell\open"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  DeleteRegKey HKCU "Software\Classes\Qomra.Archive"
  !insertmacro UNDO_TYPE ".zip"
  !insertmacro UNDO_TYPE ".7z"
  !insertmacro UNDO_TYPE ".rar"
  !insertmacro UNDO_TYPE ".tar"
  !insertmacro UNDO_TYPE ".tgz"
  !insertmacro UNDO_TYPE ".txz"
  !insertmacro UNDO_TYPE ".tzst"
  !insertmacro UNDO_TYPE ".tbz2"
  !insertmacro UNDO_TYPE ".tbz"
  !insertmacro UNDO_TYPE ".gz"
  !insertmacro UNDO_TYPE ".bz2"
  !insertmacro UNDO_TYPE ".xz"
  !insertmacro UNDO_TYPE ".zst"
  DeleteRegValue HKCU "Software\RegisteredApplications" "Qomra"
  DeleteRegKey HKCU "Software\Qomra\Capabilities"
  DeleteRegKey /ifempty HKCU "Software\Qomra"
  ; the start with Windows, of either program
  ReadRegStr $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Qomra"
  StrLen $7 '"$INSTDIR\'
  StrCpy $3 $2 $7
  ${If} $3 == '"$INSTDIR\'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Qomra"
  ${EndIf}
  !insertmacro FORGET_NAME "rustyfiles.exe"
  !insertmacro FORGET_NAME "rustyfiles-shellguard.exe"
  !insertmacro FORGET_NAME "argus.exe"
  !insertmacro FORGET_NAME "uninstall.exe"
  ClearErrors
  SetRegView 32
FunctionEnd

; Windows' taskbar and its own auto-hide, for when the program that hid them and its guard cannot do it: an antivirus took them away
Function un.Taskbar
  ${For} $1 1 2
    StrCpy $2 "Shell_TrayWnd"
    ${If} $1 = 2
      StrCpy $2 "Shell_SecondaryTrayWnd"
    ${EndIf}
    StrCpy $3 0
    ${Do}
      System::Call 'user32::FindWindowExW(p 0, p r3, w r2, p 0) p .r3'
      ${If} $3 = 0
        ${ExitDo}
      ${EndIf}
      ; (shown, not moved or brought to the front, and without waiting for Explorer)
      System::Call 'user32::SetWindowPos(p r3, p 0, i 0, i 0, i 0, i 0, i 0x4057)'
    ${Loop}
  ${Next}
  ; rf_win::taskbar_autohide noted the user's own value there; "1" is what is on now
  ClearErrors
  FileOpen $4 "$APPDATA\Qomra\taskbar-autohide-before" r
  ${IfNot} ${Errors}
    FileRead $4 $5 1
    FileClose $4
    ${If} $5 == "0"
      System::Call '*(&l4, p 0, i 0, i 0, i 0, i 0, i 0, i 0, p 2) p .r6'
      System::Call 'shell32::SHAppBarMessage(i 10, p r6)'
      System::Free $6
    ${EndIf}
    Delete "$APPDATA\Qomra\taskbar-autohide-before"
  ${EndIf}
  ClearErrors
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  ; the task manager's service, its place as Windows' Task Manager and its start with Windows go first: only its program can undo them
  ${If} ${FileExists} "$INSTDIR\argus.exe"
    ClearErrors
    ExecWait '"$INSTDIR\argus.exe" --qomra-uninstall' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      MessageBox MB_OK|MB_ICONSTOP "$(stays)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
  ${Else}
    ; without it a service that is still there cannot be taken back, and removing the rest would hide that
    SetRegView 64
    ClearErrors
    ReadRegStr $2 HKLM "SYSTEM\CurrentControlSet\Services\QomraPrivileged" "ImagePath"
    SetRegView 32
    ${IfNot} ${Errors}
      MessageBox MB_OK|MB_ICONSTOP "$(missing)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
    ; the service can be gone and its files not (an antivirus took it away): they need an administrator too. "runtime" may be another account's
    ClearErrors
    FindFirst $1 $2 "$PROGRAMFILES64\Qomra Privileged\*"
    ${DoUntil} ${Errors}
      ${If} $2 != "."
      ${AndIf} $2 != ".."
      ${AndIf} $2 != "runtime"
        FindClose $1
        MessageBox MB_OK|MB_ICONSTOP "$(missing)" /SD IDOK
        SetErrorLevel 2
        Abort
      ${EndIf}
      FindNext $1 $2
    ${Loop}
    FindClose $1
    ClearErrors
  ${EndIf}
  ; the programs end, Windows' taskbar comes back, and what Qomra registered or limited in Windows is undone
  ${If} ${FileExists} "$INSTDIR\rustyfiles.exe"
    ExecWait '"$INSTDIR\rustyfiles.exe" --veloapp-uninstall ${VERSION}'
  ${Else}
    ${If} ${FileExists} "$INSTDIR\rustyfiles-shellguard.exe"
      ExecWait '"$INSTDIR\rustyfiles-shellguard.exe" --restore-taskbar'
    ${EndIf}
    Call un.Taskbar
  ${EndIf}
  Call un.Registration
  ; (one that runs as administrator could not be closed from here. The uninstaller and its entry stay, for another try)
  !insertmacro WAIT_FOR_FILES
  Delete "$SMPROGRAMS\Qomra.lnk"
  Delete "$SMPROGRAMS\قمرة - رجّع شريط المهام.lnk"
  Delete "$SMPROGRAMS\Qomra - Bring the taskbar back.lnk"
  Delete "$INSTDIR\licenses\*.*"
  RMDir "$INSTDIR\licenses"
  Delete /REBOOTOK "$INSTDIR\rustyfiles.exe"
  Delete /REBOOTOK "$INSTDIR\rustyfiles-shellguard.exe"
  Delete /REBOOTOK "$INSTDIR\argus.exe"
  Delete "$INSTDIR\uninstall.exe"
  ; (only when nothing else is in it)
  RMDir "$INSTDIR"
  ${If} $Settings = 1
    RMDir /r "$APPDATA\Qomra"
    RMDir /r "$LOCALAPPDATA\Qomra"
    RMDir /r "$APPDATA\${ARGUS_DATA}"
    RMDir /r "$LOCALAPPDATA\${ARGUS_DATA}"
  ${EndIf}
  DeleteRegKey HKCU "${KEY}"
SectionEnd
