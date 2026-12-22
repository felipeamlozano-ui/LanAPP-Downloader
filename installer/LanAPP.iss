; Instalador do LanAPP Downloader (Inno Setup 6)
#define MyAppName "LanAPP Downloader"
#define MyAppVersion "0.1.1"
#define MyAppPublisher "LanAPP"
#define MyAppURL "https://github.com/felipeamlozano-ui/LanAPP-Downloader"
#define MyAppExeName "webhook_musicas.exe"

[Setup]
AppId={{8F3B4A7E-2D9C-4E1A-9F5B-7C6D2E0A1B4C}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Programs\LanAPP Downloader
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=dist
OutputBaseFilename=LanAPP-Downloader-Setup
SetupIconFile=..\app.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
DisableProgramGroupPage=yes

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "installffmpeg"; Description: "Verificar e instalar FFmpeg automaticamente via winget (recomendado para MP3/MP4)"; GroupDescription: "Dependências:"
Name: "installagy"; Description: "Instalar Antigravity CLI (agy) e solicitar login (identificação inteligente de músicas)"; GroupDescription: "Dependências:"

[Files]
Source: "..\target\release\webhook_musicas.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\app.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\.env.example"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\.env.example"; DestDir: "{app}"; DestName: ".env"; Flags: onlyifdoesntexist
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "setup-agy.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#YtDlpPath}"; DestDir: "{app}\bin"; DestName: "yt-dlp.exe"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\app.ico"
Name: "{group}\Desinstalar {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\app.ico"; Tasks: desktopicon

[Run]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command ""if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {{ if (Get-Command winget -ErrorAction SilentlyContinue) {{ winget install -e --id Gyan.FFmpeg --accept-package-agreements --accept-source-agreements }} }}"""; StatusMsg: "Verificando/instalando FFmpeg via winget..."; Tasks: installffmpeg; Flags: runhidden waituntilterminated
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\setup-agy.ps1"""; StatusMsg: "Configurando Antigravity CLI (agy) e login..."; Tasks: installagy; Flags: waituntilterminated skipifsilent
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
