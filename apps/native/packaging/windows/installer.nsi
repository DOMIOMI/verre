; The native app's per-user installer. It takes over from the WebView shell's installer, which
; was generated from Tauri's NSIS template: the same folder, registry keys, shortcuts and command
; line (`/P /UPDATE /R /ARGS ...`), so an installed copy updates in place. Adapted from that
; template (MIT OR Apache-2.0, https://github.com/tauri-apps/tauri).
;
; package.ps1 passes PRODUCT, APP_ID, PUBLISHER, BINARY (without .exe), VERSION, VERSION4, EXE,
; OUTFILE, ICON and HOOKS.

Unicode true
ManifestDPIAware true
ManifestDPIAwareness PerMonitorV2
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include WinMessages.nsh
!include nsDialogs.nsh
!include Win\COM.nsh
!include Win\Propkey.nsh

!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define MANUKEY "Software\${PUBLISHER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCT}"
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCT}"

Name "${PRODUCT}"
OutFile "${OUTFILE}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"
RequestExecutionLevel user
BrandingText " "

VIProductVersion "${VERSION4}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "${PRODUCT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License"

!ifdef SIGN_THUMBPRINT
  !define SIGN '"${SIGNTOOL}" sign /fd SHA256 /td SHA256 /tr http://timestamp.digicert.com /sha1 ${SIGN_THUMBPRINT} "%1"'
  !uninstfinalize '${SIGN}' = 0
  !finalize '${SIGN}' = 0
!endif

Var PassiveMode
Var UpdateMode
Var NoShortcutMode
Var OldMainBinaryName
Var DeleteAppDataCheckbox
Var DeleteAppDataCheckboxState

!include /CHARSET=UTF8 "shortcuts.nsh"
!include /CHARSET=UTF8 "${HOOKS}"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${MANUPRODUCTKEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(createDesktop)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcut
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_FINISH

!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "TradChinese"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "German"
!insertmacro MUI_LANGUAGE "French"

!macro Texts language running failed desktop data
  LangString appRunning ${language} "${running}"
  LangString failedToClose ${language} "${failed}"
  LangString createDesktop ${language} "${desktop}"
  LangString deleteAppData ${language} "${data}"
!macroend
!insertmacro Texts ${LANG_ENGLISH} "${PRODUCT} is running. Click OK to close it and continue." "${PRODUCT} could not be closed. Quit it, then run this installer again." "Create desktop shortcut" "Delete the application data"
!insertmacro Texts ${LANG_SIMPCHINESE} "${PRODUCT} 正在运行。点击“确定”关闭它并继续。" "无法关闭 ${PRODUCT}。请先退出它，然后重新运行安装程序。" "创建桌面快捷方式" "删除应用程序数据"
!insertmacro Texts ${LANG_TRADCHINESE} "${PRODUCT} 正在執行。按「確定」關閉它並繼續。" "無法關閉 ${PRODUCT}。請先結束它，然後重新執行安裝程式。" "建立桌面捷徑" "刪除應用程式資料"
!insertmacro Texts ${LANG_JAPANESE} "${PRODUCT} は実行中です。「OK」をクリックすると終了して続行します。" "${PRODUCT} を終了できませんでした。終了してから、インストーラーをもう一度実行してください。" "デスクトップにショートカットを作成する" "アプリケーションデータを削除する"
!insertmacro Texts ${LANG_KOREAN} "${PRODUCT}이(가) 실행 중입니다. 확인을 누르면 종료하고 계속합니다." "${PRODUCT}을(를) 종료할 수 없습니다. 종료한 뒤 설치 프로그램을 다시 실행하세요." "바탕 화면 바로 가기 만들기" "애플리케이션 데이터 삭제"
!insertmacro Texts ${LANG_SPANISH} "${PRODUCT} se está ejecutando. Haz clic en Aceptar para cerrarlo y continuar." "No se pudo cerrar ${PRODUCT}. Ciérralo y vuelve a ejecutar el instalador." "Crear un acceso directo en el escritorio" "Eliminar los datos de la aplicación"
!insertmacro Texts ${LANG_GERMAN} "${PRODUCT} wird ausgeführt. Klicken Sie auf OK, um es zu schließen und fortzufahren." "${PRODUCT} konnte nicht geschlossen werden. Beenden Sie es und starten Sie das Installationsprogramm erneut." "Desktopverknüpfung erstellen" "Anwendungsdaten löschen"
!insertmacro Texts ${LANG_FRENCH} "${PRODUCT} est en cours d’exécution. Cliquez sur OK pour le fermer et continuer." "Impossible de fermer ${PRODUCT}. Quittez-le, puis relancez le programme d’installation." "Créer un raccourci sur le bureau" "Supprimer les données de l’application"
!insertmacro MUI_RESERVEFILE_LANGDLL

; Only processes running from this install folder are closed, so another copy elsewhere, such as
; a side-by-side build, keeps running. FindApp leaves a handle to one of them in $R9, or 0.
!macro CloseAppFunctions un
Function ${un}FindApp
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  StrCpy $R9 0
  System::Call 'kernel32::GetLongPathNameW(w "$INSTDIR\${BINARY}.exe", w .r5, i ${NSIS_MAX_STRLEN}) i.r0'
  ${If} $0 <> 0
    System::Alloc 16384
    Pop $1
    System::Call 'psapi::EnumProcesses(p r1, i 16384, *i .r2) i.r0'
    ${If} $0 <> 0
      IntOp $2 $2 / 4
      StrCpy $3 0
      ${DoWhile} $3 < $2
        IntOp $4 $3 * 4
        IntPtrOp $4 $1 + $4
        System::Call '*$4(i .r4)'
        ; PROCESS_TERMINATE | SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION
        System::Call 'kernel32::OpenProcess(i 0x101001, i 0, i r4) p.r0'
        ${If} $0 P<> 0
          System::Call 'kernel32::QueryFullProcessImageNameW(p r0, i 0, w .r4, *i ${NSIS_MAX_STRLEN}) i.r6'
          ${If} $6 <> 0
            System::Call 'kernel32::GetLongPathNameW(w r4, w .r4, i ${NSIS_MAX_STRLEN}) i.r6'
            ${If} $4 == $5
              StrCpy $R9 $0
              ${ExitDo}
            ${EndIf}
          ${EndIf}
          System::Call 'kernel32::CloseHandle(p r0)'
        ${EndIf}
        IntOp $3 $3 + 1
      ${Loop}
    ${EndIf}
    System::Free $1
  ${EndIf}
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

Function ${un}CloseApp
  Call ${un}FindApp
  ${If} $R9 P= 0
    Return
  ${EndIf}
  ${If} $UpdateMode = 1
    ; The app quits by itself once it has started the installer.
    System::Call 'kernel32::WaitForSingleObject(p R9, i 10000)'
  ${ElseIf} $PassiveMode <> 1
    MessageBox MB_OKCANCEL "$(appRunning)" /SD IDOK IDOK +2
    Abort
  ${EndIf}
  StrCpy $R8 0
  ${Do}
    System::Call 'kernel32::TerminateProcess(p R9, i 0)'
    System::Call 'kernel32::WaitForSingleObject(p R9, i 5000)'
    System::Call 'kernel32::CloseHandle(p R9)'
    Call ${un}FindApp
    IntOp $R8 $R8 + 1
    ${If} $R9 P= 0
      Return
    ${EndIf}
  ${LoopUntil} $R8 >= 20
  System::Call 'kernel32::CloseHandle(p R9)'
  Abort "$(failedToClose)"
FunctionEnd
!macroend
!insertmacro CloseAppFunctions ""
!insertmacro CloseAppFunctions "un."

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd
Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd

!macro ParseFlag flag variable
  ${GetOptions} $CMDLINE "${flag}" $R0
  ${IfNot} ${Errors}
    StrCpy ${variable} 1
  ${EndIf}
!macroend

Function .onInit
  ${GetOptions} $CMDLINE "/P" $R0
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ClearErrors
  !insertmacro ParseFlag "/NS" $NoShortcutMode
  ClearErrors
  !insertmacro ParseFlag "/UPDATE" $UpdateMode
  SetShellVarContext current
  SetRegView 64
  ${If} $INSTDIR == "${PLACEHOLDER_INSTALL_DIR}"
    StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCT}"
    ReadRegStr $R0 HKCU "${MANUPRODUCTKEY}" ""
    ${If} $R0 != ""
      StrCpy $INSTDIR $R0
    ${EndIf}
  ${EndIf}
FunctionEnd

Section Install
  SetOutPath $INSTDIR
  Call CloseApp

  File "/oname=${BINARY}.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" $INSTDIR

  ; An earlier build under another program name leaves it behind.
  ReadRegStr $OldMainBinaryName HKCU "${UNINSTKEY}" "MainBinaryName"
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${BINARY}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}
  WriteRegStr HKCU "${UNINSTKEY}" "MainBinaryName" "${BINARY}.exe"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${BINARY}.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" "1"
  ${GetSize} "$INSTDIR" "/M=${BINARY}.exe /S=0K /G=0" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"

  Call CreateOrUpdateStartMenuShortcut
  ; The finish page offers the desktop shortcut; without it, make it here.
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call CreateOrUpdateDesktopShortcut
  ${EndIf}
  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

; An existing shortcut is left as the user has it, apart from following a renamed program. New ones
; are not made by updates or with /NS.
!macro Shortcut function path
Function ${function}
  !insertmacro IsShortcutTarget "${path}" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
  ${AndIf} $OldMainBinaryName != ""
    !insertmacro SetShortcutTarget "${path}" "$INSTDIR\${BINARY}.exe"
    Return
  ${EndIf}
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  CreateShortcut "${path}" "$INSTDIR\${BINARY}.exe"
  !insertmacro SetLnkAppUserModelId "${path}"
FunctionEnd
!macroend
!insertmacro Shortcut CreateOrUpdateStartMenuShortcut "$SMPROGRAMS\${PRODUCT}.lnk"
!insertmacro Shortcut CreateOrUpdateDesktopShortcut "$DESKTOP\${PRODUCT}.lnk"

; Never start the app elevated, which running the installer as administrator would do. The
; arguments are lost on that rare path.
Function RunApp
  SetOutPath $INSTDIR
  System::Call 'shell32::IsUserAnAdmin() i.r0'
  ${If} $0 <> 0
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${BINARY}.exe"'
  ${Else}
    Exec '"$INSTDIR\${BINARY}.exe" $R0'
  ${EndIf}
FunctionEnd

Function RunMainBinary
  StrCpy $R0 ""
  Call RunApp
FunctionEnd

Function .onInstSuccess
  ; The GUI installer has a checkbox on its finish page instead.
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetOptions} $CMDLINE "/R" $R0
    ${IfNot} ${Errors}
      ClearErrors
      ${GetOptions} $CMDLINE "/ARGS" $R0
      Call RunApp
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.ConfirmShow
  FindWindow $1 "#32770" "" $HWNDPARENT
  System::Call "user32::GetDpiForWindow(p r1) i .r2"
  ${If} $(^RTL) = 1
    StrCpy $3 "${__NSD_CheckBox_EXSTYLE} | 0x00400000"
    IntOp $4 50 * $2
  ${Else}
    StrCpy $3 "${__NSD_CheckBox_EXSTYLE}"
    IntOp $4 0 * $2
  ${EndIf}
  IntOp $5 100 * $2
  IntOp $6 400 * $2
  IntOp $7 25 * $2
  IntOp $4 $4 / 96
  IntOp $5 $5 / 96
  IntOp $6 $6 / 96
  IntOp $7 $7 / 96
  System::Call 'user32::CreateWindowEx(i r3, w "${__NSD_CheckBox_CLASS}", w "$(deleteAppData)", i ${__NSD_CheckBox_STYLE}, i r4, i r5, i r6, i r7, p r1, i0, i0, i0) i .s'
  Pop $DeleteAppDataCheckbox
  SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $1
  SendMessage $DeleteAppDataCheckbox ${WM_SETFONT} $1 1
FunctionEnd

Function un.ConfirmLeave
  SendMessage $DeleteAppDataCheckbox ${BM_GETCHECK} 0 0 $DeleteAppDataCheckboxState
FunctionEnd

Function un.onInit
  SetShellVarContext current
  SetRegView 64
  !insertmacro MUI_UNGETLANGUAGE
  ${GetOptions} $CMDLINE "/P" $R0
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ClearErrors
  !insertmacro ParseFlag "/UPDATE" $UpdateMode
  ; Packaging tests tick the data checkbox of a silent uninstall; a real build never does.
  !ifdef TEST_DELETE_DATA
    !if "${PRODUCT}" == "Verre"
      !error "TEST_DELETE_DATA is for test identities only"
    !endif
    ${If} ${Silent}
      StrCpy $DeleteAppDataCheckboxState 1
    ${EndIf}
  !endif
FunctionEnd

!macro RemoveShortcut path
  !insertmacro IsShortcutTarget "${path}" "$INSTDIR\${BINARY}.exe"
  Pop $0
  ${If} $0 = 1
    !insertmacro UnpinShortcut "${path}"
    Delete "${path}"
  ${EndIf}
!macroend

Section Uninstall
  Call un.CloseApp
  Delete "$INSTDIR\${BINARY}.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ${If} $UpdateMode <> 1
    !insertmacro DeleteAppUserModelId
    !insertmacro RemoveShortcut "$SMPROGRAMS\${PRODUCT}.lnk"
    !insertmacro RemoveShortcut "$DESKTOP\${PRODUCT}.lnk"
  ${EndIf}

  DeleteRegKey HKCU "${UNINSTKEY}"
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCT}"
  ${EndIf}

  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    ; What the WebView shell kept under its identifier.
    RMDir /r "$APPDATA\${APP_ID}"
    RMDir /r "$LOCALAPPDATA\${APP_ID}"
  ${EndIf}

  ; Verre's own data folder, by the WebView shell's rules.
  !insertmacro NSIS_HOOK_POSTUNINSTALL

  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd
