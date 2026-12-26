; Bari Biz! POS — Standalone Enterprise Installer (Windows 8 / 8.1 / 10 / 11)
; Bundles ONLY BariBiz.exe (Rust + Slint + SQLite WAL/FTS5 + Built-in Direct-SQLite Wi-Fi Sync Server :8080 + UDP Auto-Discovery :45880)
; ZERO external dependencies: no baribiz-server.exe, no Go, no Rust, no PostgreSQL, no VC++ Redistributable required!

#define MyAppName "Bari Biz!"
#define MyAppVersion "1.1.0"
#define MyAppPublisher "Bari Biz! POS Systems"
#define MyAppExeName "BariBiz.exe"

[Setup]
AppId={{8E4C7A21-6D4B-4F3A-9C12-BARIBIZPOS01}}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\BariBiz\app
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=BariBiz_Setup_v{#MyAppVersion}
SetupIconFile=..\desktop\assets\baribiz.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Desktop (Ish stoli) ga Bari Biz! yorlig'ini yaratish"; GroupDescription: "Qo'shimcha:"; Flags: checkedonce
Name: "autostart"; Description: "Windows yonganda Bari Biz! POS avtomatik ochilsin (Monoblok rejimi)"; GroupDescription: "Qo'shimcha:"; Flags: unchecked
Name: "xprinter"; Description: "Xprinter printer haydovchisini o'rnatish (printer ulangan bo'lsa tavsiya etiladi)"; GroupDescription: "Printer:"; Flags: unchecked; Check: XprinterDriverBundled
Name: "cleanreset"; Description: "Eski baza / demo tovarlarni tozalab 0 dan toza o'rnatish (Yangi monoblok uchun)"; GroupDescription: "Ma'lumotlar bazasi:"; Flags: unchecked

[Files]
Source: "..\dist\BariBiz_POS\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\desktop\assets\baribiz.ico"; DestDir: "{app}"; Flags: ignoreversion
; Optional: place the vendor driver at installer\drivers\XprinterDriver.exe (build still succeeds without it)
Source: "drivers\XprinterDriver.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall skipifsourcedoesntexist; Tasks: xprinter

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"
Name: "{group}\{#MyAppName} O'chirish"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"; Tasks: desktopicon
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"; Tasks: autostart

[Run]
Filename: "netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Bari Biz! POS Wi-Fi"""; Flags: runhidden; Check: IsAdminInstallMode; StatusMsg: "Wi-Fi sinxronizatsiya porti sozlanmoqda..."
Filename: "netsh.exe"; Parameters: "advfirewall firewall add rule name=""Bari Biz! POS Wi-Fi"" dir=in action=allow protocol=TCP localport=8080 profile=private"; Flags: runhidden; Check: IsAdminInstallMode
Filename: "netsh.exe"; Parameters: "advfirewall firewall add rule name=""Bari Biz! POS Wi-Fi"" dir=in action=allow protocol=UDP localport=45880 profile=private"; Flags: runhidden; Check: IsAdminInstallMode
; Vendor driver wizard (needs admin: Windows shows the UAC prompt). Not silent because vendor switches differ.
Filename: "{tmp}\XprinterDriver.exe"; Description: "Xprinter haydovchisini o'rnatish"; StatusMsg: "Xprinter haydovchisi o'rnatilmoqda..."; Flags: shellexec waituntilterminated skipifdoesntexist; Verb: "runas"; Tasks: xprinter
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; Description: "Bari Biz! POS ni hozir ishga tushirish"; Flags: nowait postinstall skipifsilent

[Code]
function XprinterDriverBundled: Boolean;
begin
  // The task is only offered when the installer was built with the driver file next to this script.
  Result := FileExists(ExpandConstant('{#SourcePath}\drivers\XprinterDriver.exe'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/IM BariBiz.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/IM baribiz-server.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(300);
  // Remove legacy external server binary & stale JSON cache so old demo products never come back
  DeleteFile(ExpandConstant('{app}\baribiz-server.exe'));
  DeleteFile(ExpandConstant('{localappdata}\BariBiz\server_sync_data.json'));
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssInstall) and WizardIsTaskSelected('cleanreset') then
  begin
    DeleteFile(ExpandConstant('{localappdata}\BariBiz\baribiz.db'));
    DeleteFile(ExpandConstant('{localappdata}\BariBiz\baribiz.db-wal'));
    DeleteFile(ExpandConstant('{localappdata}\BariBiz\baribiz.db-shm'));
    DeleteFile(ExpandConstant('{localappdata}\BariBiz\server_sync_data.json'));
  end;
end;
