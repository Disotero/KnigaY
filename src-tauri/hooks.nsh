; Flush Explorer's icon cache after install/upgrade: an in-place update
; replaces the exe under the same path, and shortcuts otherwise keep the
; old picture until a full manual cache rebuild.
; SHCNE_ASSOCCHANGED = 0x08000000, SHCNF_IDLIST = 0x0.
!macro NSIS_HOOK_POSTINSTALL
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x0, p0, p0)'
!macroend
!macro NSIS_HOOK_POSTUPDATE
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x0, p0, p0)'
!macroend
