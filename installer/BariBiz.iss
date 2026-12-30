; Bari Biz! kassa - Windows installer (Inno Setup 6, Windows 10 / 11).
; Bundles ONLY BariBiz.exe (Rust + Slint + SQLite, built-in Wi-Fi sync server :8080, UDP discovery :45880).
; No other runtime is needed (no VC++ redistributable, no Go, no PostgreSQL).
;
; Paths (must stay in step with the app):
;   program  %LOCALAPPDATA%\BariBiz\app\BariBiz.exe   (the updater swaps this file in place: desktop/src/updater.rs
;            works next to current_exe(), so BariBiz_prev.exe / BariBiz_new.exe / update_marker.json live here too)
;   data     %LOCALAPPDATA%\BariBiz\                    (baribiz.db, backups\, settings: bootstrap::resolve_permanent_data_dir)
; Upgrading (same AppId) reuses the previous folder and never touches the data folder.
; Uninstalling removes the program only; the data folder is deleted only when the user explicitly confirms it.
;
; Build (CI does this, see .github/workflows/exe.yml and ci.yml):
;   ISCC.exe /DSourceExe=<path to BariBiz.exe> /O<output dir> installer\BariBiz.iss
; Output: BariBiz-Setup-<version>.exe. Not code-signed yet (Windows SmartScreen warns, see docs/RELEASING.md).

; Kept equal to desktop/Cargo.toml by the CI job version-check; CI may also pass /DMyAppVersion=...
#ifndef MyAppVersion
#define MyAppVersion "1.1.0"
#endif
#define MyAppName "Bari Biz!"
#define MyAppPublisher "Bari Biz!"
#define MyAppURL "https://baribiz.uz/"
#define MyAppExeName "BariBiz.exe"
#ifndef SourceExe
#define SourceExe "..\dist\BariBiz_POS\BariBiz.exe"
#endif

[Setup]
; Never change AppId: it is how an upgrade finds the existing install (and its folder).
AppId={{8E4C7A21-6D4B-4F3A-9C12-BARIBIZPOS01}}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
VersionInfoVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
; Per-user install, no administrator rights needed (the updater must be able to replace the exe).
DefaultDirName={localappdata}\BariBiz\app
DisableDirPage=auto
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=BariBiz-Setup-{#MyAppVersion}
SetupIconFile=..\desktop\assets\baribiz.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; The running kassa is closed in PrepareToInstall; the Restart Manager is a second line of defence.
CloseApplications=force
RestartApplications=no

[Languages]
; Inno Setup has no Uzbek translation: the visible texts are overridden in [Messages] below, the rest stays English.
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
SetupAppTitle=O'rnatish
SetupWindowTitle=O'rnatish - %1
UninstallAppTitle=O'chirish
UninstallAppFullTitle=%1 - o'chirish
ButtonBack=< &Orqaga
ButtonNext=&Keyingi >
ButtonInstall=&O'rnatish
ButtonOK=OK
ButtonCancel=Bekor qilish
ButtonYes=&Ha
ButtonNo=&Yo'q
ButtonFinish=&Tugatish
ButtonBrowse=&Tanlash...
ExitSetupTitle=O'rnatishdan chiqish
ExitSetupMessage=O'rnatish tugamadi. Hozir chiqsangiz, dastur o'rnatilmaydi.%n%nKeyinroq o'rnatishni qayta ishga tushirishingiz mumkin.%n%nChiqilsinmi?
WelcomeLabel1=[name] o'rnatish dasturiga xush kelibsiz
WelcomeLabel2=Kompyuterga [name/ver] kassa dasturi o'rnatiladi.%n%nAgar kassa ochiq bo'lsa, u avtomatik yopiladi. Savdo ma'lumotlari (baza) saqlanib qoladi.
WizardSelectDir=O'rnatish papkasi
SelectDirDesc=[name] qayerga o'rnatilsin?
SelectDirLabel3=[name] quyidagi papkaga o'rnatiladi.
SelectDirBrowseLabel=Davom etish uchun "Keyingi" ni bosing. Boshqa papka kerak bo'lsa, "Tanlash..." ni bosing.
WizardSelectTasks=Qo'shimcha sozlamalar
SelectTasksDesc=Qo'shimcha nimalar qilinsin?
SelectTasksLabel2=Keraklilarini belgilang va "Keyingi" ni bosing.
WizardReady=O'rnatishga tayyor
ReadyLabel1=[name] o'rnatishga tayyor.
ReadyLabel2a=O'rnatish uchun "O'rnatish" ni, sozlamalarni o'zgartirish uchun "Orqaga" ni bosing.
ReadyLabel2b=O'rnatish uchun "O'rnatish" ni bosing.
ReadyMemoDir=O'rnatish papkasi:
ReadyMemoTasks=Qo'shimcha sozlamalar:
WizardPreparing=O'rnatishga tayyorlanmoqda
PreparingDesc=[name] o'rnatishga tayyorlanmoqda.
WizardInstalling=O'rnatilmoqda
InstallingLabel=Iltimos kuting, [name] o'rnatilmoqda.
StatusExtractFiles=Fayllar nusxalanmoqda...
StatusCreateIcons=Yorliqlar yaratilmoqda...
FinishedHeadingLabel=O'rnatish tugadi
FinishedLabelNoIcons=[name] kompyuterga o'rnatildi.
FinishedLabel=[name] kompyuterga o'rnatildi. Birinchi ochilishda ekranda QR-kod chiqadi: uni telefoningizda skanerlang.
ClickFinish=Chiqish uchun "Tugatish" ni bosing.
ConfirmUninstall=%1 kompyuterdan o'chirilsinmi?%n%nSavdo ma'lumotlari (baza) odatda saqlanib qoladi. Ularni ham o'chirish keyingi oynada alohida so'raladi.
UninstallStatusLabel=Iltimos kuting, %1 o'chirilmoqda.
UninstalledAll=%1 kompyuterdan o'chirildi.

[CustomMessages]
GroupExtra=Qo'shimcha:
GroupPrinter=Printer:
GroupDatabase=Ma'lumotlar bazasi:
TaskDesktopIcon=Ish stolida yorliq yaratish
TaskAutostart=Windows bilan birga ishga tushirish
TaskXprinter=Xprinter printer haydovchisini o'rnatish (printer ulangan bo'lsa)
TaskCleanReset=Eski bazani chetga olib, toza bazadan boshlash (eski baza zaxira sifatida saqlanadi)
RunNow=Bari Biz! ni hozir ishga tushirish
UninstallShortcut=Bari Biz! ni o'chirish
FirewallStatus=Wi-Fi sinxronlash porti sozlanmoqda...
XprinterStatus=Xprinter haydovchisi o'rnatilmoqda...
DeleteDataAsk=Ma'lumotlarni ham o'chirish?%n%nPapka: %1%n%nUnda savdolar, tovarlar, smenalar, zaxira nusxalar va sozlamalar bor. O'chirilsa, ularni qaytarib bo'lmaydi (serverga sinxronlanmagan savdolar yo'qoladi).%n%n"Yo'q" (tavsiya etiladi): dastur o'chadi, ma'lumotlar saqlanib qoladi va qayta o'rnatilganda o'zi topiladi.%n"Ha": ma'lumotlar ham butunlay o'chiriladi.
DeleteDataConfirm=DIQQAT! Barcha ma'lumotlar butunlay o'chiriladi va qaytarib bo'lmaydi.%n%nRostdan ham o'chirilsinmi?
DeleteDataFailed=Ma'lumotlar papkasini to'liq o'chirib bo'lmadi:%n%1%n%nUni qo'lda o'chirishingiz mumkin.

[Tasks]
Name: "desktopicon"; Description: "{cm:TaskDesktopIcon}"; GroupDescription: "{cm:GroupExtra}"
Name: "autostart"; Description: "{cm:TaskAutostart}"; GroupDescription: "{cm:GroupExtra}"; Flags: unchecked
Name: "xprinter"; Description: "{cm:TaskXprinter}"; GroupDescription: "{cm:GroupPrinter}"; Flags: unchecked; Check: XprinterDriverBundled
Name: "cleanreset"; Description: "{cm:TaskCleanReset}"; GroupDescription: "{cm:GroupDatabase}"; Flags: unchecked; Check: ExistingDatabase

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
Source: "..\desktop\assets\baribiz.ico"; DestDir: "{app}"; Flags: ignoreversion
; Optional: place the vendor driver at installer\drivers\XprinterDriver.exe (the build still succeeds without it)
Source: "drivers\XprinterDriver.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall skipifsourcedoesntexist; Tasks: xprinter

[Icons]
; WorkingDir = the data folder (the app's one-time legacy ./data migration looks at the working directory).
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"
Name: "{autoprograms}\{cm:UninstallShortcut}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"; Tasks: desktopicon
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; IconFilename: "{app}\baribiz.ico"; Tasks: autostart

[Run]
; Firewall rules only when installed with administrator rights; otherwise Windows asks on the first start.
Filename: "netsh.exe"; Parameters: "advfirewall firewall delete rule name=""Bari Biz! POS Wi-Fi"""; Flags: runhidden; Check: IsAdminInstallMode; StatusMsg: "{cm:FirewallStatus}"
Filename: "netsh.exe"; Parameters: "advfirewall firewall add rule name=""Bari Biz! POS Wi-Fi"" dir=in action=allow protocol=TCP localport=8080 profile=private"; Flags: runhidden; Check: IsAdminInstallMode
Filename: "netsh.exe"; Parameters: "advfirewall firewall add rule name=""Bari Biz! POS Wi-Fi"" dir=in action=allow protocol=UDP localport=45880 profile=private"; Flags: runhidden; Check: IsAdminInstallMode
; Vendor driver wizard (needs admin: Windows shows the UAC prompt). Not silent because vendor switches differ.
Filename: "{tmp}\XprinterDriver.exe"; Description: "{cm:TaskXprinter}"; StatusMsg: "{cm:XprinterStatus}"; Flags: shellexec waituntilterminated skipifdoesntexist; Verb: "runas"; Tasks: xprinter
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{localappdata}\BariBiz"; Description: "{cm:RunNow}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Files the in-app updater leaves next to the exe. Only inside {app}: the data folder is handled in [Code].
Type: files; Name: "{app}\BariBiz_prev.exe"
Type: files; Name: "{app}\BariBiz_old.exe"
Type: files; Name: "{app}\BariBiz_bad.exe"
Type: files; Name: "{app}\BariBiz_new.exe"
Type: files; Name: "{app}\update_marker.json"
Type: dirifempty; Name: "{app}"

[Code]
var
  DeleteUserData: Boolean;

function DataDir: String;
begin
  Result := ExpandConstant('{localappdata}\BariBiz');
end;

function XprinterDriverBundled: Boolean;
begin
  // Offered only when the installer was built with the driver file next to this script.
  Result := FileExists(ExpandConstant('{#SourcePath}\drivers\XprinterDriver.exe'));
end;

function ExistingDatabase: Boolean;
begin
  Result := FileExists(DataDir + '\baribiz.db');
end;

// Closes a running kassa: politely first (it finishes its database write), then forcefully.
procedure CloseRunningKassa;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM BariBiz.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(1500);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM BariBiz.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM baribiz-server.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseRunningKassa;
  // Legacy external server binary and its stale JSON cache (old demo products must never come back).
  DeleteFile(ExpandConstant('{app}\baribiz-server.exe'));
  DeleteFile(DataDir + '\server_sync_data.json');
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Stamp, Db: String;
begin
  // "Toza bazadan boshlash": the old database is moved aside (never deleted), so a mistaken tick loses nothing.
  if (CurStep = ssInstall) and WizardIsTaskSelected('cleanreset') then
  begin
    Stamp := GetDateTimeString('yyyymmdd-hhnnss', #0, #0);
    Db := DataDir + '\baribiz.db';
    if FileExists(Db) then
    begin
      RenameFile(Db, Db + '.eski-' + Stamp);
      RenameFile(Db + '-wal', Db + '-wal.eski-' + Stamp);
      RenameFile(Db + '-shm', Db + '-shm.eski-' + Stamp);
    end;
  end;
end;

function InitializeUninstall: Boolean;
begin
  DeleteUserData := False;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // Asked only interactively; a silent uninstall always keeps the data. "No" is the default button twice.
  if CurUninstallStep = usUninstall then
    CloseRunningKassa;
  if (CurUninstallStep = usUninstall) and (not UninstallSilent) and DirExists(DataDir) then
  begin
    if MsgBox(FmtMessage(CustomMessage('DeleteDataAsk'), [DataDir]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DeleteUserData := MsgBox(CustomMessage('DeleteDataConfirm'), mbCriticalError, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  end;
  if (CurUninstallStep = usPostUninstall) and DeleteUserData then
  begin
    if not DelTree(DataDir, True, True, True) then
      MsgBox(FmtMessage(CustomMessage('DeleteDataFailed'), [DataDir]), mbError, MB_OK);
  end;
end;
