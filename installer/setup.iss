; Optional Inno Setup 6 Script for SwiftBopo輸入法 (Windows 10/11 x64)
; Can be compiled with `iscc installer\setup.iss` if Inno Setup 6 is installed.

#define MyAppName "SwiftBopo輸入法"
#define MyAppVersion "1.2.0"
#define MyAppPublisher "SwiftBopo Project"
#define MyAppExeName "zhuyin-server.exe"

[Setup]
AppId={{E4A7B312-9C51-4F8A-B612-8D3C7E5A9104}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\SwiftBopo
DefaultGroupName={#MyAppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
OutputDir=..\dist
OutputBaseFilename=SwiftBopo-InnoSetup-x64
SetupIconFile=..\icon\swiftbopo.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "chinesetrad"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"

[Files]
Source: "..\target\release\zhuyin_tsf_dll.dll"; DestDir: "{app}"; Flags: ignoreversion regserver restartreplace
Source: "..\target\release\zhuyin-server.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\zhuyin-sandbox.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\zhuyin-dict-builder.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\data\compiled\zhuyin.bin"; DestDir: "{app}\data"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\SwiftBopo輸入法背景服務"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\SwiftBopo輸入法設定"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--settings"
Name: "{group}\SwiftBopo輸入法獨立測試台 (Sandbox)"; Filename: "{app}\zhuyin-sandbox.exe"; Parameters: "gui"
Name: "{group}\解除安裝 {#MyAppName}"; Filename: "{uninstallexe}"

[Registry]
Root: HKLM; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "SwiftBopo"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即啟動 SwiftBopo輸入法背景服務"; Flags: nowait postinstall skipifsilent runasoriginaluser
