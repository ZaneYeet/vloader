; Vloader Custom Windows Glass + AMOLED Ripple NSIS Installer Hooks
!define MUI_BGCOLOR "000000"
!define MUI_TEXTCOLOR "F4F4F5"
!define MUI_CUSTOMFUNCTION_GUIINIT VloaderGlassInit

Function VloaderGlassInit
  ; Hide standard NSIS window and run the custom Windows Glass + AMOLED Ripple wizard
  ShowWindow $HWNDPARENT 0
  InitPluginsDir
  File "/oname=$PLUGINSDIR\vloader-fx.exe" "c:\Users\ahnaf\.gemini\antigravity\scratch\vloader-desktop\src-tauri\target_out\release\vloader-fx.exe"
  ExecWait '"$PLUGINSDIR\vloader-fx.exe" --wizard "$EXEPATH" "$INSTDIR"'
  Quit
FunctionEnd
