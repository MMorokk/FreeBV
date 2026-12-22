; Inno Setup script for the FreeBV Windows installer.
;
; Built by .github/workflows/release.yml. To build by hand (Inno Setup 6):
;
;   iscc /DAppVersion=0.1.0-alpha.1 /DSourceDir=C:\path\to\unzipped\freebv ^
;        /Odist packaging\windows\freebv.iss
;
; SourceDir must hold freebv.exe, pdfium.dll, README.md and LICENSE (the
; contents of the release zip).
;
; The installer installs for the current user by default (no admin prompt)
; and offers "install for all users" in a dialog. File associations are
; opt-in tasks, unchecked by default.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<folder with freebv.exe and pdfium.dll>
#endif

; VersionInfoVersion must be numeric: 0.1.0-alpha.1 -> 0.1.0
#define NumericVersion Copy(AppVersion, 1, (Pos("-", AppVersion) > 0 ? Pos("-", AppVersion) - 1 : Len(AppVersion)))

#define AppExe "freebv.exe"
#define BoardProgId "FreeBV.Board"
#define PdfProgId "FreeBV.Pdf"

[Setup]
; Never change AppId: Windows uses it to find an existing install to upgrade.
AppId={{3B1E5D0A-7C2F-4A8E-9E61-5F0B2C8D4A17}
AppName=FreeBV
AppVersion={#AppVersion}
AppVerName=FreeBV {#AppVersion}
AppPublisher=FreeBV contributors
AppPublisherURL=https://github.com/MMorokk/FreeBV
AppSupportURL=https://github.com/MMorokk/FreeBV/issues
AppUpdatesURL=https://github.com/MMorokk/FreeBV/releases
VersionInfoVersion={#NumericVersion}
DefaultDirName={autopf}\FreeBV
DefaultGroupName=FreeBV
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=freebv-{#AppVersion}-windows-x86_64-setup
SetupIconFile=freebv.ico
UninstallDisplayIcon={app}\freebv.ico
UninstallDisplayName=FreeBV
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ChangesAssociations=yes
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: assocboards; Description: "Boardview files (.brd .bvr .bdv .fz .cad .gcd .asc .kicad_pcb .hyp .cvg .alg .epro .tvw .cae .cst .PcbDoc)"; GroupDescription: "Open these files with FreeBV:"; Flags: unchecked
Name: assocpdf; Description: "PDF files (adds FreeBV to ""Open with""; pick it as the default in Windows Settings)"; GroupDescription: "Open these files with FreeBV:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "freebv.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\FreeBV"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\freebv.ico"; Comment: "PCB boardview viewer"
Name: "{autodesktop}\FreeBV"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\freebv.ico"; Tasks: desktopicon

[Registry]
; "Open with" entry and the Default Apps page. These only offer FreeBV; they
; do not take over any file type, so they are always written.
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "FreeBV"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\freebv.ico"
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\FreeBV"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\FreeBV\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "FreeBV"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\FreeBV\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Free and open source PCB boardview viewer"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "FreeBV"; ValueData: "Software\FreeBV\Capabilities"; Flags: uninsdeletevalue

; ProgIds the file types point at.
Root: HKA; Subkey: "Software\Classes\{#BoardProgId}"; ValueType: string; ValueName: ""; ValueData: "Boardview file"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\{#BoardProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\freebv.ico"
Root: HKA; Subkey: "Software\Classes\{#BoardProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\{#PdfProgId}"; ValueType: string; ValueName: ""; ValueData: "PDF schematic"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\{#PdfProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\freebv.ico"
Root: HKA; Subkey: "Software\Classes\{#PdfProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""

; Every type is listed under Capabilities and "Open with" (harmless). With a
; task ticked, the boardview types are also made FreeBV's by default.
#define Board(str Ext) \
  "Root: HKA; Subkey: ""Software\FreeBV\Capabilities\FileAssociations""; ValueType: string; ValueName: ""." + Ext + """; ValueData: """ + BoardProgId + """" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\Applications\" + AppExe + "\SupportedTypes""; ValueType: string; ValueName: ""." + Ext + """; ValueData: """"" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\." + Ext + "\OpenWithProgids""; ValueType: string; ValueName: """ + BoardProgId + """; ValueData: """"; Flags: uninsdeletevalue" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\." + Ext + """; ValueType: string; ValueName: """"; ValueData: """ + BoardProgId + """; Flags: uninsdeletevalue; Tasks: assocboards" + NewLine
#emit Board("brd")
#emit Board("bvr")
#emit Board("bdv")
#emit Board("fz")
#emit Board("cad")
#emit Board("gcd")
#emit Board("asc")
#emit Board("kicad_pcb")
#emit Board("hyp")
#emit Board("cvg")
#emit Board("alg")
#emit Board("epro")
#emit Board("tvw")
#emit Board("cae")
#emit Board("cst")
#emit Board("pcbdoc")

; PDFs: never overwrite the existing default (Windows ignores it anyway
; once the user has picked an app). Ticking the task adds FreeBV to the
; .pdf "Open with" list so it can be chosen.
Root: HKA; Subkey: "Software\FreeBV\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "{#PdfProgId}"
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "{#PdfProgId}"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocpdf

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,FreeBV}"; Flags: nowait postinstall skipifsilent
