; A folder only an administrator may change, for Setup and the uninstaller.
;
; Both start with the rights of the person who opens them, and Kition is installed for that account
; alone. Before either changes anything it looks whether the account may write in Kition's folder:
;
; - it may: nothing is asked;
; - it may not, and the account is an administrator's: Windows asks for permission once, and the same
;   program goes on in the same folder, for the same account;
; - it may not, and the account is no administrator's: the person is told, and nothing is changed. Another
;   account's permission would put Kition's entries in that account.
;
; Without a window (/S) nothing is asked and nothing is changed: it ends with 2, which the uninstaller
; tells only the one that starts it with _?= (else it goes on as a copy of itself).
;
; The packager's installer.nsi includes this file through open-with.nsh (file-associations.mjs), after the
; macros of the pages and before the names of the product. So the functions come with the folder page,
; where those names are there. src-tauri/scripts/check-installer-folders.mjs runs it all in Windows.

; What the program that goes on as the administrator is told: the account that asked, the folder, which
; the administrator may not see (a letter the person gave a folder), and whether the person
; saw Setup's pages, and so is asked before a Kition that runs is ended.
!define KITION_ASKED_BY "/KITIONUSER="
!define KITION_ASKED_FOR "/KITIONFOLDER="
!define KITION_SAW_PAGES "/KITIONPAGES"

!define MUI_CUSTOMFUNCTION_GUIINIT KitionSetupOpens
!define MUI_CUSTOMFUNCTION_UNGUIINIT un.KitionUninstallerOpens
; Belongs to the first page the packager adds, which welcomes the person.
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE KitionLeavesWelcome

!macroundef MUI_PAGE_DIRECTORY
!macro MUI_PAGE_DIRECTORY
  Var KitionFolder    ; the folder in question
  Var KitionDenied    ; 1 when Windows denies this account to write in it, else 0
  Var KitionAccount   ; the SID of this account
  Var KitionMayAsk    ; 1 when it is an administrator's, and without those rights until the person agrees
  Var KitionUpdate    ; the packager's $UpdateMode, while KitionSetupOpens has it changed
  Var KitionWentOn    ; 1 in the Setup that goes on as the administrator
  !insertmacro KitionRights ""
  !insertmacro KitionRights "un."
  !insertmacro KitionSetup
  !insertmacro KitionUninstaller
  !undef MUI_PAGE_CUSTOMFUNCTION_PRE
  !define MUI_PAGE_CUSTOMFUNCTION_PRE KitionEntersFolderPage
  !define MUI_PAGE_CUSTOMFUNCTION_LEAVE KitionLeavesFolderPage
  !insertmacro MUI_PAGE_INIT
  !insertmacro MUI_PAGEDECLARATION_DIRECTORY
!macroend

!macro KitionRights un
  ; Answers $KitionDenied for $KitionFolder.
  Function ${un}KitionLooksAtFolder
    Push $0
    Push $1
    Push $2
    System::Call 'kernel32::GetCurrentProcessId()i.r2'
    StrCpy $0 $KitionFolder
    System::Call 'kernel32::GetFileAttributes(t r0)i.r1'
    ${If} $1 <> -1
      ; A file that goes as it is closed.
      StrCpy $0 "$KitionFolder\.kition-setup-$2"
      System::Call 'kernel32::CreateFile(t r0, i 0x40010000, i 0, p 0, i 1, i 0x04000000, p 0)p.r1 ?e'
      Pop $2
      ${If} $1 <> -1
        System::Call 'kernel32::CloseHandle(p r1)'
        ; The program there may be another account's: to write and to delete. While it runs it is in use,
        ; which is no denial.
        StrCpy $0 "$KitionFolder\${MAINBINARYNAME}.exe"
        System::Call 'kernel32::CreateFile(t r0, i 0x40010000, i 7, p 0, i 3, i 0, p 0)p.r1 ?e'
        Pop $2
        ${If} $1 <> -1
          System::Call 'kernel32::CloseHandle(p r1)'
          StrCpy $2 0
        ${EndIf}
      ${EndIf}
    ${Else}
      ; It will be made in the nearest folder there is.
      ${DoWhile} $1 = -1
        ${GetParent} "$0" $0
        ${If} $0 == ""
          ${ExitDo}
        ${EndIf}
        System::Call 'kernel32::GetFileAttributes(t r0)i.r1'
      ${Loop}
      ${If} $0 == ""
        ; No such drive.
        StrCpy $2 0
      ${Else}
        StrCpy $0 "$0\.kition-setup-$2"
        System::Call 'kernel32::CreateDirectory(t r0, p 0)i.r1 ?e'
        Pop $2
        ${If} $1 <> 0
          System::Call 'kernel32::RemoveDirectory(t r0)'
          StrCpy $2 0
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ; 5 is ERROR_ACCESS_DENIED; no permission helps with anything else.
    ${If} $2 = 5
      StrCpy $KitionDenied 1
    ${Else}
      StrCpy $KitionDenied 0
    ${EndIf}
    Pop $2
    Pop $1
    Pop $0
  FunctionEnd

  ; Answers $KitionAccount and $KitionMayAsk.
  Function ${un}KitionLooksAtAccount
    Push $0
    Push $1
    Push $2
    StrCpy $KitionAccount ""
    StrCpy $KitionMayAsk 0
    System::Call 'advapi32::OpenProcessToken(p -1, i 8, *p .r0)i.r1'
    ${If} $1 <> 0
      ; 18 is TokenElevationType, and 3 of that TokenElevationTypeLimited.
      System::Call 'advapi32::GetTokenInformation(p r0, i 18, *i .r1, i 4, *i .r2)'
      ${If} $1 = 3
        StrCpy $KitionMayAsk 1
      ${EndIf}
      ; 1 is TokenUser, which begins with the address of the SID.
      System::Call 'advapi32::GetTokenInformation(p r0, i 1, p 0, i 0, *i .r1)'
      System::Alloc $1
      Pop $2
      System::Call 'advapi32::GetTokenInformation(p r0, i 1, p r2, i r1, *i .r1)i.r1'
      ${If} $1 <> 0
        System::Call '*$2(p .r1)'
        System::Call 'advapi32::ConvertSidToStringSid(p r1, *p .r1)'
        System::Call 'kernel32::lstrcpyn(t .s, p r1, i 200)'
        Pop $KitionAccount
        System::Call 'kernel32::LocalFree(p r1)'
      ${EndIf}
      System::Free $2
      System::Call 'kernel32::CloseHandle(p r0)'
    ${EndIf}
    Pop $2
    Pop $1
    Pop $0
  FunctionEnd

  ; Has Windows ask whether the program $0 may go on in $KitionFolder with the parameters $1 as the
  ; administrator this account is, and ends this one when it does. Comes back when it does not.
  Function ${un}KitionGoesOnAsAdministrator
    Push $2
    Call ${un}KitionLooksAtAccount
    StrCpy $2 $KitionFolder 3
    System::Call 'kernel32::GetDriveType(t r2)i.r2'
    ; 1 is no drive, as in \\computer\folder, and 4 one of the network: this computer's administrator has no
    ; say in another's folders, and may have another folder under the same letter.
    ${If} $2 > 1
    ${AndIf} $2 <> 4
    ${AndIf} $KitionMayAsk = 1
    ${AndIf} $KitionAccount != ""
      StrCpy $1 "${KITION_ASKED_BY}$KitionAccount $1"
      ; A longer line would lose its end, which is the folder.
      StrLen $2 '"$0" $1'
      IntOp $2 $2 + 1
      ${If} $2 < ${NSIS_MAX_STRLEN}
        ClearErrors
        ExecShell "runas" "$0" "$1"
        ${IfNot} ${Errors}
          Quit
        ${EndIf}
      ${EndIf}
    ${EndIf}
    Pop $2
  FunctionEnd

  ; Whether this is the program that goes on: leaves 1 on the stack when it is, 0 when not, and -1 when
  ; Windows had another account than the one that asked become the administrator.
  Function ${un}KitionAsksWhoAsked
    Push $0
    Push $1
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "${KITION_ASKED_BY}" $1
    ${If} ${Errors}
      StrCpy $0 0
    ${Else}
      Call ${un}KitionLooksAtAccount
      ${If} $1 == $KitionAccount
        StrCpy $0 1
      ${Else}
        StrCpy $0 -1
      ${EndIf}
    ${EndIf}
    Pop $1
    Exch $0
  FunctionEnd
!macroend

!macro KitionSetup
  Function KitionSetupOpens
    Push $0
    Call KitionAsksWhoAsked
    Pop $0
    StrCpy $KitionUpdate $UpdateMode
    ${If} $0 = 1
      ${GetOptions} $CMDLINE "${KITION_ASKED_FOR}" $KitionFolder
      ${If} $KitionFolder != $INSTDIR
        Call KitionSetupStays
        SetErrorLevel 2
        Quit
      ${EndIf}
      StrCpy $KitionWentOn 1
      ; Kition is installed over the one there. The packager's page about it is passed over, as in an
      ; update: it would run, as the administrator, whatever the account's registry says removes Kition.
      StrCpy $UpdateMode 1
    ${ElseIf} $0 = -1
      StrCpy $KitionFolder $INSTDIR
      Call KitionSetupStays
      SetErrorLevel 2
      Quit
    ${ElseIf} $PassiveMode = 1
      StrCpy $KitionFolder $INSTDIR
      Call KitionLooksAtFolder
      ${If} $KitionDenied = 1
        Call KitionSetupGoesOn
        SetErrorLevel 2
        Quit
      ${EndIf}
    ${EndIf}
    Pop $0
  FunctionEnd

  ; Kition is in a folder this account may not change: the new version goes there without more pages, for
  ; without the rights they could only remove half of the old one.
  Function KitionLeavesWelcome
    ReadRegStr $KitionFolder SHCTX "${MANUPRODUCTKEY}" ""
    ${If} $KitionFolder != ""
    ${AndIf} ${FileExists} "$KitionFolder\${MAINBINARYNAME}.exe"
      Call KitionLooksAtFolder
      ${If} $KitionDenied = 1
        Call KitionSetupGoesOn
        Abort
      ${EndIf}
    ${EndIf}
  FunctionEnd

  Function KitionEntersFolderPage
    StrCpy $UpdateMode $KitionUpdate
    Call SkipIfPassive
  FunctionEnd

  Function KitionLeavesFolderPage
    StrCpy $KitionFolder $INSTDIR
    Call KitionLooksAtFolder
    ${If} $KitionDenied = 1
      Call KitionSetupGoesOn
      Abort
    ${EndIf}
  FunctionEnd

  ; Goes on as the administrator in $KitionFolder. The person has seen the pages, so only the progress is
  ; shown, and Kition opens at the end. Comes back when it does not, and the person was told.
  Function KitionSetupGoesOn
    Push $0
    Push $1
    ${GetParameters} $1
    ${If} $PassiveMode <> 1
      StrCpy $1 "/P /R ${KITION_SAW_PAGES} $1"
    ${EndIf}
    StrLen $0 "$EXEPATH$1$KitionFolder$KitionFolder"
    ${If} $0 > 850
      ; Too long for one line with the account: Kition opens again without what it was opened with.
      ${StrLoc} $0 $1 " /ARGS" ">"
      ${If} $0 != ""
        StrCpy $1 $1 $0
      ${EndIf}
    ${EndIf}
    StrCpy $0 $EXEPATH
    StrCpy $1 '${KITION_ASKED_FOR}"$KitionFolder" $1 /D=$KitionFolder'
    Call KitionGoesOnAsAdministrator
    Call KitionSetupStays
    Pop $1
    Pop $0
  FunctionEnd

  ; Says that nothing was installed in $KitionFolder. Kition ended for its update, and opens again.
  Function KitionSetupStays
    Push $0
    ${If} ${FileExists} "$KitionFolder\${MAINBINARYNAME}.exe"
      MessageBox MB_OK|MB_ICONEXCLAMATION "Only an administrator can change the folder Kition is in:$\n$\n$KitionFolder$\n$\nKition was left as it is. To install this version, run Setup with the account you use Kition with, and allow the change when Windows asks. An account that is no administrator's cannot do that." /SD IDOK
      ${If} $UpdateMode = 1
        ClearErrors
        ${GetOptions} $CMDLINE "/R" $0
        ${IfNot} ${Errors}
          ${GetOptions} $CMDLINE "/ARGS" $0
          nsis_tauri_utils::RunAsUser "$KitionFolder\${MAINBINARYNAME}.exe" "$0"
          Pop $0 ; its answer
        ${EndIf}
      ${EndIf}
    ${Else}
      MessageBox MB_OK|MB_ICONEXCLAMATION "Only an administrator can change this folder:$\n$\n$KitionFolder$\n$\nKition was not installed. Choose another folder, for example $LOCALAPPDATA\${PRODUCTNAME}." /SD IDOK
    ${EndIf}
    Pop $0
  FunctionEnd

  ; Sections run in their order, so this is before the packager's, for a way here that opened no window.
  Section "-Kition folder"
    StrCpy $KitionFolder $INSTDIR
    Call KitionLooksAtFolder
    ${If} $KitionDenied = 1
      Call KitionSetupStays
      SetErrorLevel 2
      Quit
    ${EndIf}
    ${If} $KitionWentOn = 1
      ; The packager deletes the file this names in Kition's folder, which any program can have changed.
      DeleteRegValue SHCTX "${UNINSTKEY}" "MainBinaryName"
      ReadRegStr $0 SHCTX "${UNINSTKEY}" "MainBinaryName"
      ${If} $0 != ""
        Call KitionSetupStays
        SetErrorLevel 2
        Quit
      ${EndIf}
      ClearErrors
      ${GetOptions} $CMDLINE "${KITION_SAW_PAGES}" $0
      ${IfNot} ${Errors}
        ; The packager's question, which it leaves out without its pages.
        StrCpy $PassiveMode 0
        !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
        StrCpy $PassiveMode 1
      ${EndIf}
    ${EndIf}
  SectionEnd
!macroend

!macro KitionUninstaller
  Function un.KitionUninstallerOpens
    Push $0
    Push $1
    Call un.KitionAsksWhoAsked
    Pop $0
    ${If} $0 <> 1
      StrCpy $KitionFolder $INSTDIR
      Call un.KitionLooksAtFolder
      ${If} $KitionDenied = 1
      ${OrIf} $0 = -1
        ${If} $0 = 0
          StrCpy $0 "$INSTDIR\uninstall.exe"
          ${GetParameters} $1
          Call un.KitionGoesOnAsAdministrator
        ${EndIf}
        MessageBox MB_OK|MB_ICONEXCLAMATION "Only an administrator can change the folder Kition is in:$\n$\n$INSTDIR$\n$\nKition was not removed. To remove it, uninstall it with the account you use Kition with, and allow the change when Windows asks. An account that is no administrator's cannot do that." /SD IDOK
        SetErrorLevel 2
        Quit
      ${EndIf}
    ${EndIf}
    Pop $1
    Pop $0
  FunctionEnd

  ; The first thing in the packager's section, for a way here that opened no window.
  Function un.KitionBeforeUninstall
    StrCpy $KitionFolder $INSTDIR
    Call un.KitionLooksAtFolder
    ${If} $KitionDenied = 1
      SetErrorLevel 2
      Quit
    ${EndIf}
  FunctionEnd
!macroend
