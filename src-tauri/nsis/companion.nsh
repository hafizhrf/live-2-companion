; Live2Companion installer pages (included through bundle.windows.nsis.installerHooks).
;
; 1. Claude Code (her brain): installed and signed in? Buttons open the official installer or
;    `claude auth login` in PowerShell; "Check again" re-checks. Continuing without it is fine.
; 2. Her voice: install it (the app downloads ~9 GB in the background after setup, into the
;    chosen folder), use an existing GPT-SoVITS folder, or no voice for weaker laptops.
;
; The choice is saved to %APPDATA%\dev.live2companion.app\install-setup.json; the app applies it
; on first start and opens its setup guide while the voice is not ready yet.

!include nsDialogs.nsh
!include LogicLib.nsh

; ---------------------------------------------------------------- state

Var ClaudeExe
Var ClaudeState       ; ready | nologin | missing
Var hClaudeStatus
Var hClaudeInstall
Var hClaudeLogin

Var GpuName
Var VoiceChoice       ; install | existing | none (empty = page skipped)
Var VoiceDir          ; where to install
Var ExistingDir       ; an existing GPT-SoVITS folder
Var hRadioInstall
Var hRadioExisting
Var hRadioNone
Var hVoiceDir
Var hVoiceBrowse
Var hExistingDir
Var hExistingBrowse
Var hSpace

!define COMPANION_CONFIG_DIR "$APPDATA\dev.live2companion.app"
; Download + unpacking need about this much free space (GB).
!define COMPANION_NEEDED_GB 20

; ---------------------------------------------------------------- Claude Code

Function CompanionFindClaude
  StrCpy $ClaudeExe ""
  ; The PATH of a running installer is not refreshed after installing, so look in the
  ; usual places first (native installer, npm), then on PATH.
  ${If} ${FileExists} "$PROFILE\.local\bin\claude.exe"
    StrCpy $ClaudeExe "$PROFILE\.local\bin\claude.exe"
  ${ElseIf} ${FileExists} "$APPDATA\npm\claude.cmd"
    StrCpy $ClaudeExe "$APPDATA\npm\claude.cmd"
  ${Else}
    nsExec::ExecToStack 'cmd /c where claude'
    Pop $0
    Pop $1
    ${If} $0 == 0
      ; First line of `where` output.
      ${StrLoc} $2 $1 "$\r" ">"
      ${If} $2 != ""
        StrCpy $1 $1 $2
      ${EndIf}
      StrCpy $ClaudeExe $1
    ${EndIf}
  ${EndIf}
FunctionEnd

Function CompanionCheckClaude
  Call CompanionFindClaude
  ${If} $ClaudeExe == ""
    StrCpy $ClaudeState "missing"
    Return
  ${EndIf}
  nsExec::ExecToStack '"$ClaudeExe" auth status --json'
  Pop $0
  Pop $1
  ${StrLoc} $2 $1 '"loggedIn": true' ">"
  ${If} $0 == 0
  ${AndIf} $2 != ""
    StrCpy $ClaudeState "ready"
  ${Else}
    StrCpy $ClaudeState "nologin"
  ${EndIf}
FunctionEnd

Function CompanionShowClaude
  ${If} $ClaudeState == "ready"
    ${NSD_SetText} $hClaudeStatus "✓  Claude Code is installed and signed in. All set."
    EnableWindow $hClaudeInstall 0
    EnableWindow $hClaudeLogin 0
  ${ElseIf} $ClaudeState == "nologin"
    ${NSD_SetText} $hClaudeStatus "Claude Code is installed, but not signed in. Click Sign in, finish in the window that opens, then Check again."
    EnableWindow $hClaudeInstall 0
    EnableWindow $hClaudeLogin 1
  ${Else}
    ${NSD_SetText} $hClaudeStatus "Claude Code is not installed yet. Click Install: PowerShell runs the official installer. Then Sign in and Check again."
    EnableWindow $hClaudeInstall 1
    EnableWindow $hClaudeLogin 0
  ${EndIf}
FunctionEnd

Function OnClaudeInstall
  ExecShell "open" "powershell.exe" `-NoExit -Command "irm https://claude.ai/install.ps1 | iex"`
FunctionEnd

Function OnClaudeLogin
  ExecShell "open" "powershell.exe" `-NoExit -Command "& '$ClaudeExe' auth login"`
FunctionEnd

Function OnClaudeCheck
  Call CompanionCheckClaude
  Call CompanionShowClaude
FunctionEnd

Function PageClaude
  Call SkipIfPassive
  Call CompanionCheckClaude
  !insertmacro MUI_HEADER_TEXT "Huohuo's brain: Claude Code" "She thinks with Claude Code, signed in with your own Claude account."
  nsDialogs::Create 1018
  Pop $0

  ${NSD_CreateLabel} 0 0 100% 30u ""
  Pop $hClaudeStatus

  ${NSD_CreateButton} 0 38u 92u 15u "Install Claude Code"
  Pop $hClaudeInstall
  ${NSD_OnClick} $hClaudeInstall OnClaudeInstall
  ${NSD_CreateButton} 98u 38u 60u 15u "Sign in"
  Pop $hClaudeLogin
  ${NSD_OnClick} $hClaudeLogin OnClaudeLogin
  ${NSD_CreateButton} 164u 38u 64u 15u "Check again"
  Pop $0
  ${NSD_OnClick} $0 OnClaudeCheck

  ${NSD_CreateLabel} 0 70u 100% 36u "You can continue without it and finish this later in the app (Settings → Claude). Until Claude Code is signed in, Huohuo can't answer questions."
  Pop $0
  SetCtlColors $0 "808080" "transparent"

  Call CompanionShowClaude
  nsDialogs::Show
FunctionEnd

Function PageClaudeLeave
FunctionEnd

; ---------------------------------------------------------------- voice

Function CompanionShowSpace
  ${NSD_GetText} $hVoiceDir $0
  ${GetRoot} $0 $1
  ${If} $1 == ""
    ${NSD_SetText} $hSpace ""
    Return
  ${EndIf}
  ${DriveSpace} "$1\" "/D=F /S=G" $2
  ${If} $2 < ${COMPANION_NEEDED_GB}
    ${NSD_SetText} $hSpace "$2 GB free on $1 (about ${COMPANION_NEEDED_GB} GB needed while installing): pick another drive."
  ${Else}
    ${NSD_SetText} $hSpace "$2 GB free on $1 (about ${COMPANION_NEEDED_GB} GB needed while installing, ~10 GB after)."
  ${EndIf}
FunctionEnd

Function CompanionShowVoice
  ${NSD_GetState} $hRadioInstall $0
  ${NSD_GetState} $hRadioExisting $1
  ${If} $0 == ${BST_CHECKED}
    EnableWindow $hVoiceDir 1
    EnableWindow $hVoiceBrowse 1
  ${Else}
    EnableWindow $hVoiceDir 0
    EnableWindow $hVoiceBrowse 0
  ${EndIf}
  ${If} $1 == ${BST_CHECKED}
    EnableWindow $hExistingDir 1
    EnableWindow $hExistingBrowse 1
  ${Else}
    EnableWindow $hExistingDir 0
    EnableWindow $hExistingBrowse 0
  ${EndIf}
FunctionEnd

Function OnVoiceRadio
  Pop $0
  Call CompanionShowVoice
FunctionEnd

Function OnVoiceBrowse
  ${NSD_GetText} $hVoiceDir $0
  nsDialogs::SelectFolderDialog "Where should Huohuo's voice go?" $0
  Pop $0
  ${If} $0 != "error"
    ; Install into a gpt-sovits subfolder of what was picked.
    ${NSD_SetText} $hVoiceDir "$0\gpt-sovits"
    Call CompanionShowSpace
  ${EndIf}
FunctionEnd

Function OnVoiceDirChange
  Pop $0
  Call CompanionShowSpace
FunctionEnd

Function OnExistingBrowse
  ${NSD_GetText} $hExistingDir $0
  nsDialogs::SelectFolderDialog "Your GPT-SoVITS folder (with api_v2.py)" $0
  Pop $0
  ${If} $0 != "error"
    ${NSD_SetText} $hExistingDir $0
  ${EndIf}
FunctionEnd

; The installer is a 32-bit program: Windows redirects its System32 to SysWOW64, where
; nvidia-smi.exe does not exist. Sysnative reaches the real (64-bit) System32.
Function CompanionRunGpuQuery
  StrCpy $1 ""
  ${If} ${FileExists} "$WINDIR\Sysnative\nvidia-smi.exe"
    StrCpy $1 "$WINDIR\Sysnative\nvidia-smi.exe"
  ${ElseIf} ${FileExists} "$WINDIR\System32\nvidia-smi.exe"
    StrCpy $1 "$WINDIR\System32\nvidia-smi.exe"
  ${ElseIf} ${FileExists} "$PROGRAMFILES64\NVIDIA Corporation\NVSMI\nvidia-smi.exe"
    StrCpy $1 "$PROGRAMFILES64\NVIDIA Corporation\NVSMI\nvidia-smi.exe"
  ${EndIf}
  ${If} $1 == ""
    Push ""
    Push 1
    Return
  ${EndIf}
  nsExec::ExecToStack '"$1" --query-gpu=name --format=csv,noheader'
FunctionEnd

Function PageVoice
  Call SkipIfPassive
  Call CompanionRunGpuQuery
  Pop $0
  Pop $GpuName
  ${If} $0 != 0
    StrCpy $GpuName ""
  ${Else}
    ${StrLoc} $1 $GpuName "$\r" ">"
    ${If} $1 != ""
      StrCpy $GpuName $GpuName $1
    ${EndIf}
  ${EndIf}
  ${If} $VoiceDir == ""
    StrCpy $VoiceDir "$LOCALAPPDATA\dev.live2companion.app\gpt-sovits"
  ${EndIf}

  !insertmacro MUI_HEADER_TEXT "Huohuo's voice" "She speaks Japanese with English subtitles, using your graphics card."
  nsDialogs::Create 1018
  Pop $0

  ${If} $GpuName != ""
    ${NSD_CreateLabel} 0 0 100% 10u "Graphics card: $GpuName"
  ${Else}
    ${NSD_CreateLabel} 0 0 100% 20u "No NVIDIA graphics card found. Her voice needs one, so she will use subtitles."
  ${EndIf}
  Pop $0

  ${NSD_CreateRadioButton} 0 22u 100% 10u "Install her voice: about 9 GB, downloaded by the app in the background"
  Pop $hRadioInstall
  ${NSD_OnClick} $hRadioInstall OnVoiceRadio
  ${NSD_CreateText} 12u 34u 220u 12u $VoiceDir
  Pop $hVoiceDir
  ${NSD_OnChange} $hVoiceDir OnVoiceDirChange
  ${NSD_CreateButton} 236u 33u 60u 14u "Browse…"
  Pop $hVoiceBrowse
  ${NSD_OnClick} $hVoiceBrowse OnVoiceBrowse
  ${NSD_CreateLabel} 12u 49u 284u 10u ""
  Pop $hSpace
  SetCtlColors $hSpace "808080" "transparent"

  ${NSD_CreateRadioButton} 0 64u 100% 10u "I already have GPT-SoVITS (the Windows package): use my folder, no download"
  Pop $hRadioExisting
  ${NSD_OnClick} $hRadioExisting OnVoiceRadio
  ${NSD_CreateText} 12u 76u 220u 12u $ExistingDir
  Pop $hExistingDir
  ${NSD_CreateButton} 236u 75u 60u 14u "Browse…"
  Pop $hExistingBrowse
  ${NSD_OnClick} $hExistingBrowse OnExistingBrowse

  ${NSD_CreateRadioButton} 0 96u 100% 10u "No voice (lighter): subtitles only, for weaker laptops"
  Pop $hRadioNone
  ${NSD_OnClick} $hRadioNone OnVoiceRadio

  ${NSD_CreateLabel} 0 112u 100% 20u "You can change this later in the app: Settings → Voice."
  Pop $0
  SetCtlColors $0 "808080" "transparent"

  ; Default: install with an NVIDIA GPU, otherwise no voice (and nothing else to pick).
  ${If} $GpuName == ""
    ${NSD_Check} $hRadioNone
    EnableWindow $hRadioInstall 0
    EnableWindow $hRadioExisting 0
  ${ElseIf} $VoiceChoice == "existing"
    ${NSD_Check} $hRadioExisting
  ${ElseIf} $VoiceChoice == "none"
    ${NSD_Check} $hRadioNone
  ${Else}
    ${NSD_Check} $hRadioInstall
  ${EndIf}
  Call CompanionShowVoice
  Call CompanionShowSpace
  nsDialogs::Show
FunctionEnd

Function PageVoiceLeave
  ${NSD_GetText} $hVoiceDir $VoiceDir
  ${NSD_GetText} $hExistingDir $ExistingDir
  ${NSD_GetState} $hRadioInstall $0
  ${NSD_GetState} $hRadioExisting $1
  ${If} $0 == ${BST_CHECKED}
    StrCpy $VoiceChoice "install"
    ${GetRoot} $VoiceDir $2
    ${If} $2 == ""
      MessageBox MB_ICONEXCLAMATION "Please choose a folder for her voice."
      Abort
    ${EndIf}
    ${DriveSpace} "$2\" "/D=F /S=G" $3
    ${If} $3 < ${COMPANION_NEEDED_GB}
      MessageBox MB_ICONEXCLAMATION "Only $3 GB free on $2. Her voice needs about ${COMPANION_NEEDED_GB} GB while installing: pick another drive."
      Abort
    ${EndIf}
  ${ElseIf} $1 == ${BST_CHECKED}
    StrCpy $VoiceChoice "existing"
    ${IfNot} ${FileExists} "$ExistingDir\api_v2.py"
      MessageBox MB_ICONEXCLAMATION "This folder has no api_v2.py. Pick the GPT-SoVITS folder itself."
      Abort
    ${EndIf}
    ${IfNot} ${FileExists} "$ExistingDir\runtime\python.exe"
      MessageBox MB_ICONEXCLAMATION "This GPT-SoVITS folder has no runtime\python.exe. Use the Windows package."
      Abort
    ${EndIf}
  ${Else}
    StrCpy $VoiceChoice "none"
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------- hand the choice to the app

!macro NSIS_HOOK_POSTINSTALL
  ${If} $VoiceChoice != ""
    CreateDirectory "${COMPANION_CONFIG_DIR}"
    ${WordReplace} "$VoiceDir" "\" "\\" "+" $R0
    ${WordReplace} "$ExistingDir" "\" "\\" "+" $R1
    ; UTF-16 with a BOM: folder names with any characters survive (the app decodes both).
    FileOpen $R2 "${COMPANION_CONFIG_DIR}\install-setup.json" w
    FileWriteUTF16LE /BOM $R2 `{"voice":"$VoiceChoice","installDir":"$R0","existingDir":"$R1"}`
    FileClose $R2
  ${EndIf}
!macroend
