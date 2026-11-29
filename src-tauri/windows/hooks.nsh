; (21/10) Hooks del instalador NSIS de SimFleet (bundle.windows.nsis.installerHooks).
;
; Tras instalar o actualizar, avisa a Windows de que los iconos cambiaron. La
; barra de tareas agrupa la app bajo el acceso del menú Inicio (mismo
; AppUserModelID) y le pone el icono de ese acceso, que Windows saca de su
; caché: sin esto, al actualizar encima de una versión con otro logo seguía
; saliendo el icono viejo.

!macro NSIS_HOOK_POSTINSTALL
  ; (29/11) Register the `simfleet://` URL scheme so the licence e-mails can
  ; open the app. Per-user (HKCU) so it works without admin. Opening it just
  ; launches simfleet.exe; single-instance brings the running window to front.
  WriteRegStr HKCU "Software\Classes\simfleet" "" "URL:SimFleet Protocol"
  WriteRegStr HKCU "Software\Classes\simfleet" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\simfleet\DefaultIcon" "" '"$INSTDIR\simfleet.exe",0'
  WriteRegStr HKCU "Software\Classes\simfleet\shell\open\command" "" '"$INSTDIR\simfleet.exe" "%1"'

  ; SHCNE_ASSOCCHANGED (0x08000000) + SHCNF_IDLIST (0): refresca los iconos del Explorador.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ; Rehace la caché de iconos. El instalador es de 32 bits: en Windows de 64 bits
  ; ie4uinit sólo existe en System32, al que se llega por Sysnative.
  ${If} ${FileExists} "$WINDIR\Sysnative\ie4uinit.exe"
    ExecWait '"$WINDIR\Sysnative\ie4uinit.exe" -show'
  ${ElseIf} ${FileExists} "$SYSDIR\ie4uinit.exe"
    ExecWait '"$SYSDIR\ie4uinit.exe" -show'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Remove the `simfleet://` URL scheme registered on install.
  DeleteRegKey HKCU "Software\Classes\simfleet"
!macroend
