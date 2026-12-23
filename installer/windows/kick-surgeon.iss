; Kick Surgeon installer for Windows (Inno Setup 6).
;
; Built by scripts/release-windows.sh, which stages the files and passes:
;   /DAppVersion=0.9.0-beta.1   the version as shown
;   /DNumericVersion=0.9.0.0    the file version (numbers only)
;   /DStage=<dir>               the staged "Kick Surgeon.vst3", "Kick Surgeon.clap", "Kick Surgeon.exe"
;   /DOutDir=<dir>              where the installer goes
;
; It installs the plug-ins in the standard system folders (Common Files\VST3 and \CLAP) and the
; app in Program Files, each one optional, and registers an uninstaller.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.0.0.0"
#endif
#ifndef Stage
  #define Stage "..\..\dist\stage-windows"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

#define AppName "Kick Surgeon"

[Setup]
; Never change the AppId: Windows uses it to find an installed copy to upgrade or remove.
AppId={{6B1E3C52-0F57-4C8B-9E2A-5C1D7A4F9B30}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Kick Surgeon contributors
AppPublisherURL=https://github.com/sonoalex/kick-surgeon
AppSupportURL=https://github.com/sonoalex/kick-surgeon/issues
AppUpdatesURL=https://github.com/sonoalex/kick-surgeon/releases
VersionInfoVersion={#NumericVersion}
VersionInfoProductName={#AppName}
VersionInfoCopyright=GPL-3.0-or-later, Kick Surgeon contributors
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutDir}
OutputBaseFilename=Kick-Surgeon-{#AppVersion}-Windows-Setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; 64-bit only, like the plug-ins.
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The system plug-in folders (Common Files) need administrator rights.
PrivilegesRequired=admin
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppName}.exe

[Types]
Name: "full"; Description: "VST3, CLAP and the standalone app"
Name: "custom"; Description: "Choose"; Flags: iscustom

[Components]
Name: "vst3"; Description: "VST3 plug-in (Ableton Live, Cubase, FL Studio, Studio One...)"; Types: full custom
Name: "clap"; Description: "CLAP plug-in (Bitwig, Reaper...)"; Types: full custom
Name: "app"; Description: "Standalone app (plays the kick without a DAW)"; Types: full custom

[Files]
Source: "{#Stage}\{#AppName}.vst3\*"; DestDir: "{commoncf64}\VST3\{#AppName}.vst3"; Components: vst3; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#Stage}\{#AppName}.clap"; DestDir: "{commoncf64}\CLAP"; Components: clap; Flags: ignoreversion
Source: "{#Stage}\{#AppName}.exe"; DestDir: "{app}"; Components: app; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Stage}\READ ME.txt"; DestDir: "{app}"; Flags: ignoreversion isreadme

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppName}.exe"; Components: app
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\{#AppName}.exe"; Description: "Open {#AppName} now"; Components: app; Flags: nowait postinstall skipifsilent unchecked

[UninstallDelete]
; The plug-in bundle is a folder: remove what is left of it. Presets, the library and exports
; live in %APPDATA%\Kick Surgeon and are kept.
Type: filesandordirs; Name: "{commoncf64}\VST3\{#AppName}.vst3"
