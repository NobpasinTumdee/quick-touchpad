; Quick Touchpad — ตัวติดตั้ง (Inno Setup 6)
;
; build: scripts\release.ps1 (หรือ  iscc /DAppVersion=0.4.0 installer\quick-touchpad.iss)
; ผลลัพธ์: dist\QuickTouchpad-Setup-<ver>.exe
;
; หลักการ (ดู CLAUDE.md → Decisions v0.4):
; - AppId คงที่ตลอดไป (อัปเกรดทับได้ / ถอนการติดตั้งถูกตัว)
; - ติดตั้งให้ทุกผู้ใช้ใน Program Files (ผู้ใช้ทั่วไปแก้ exe ไม่ได้ — สำคัญเพราะ task "เปิดแบบผู้ดูแลระบบ" รัน exe นี้)
; - ไม่ปิดโปรแกรมด้วยการ kill: เรียก `quick-touchpad.exe --quit-running` (ปิดนุ่มนวล ไอคอน tray หายถูกต้อง)
; - firewall: อนุญาตเฉพาะโปรไฟล์ Private และเฉพาะ exe นี้

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define AppName "Quick Touchpad"
#define AppExe "quick-touchpad.exe"
#define FirewallRule "Quick Touchpad"

[Setup]
AppId={{871E124E-1AD0-411F-A9AD-D64BD3EDE265}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Quick Touchpad contributors
AppPublisherURL=https://github.com/NobpasinTumdee/quick-touchpad
AppSupportURL=https://github.com/NobpasinTumdee/quick-touchpad/issues
AppUpdatesURL=https://github.com/NobpasinTumdee/quick-touchpad/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=QuickTouchpad-Setup-{#AppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; ปิดโปรแกรมเองด้วย --quit-running (Restart Manager จะ kill/ขอปิดหน้าต่างแบบที่ทิ้งไอคอนผีไว้)
CloseApplications=no
RestartApplications=no
SetupLogging=yes

[Languages]
#ifexist "Languages\Thai.isl"
Name: "th"; MessagesFile: "Languages\Thai.isl"
#endif
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
en.LaunchApp=Start Quick Touchpad
en.DesktopIcon=Create a desktop shortcut
en.DeletePairing=Also delete pairing data and settings?%n%nPhones paired with this PC will have to pair again.
en.QuitFailed=Quick Touchpad is still running and did not close. Close it from the tray icon, then click OK to continue.
#ifexist "Languages\Thai.isl"
th.LaunchApp=เปิด Quick Touchpad
th.DesktopIcon=สร้างทางลัดบนเดสก์ท็อป
th.DeletePairing=ลบข้อมูลการจับคู่และการตั้งค่าด้วยไหม?%n%nมือถือที่เคยจับคู่กับ PC เครื่องนี้จะต้องจับคู่ใหม่
th.QuitFailed=Quick Touchpad ยังทำงานอยู่และปิดไม่ได้ ปิดจากไอคอนที่ tray แล้วกด OK เพื่อทำต่อ
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\web\vendor\LICENSE-tweetnacl.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; โปรแกรมใช้ตรวจว่า "ติดตั้งแล้ว" (เปิดพร้อม Windows / อัปเดตอัตโนมัติ) — HKLM เขียนได้เฉพาะ admin
Root: HKLM; Subkey: "Software\QuickTouchpad"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey

[InstallDelete]
; โฟลเดอร์ชั่วคราวของตัวอัปเดตรอบก่อน
Type: filesandordirs; Name: "{app}\update"

[Run]
; firewall: ลบกฎเดิม (ถ้ามี) แล้วสร้างใหม่ — Private เท่านั้น, เฉพาะ exe นี้
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""{#FirewallRule}"""; Flags: runhidden waituntilterminated
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""{#FirewallRule}"" dir=in action=allow program=""{app}\{#AppExe}"" protocol=TCP profile=private enable=yes"; Flags: runhidden waituntilterminated
; เปิดโปรแกรมหลังติดตั้ง ด้วยสิทธิ์ของผู้ใช้เดิม (ไม่ elevated)
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--quit-running"; Flags: runhidden waituntilterminated; RunOnceId: "QuitRunning"
Filename: "{app}\{#AppExe}"; Parameters: "--uninstall-cleanup"; Flags: runhidden waituntilterminated; RunOnceId: "Cleanup"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""{#FirewallRule}"""; Flags: runhidden waituntilterminated; RunOnceId: "Firewall"

[UninstallDelete]
Type: filesandordirs; Name: "{app}\update"

[Code]
// ปิดตัวที่รันอยู่แบบนุ่มนวลก่อนเขียนทับ exe
function QuitRunning(): Boolean;
var
  Exe: String;
  Code: Integer;
begin
  Result := True;
  Exe := ExpandConstant('{app}\{#AppExe}');
  if not FileExists(Exe) then
    Exit;
  if not Exec(Exe, '--quit-running', '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Exit; // exe เก่ามาก (ไม่มี --quit-running) — Inno จะแจ้งไฟล์ถูกใช้งานเองถ้าจำเป็น
  Result := (Code = 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  while not QuitRunning() do
  begin
    if WizardSilent() then
    begin
      Result := CustomMessage('QuitFailed');
      Exit;
    end;
    if MsgBox(CustomMessage('QuitFailed'), mbError, MB_OKCANCEL) = IDCANCEL then
    begin
      Result := CustomMessage('QuitFailed');
      Exit;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    // แคชของตัวอัปเดต — ลบเสมอ
    DelTree(ExpandConstant('{localappdata}\QuickTouchpad'), True, True, True);
    // ข้อมูลการจับคู่ — ถามก่อน (ค่าเริ่มต้น: เก็บไว้)
    if DirExists(ExpandConstant('{userappdata}\QuickTouchpad')) then
      if UninstallSilent() = False then
        if MsgBox(CustomMessage('DeletePairing'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
          DelTree(ExpandConstant('{userappdata}\QuickTouchpad'), True, True, True);
  end;
end;
