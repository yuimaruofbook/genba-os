; 現場OS の Windows インストーラー（Inno Setup 6）
;   ビルド: iscc /DAppVersion=0.1.0 installer\genba-os.iss  （先に backend を release ビルドしておく）
;   管理者権限は不要。プログラムもデータ（{app}\data）もユーザーのフォルダに置く。
#ifndef AppVersion
  #error AppVersion を /DAppVersion=x.y.z で指定してください
#endif

[Setup]
AppId={{7C0B2C0E-5B0E-4E0B-9B5C-6E1D5A9F3A71}
AppName=現場OS
AppVersion={#AppVersion}
AppPublisher=yuimaruofbook
AppPublisherURL=https://github.com/yuimaruofbook/genba-os
AppSupportURL=https://github.com/yuimaruofbook/genba-os/issues
DefaultDirName={localappdata}\Programs\GenbaOS
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; 起動中の現場OSは下の StopApp で止める
CloseApplications=no
OutputDir=..\dist-installer
OutputBaseFilename=genba-os-setup-windows-x64
UninstallDisplayName=現場OS
UninstallDisplayIcon={sys}\shell32.dll,13
WizardStyle=modern

[Languages]
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[Tasks]
Name: "desktopicon"; Description: "デスクトップにアイコンを作成する"

[Files]
Source: "..\backend\target\release\genba-os.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\現場OS"; Filename: "{app}\genba-os.exe"; WorkingDir: "{app}"; IconFilename: "{sys}\shell32.dll"; IconIndex: 13
Name: "{autodesktop}\現場OS"; Filename: "{app}\genba-os.exe"; WorkingDir: "{app}"; IconFilename: "{sys}\shell32.dll"; IconIndex: 13; Tasks: desktopicon

[Run]
Filename: "{app}\genba-os.exe"; WorkingDir: "{app}"; Description: "現場OS を起動する"; Flags: nowait postinstall skipifsilent

[Code]
// このフォルダの genba-os.exe だけを止める（別の場所で動いている現場OSには触らない）。DB は WAL なので強制終了しても壊れない。
procedure StopApp;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{app}\genba-os.exe');
  StringChangeEx(Exe, '''', '''''', True);
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -Command "Get-Process genba-os -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq ''' + Exe + ''' } | ForEach-Object { $_.Kill(); $_.WaitForExit(10000) }"',
    '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopApp;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  if CurUninstallStep = usUninstall then
    StopApp;
  if CurUninstallStep <> usPostUninstall then
    exit;
  Data := ExpandConstant('{app}\data');
  // サイレント実行ではデータを必ず残す
  if UninstallSilent or not DirExists(Data) then
    exit;
  if MsgBox('登録したデータ（アプリ・レコード・添付ファイル・バックアップ）も削除しますか？' + #13#10#13#10 +
    Data + #13#10#13#10 + '「はい」を選ぶと元に戻せません。「いいえ」なら残り、再インストールすると続きから使えます。',
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
  begin
    if DelTree(Data, True, True, True) then
      RemoveDir(ExpandConstant('{app}'))
    else
      MsgBox('一部のデータを削除できませんでした。手動で削除してください:' + #13#10 + Data, mbError, MB_OK);
  end;
end;
