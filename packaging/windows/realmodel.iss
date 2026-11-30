#if Ver < EncodeVer(7, 0, 0)
  #error Inno Setup 7 required
#endif
#define AppVersion GetStringFileInfo(AppExe, "ProductVersion")

[Setup]
AppId=com.realmodel.verifier
AppName=RealModel
AppVersion={#AppVersion}
AppPublisher=Aurora Interactive Entertainment
VersionInfoVersion={#GetVersionNumbersString(AppExe)}
VersionInfoProductTextVersion={#AppVersion}
OutputBaseFilename=RealModel-{#AppVersion}-windows-x64
SetupIconFile=..\..\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\realmodel.exe
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\RealModel
DefaultGroupName=RealModel
AllowNoIcons=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
WizardStyle=modern
WizardSizePercent=124,100
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "zhcn"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Bootstrap}"; Flags: dontcopy noencryption

[Icons]
Name: "{group}\RealModel"; Filename: "{app}\realmodel.exe"

[Run]
Filename: "{app}\realmodel.exe"; Flags: nowait runasoriginaluser; Check: IsUpdateRestart

[Code]
function IsUpdateRestart: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/REALMODELUPDATE') = 0 then begin Result := True; Exit; end;
end;

const
  RuntimeKey = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasRuntime(Root: Integer): Boolean;
var
  Version: String;
  Packed: Int64;
begin
  Result := RegQueryStringValue(Root, RuntimeKey, 'pv', Version) and
            StrToVersion(Version, Packed) and (Packed > 0);
end;

#include "editorial.iss"

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExitCode: Integer;
begin
  Result := '';
  if HasRuntime(HKLM32) or HasRuntime(HKCU) then Exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  if not Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install', '',
              SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) or
              not (HasRuntime(HKLM32) or HasRuntime(HKCU)) then
    Result := '安装 RealModel 需要 Microsoft Edge WebView2 Runtime。请检查网络，或安装微软提供的离线运行时，然后重试。';
end;
