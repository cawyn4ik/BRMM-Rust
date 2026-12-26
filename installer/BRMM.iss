#define Payload "..\target\BRMM-Windows-x64"
[Setup]
AppId=BRMM-Rust-Windows-x64
AppName=BRMM Rust
AppVersion={#AppVersion}
AppPublisher=cawyn4ik
AppPublisherURL=https://github.com/cawyn4ik/BRMM-Rust
AppUpdatesURL=https://github.com/cawyn4ik/BRMM-Rust/releases
DefaultDirName={localappdata}\Programs\BRMM-Rust
DefaultGroupName=BRMM Rust
DisableProgramGroupPage=yes
DisableDirPage=no
AllowNoIcons=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\assets\brmm.ico
UninstallDisplayIcon={app}\brmm.ico
OutputDir=..\target\release-assets
OutputBaseFilename=BRMM-{#AppVersion}-Setup-x64
VersionInfoVersion={#AppVersion}.0
VersionInfoDescription=Установка BRMM Rust
VersionInfoCompany=cawyn4ik
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=no
UninstallDisplayName=BRMM Rust

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; Flags: unchecked

[Files]
Source: "..\target\installer-tools\MicrosoftEdgeWebview2Setup.exe"; Flags: dontcopy
Source: "{#Payload}\BRMM.exe"; DestDir: "{app}"; Flags: ignoreversion
#ifdef WithLoader
Source: "{#Payload}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
#endif
Source: "{#Payload}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Payload}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\brmm.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\BRMM Rust"; Filename: "{app}\BRMM.exe"; WorkingDir: "{app}"; IconFilename: "{app}\brmm.ico"
Name: "{userdesktop}\BRMM Rust"; Filename: "{app}\BRMM.exe"; WorkingDir: "{app}"; IconFilename: "{app}\brmm.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\BRMM.exe"; WorkingDir: "{app}"; Description: "Запустить BRMM Rust"; Flags: nowait postinstall skipifsilent

[Code]
const
  RuntimeKey = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function RuntimeInstalled(Root: Integer): Boolean;
var
  Version: String;
begin
  Result := RegQueryStringValue(Root, RuntimeKey, 'pv', Version)
    and (Version <> '') and (Version <> '0.0.0.0');
end;

function HasWebView2: Boolean;
begin
  Result := RuntimeInstalled(HKLM32) or RuntimeInstalled(HKCU);
end;

function UpdateReadyMemo(Space, NewLine, UserInfo, DirInfo, TypeInfo, ComponentsInfo,
                         GroupInfo, TasksInfo: String): String;
begin
  Result := DirInfo + NewLine + NewLine + TasksInfo;
  if not HasWebView2 then
    Result := Result + NewLine + NewLine +
      'Также будет загружен и установлен Microsoft Edge WebView2 Runtime. Требуется подключение к интернету.';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if HasWebView2 then Exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  if not Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install',
              '', SW_HIDE, ewWaitUntilTerminated, Code) or not HasWebView2 then
    Result := 'Не удалось установить Microsoft Edge WebView2 Runtime. Проверьте интернет или установите WebView2 с сайта Microsoft и повторите попытку.';
end;
