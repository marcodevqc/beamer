; T29: right-click "Send with Beamer" on files and folders. SHCTX follows the install mode (per user or all users).
; Windows starts one Beamer per selected file; the running app collects them (single-instance).
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "Software\Classes\*\shell\Beamer" "" "Send with Beamer"
  WriteRegStr SHCTX "Software\Classes\*\shell\Beamer" "Icon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "Software\Classes\*\shell\Beamer\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "Software\Classes\Directory\shell\Beamer" "" "Send with Beamer"
  WriteRegStr SHCTX "Software\Classes\Directory\shell\Beamer" "Icon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "Software\Classes\Directory\shell\Beamer\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey SHCTX "Software\Classes\*\shell\Beamer"
  DeleteRegKey SHCTX "Software\Classes\Directory\shell\Beamer"
!macroend
