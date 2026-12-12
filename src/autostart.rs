//! เปิดพร้อม Windows (ค่าเริ่มต้นปิด) — ใช้ได้เฉพาะเมื่อติดตั้งผ่านตัวติดตั้ง
//!
//! - ปกติ: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` ค่า `QuickTouchpad` = `"<exe>" --minimized`
//! - "เปิดแบบผู้ดูแลระบบทุกครั้ง": Task Scheduler (logon ของผู้ใช้คนนี้, RunLevel HighestAvailable) → ไม่ถาม UAC ทุกครั้ง
//!   การสร้าง/ลบ task ต้องเป็น admin → โปรเซสปกติเรียก `quick-touchpad.exe --configure-autostart …` ผ่าน `runas`
//! - ใช้ทีละกลไกเดียวเสมอ; สถานะจริงอ่านจากระบบทุกครั้ง (ไม่ใช่จาก data.json)
//! - ผู้ใช้ปิดใน Settings › Apps › Startup (`StartupApproved`) → แสดง "ถูกปิดไว้ใน Settings ของ Windows";
//!   ผู้ใช้กดเปิดในโปรแกรม = ลบค่าที่ปิดไว้แล้วเขียน Run ใหม่
//!
//! ความปลอดภัย (โปรเซส elevated):
//! - path ของ exe มาจาก `HKLM\Software\QuickTouchpad\InstallDir` (admin เท่านั้นที่เขียนได้) ไม่ใช่ argument/env
//! - `schtasks.exe` ใช้ path เต็มจาก `GetSystemDirectoryW` (ไม่พึ่ง `PATH`/`%SystemRoot%` ที่ผู้ใช้แก้ได้)
//! - ไฟล์ XML ของ task เขียนในโฟลเดอร์ติดตั้ง (Program Files — ผู้ใช้ทั่วไปแก้ไม่ได้) แล้วลบทิ้ง

use crate::config::{EXE_NAME, INSTALL_REG_KEY, INSTALL_REG_VALUE};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_VALUE: &str = "QuickTouchpad";
const TASK_PREFIX: &str = "QuickTouchpad-";
/// argument ของ helper ที่รันแบบ elevated
pub const HELPER_ARG: &str = "--configure-autostart";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    None,
    RunKey,
    Task,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// ติดตั้งผ่านตัวติดตั้ง (exe นี้อยู่ใน InstallDir) — portable = เปิดพร้อม Windows ไม่ได้
    pub installed: bool,
    pub mechanism: Mechanism,
    /// ผู้ใช้ปิดไว้ใน Settings ของ Windows (เฉพาะแบบ Run key)
    pub disabled_by_windows: bool,
}

impl Status {
    /// ติ๊กในเมนู/หน้าต่าง
    pub fn enabled(&self) -> bool {
        self.mechanism != Mechanism::None && !self.disabled_by_windows
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desired {
    Off,
    /// Run key (ไม่ elevated)
    Normal,
    /// task แบบ HighestAvailable
    Admin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    NotInstalled,
    /// ผู้ใช้กด "ไม่" ที่ UAC
    Cancelled,
    Failed(String),
}

/// SID รูปแบบ `S-1-…` เท่านั้น (ใช้ตรวจ argument ของ helper)
pub fn valid_sid(s: &str) -> bool {
    s.len() <= 184
        && s.starts_with("S-1-")
        && s[4..]
            .split('-')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// ชื่อ task ของผู้ใช้คนนี้ (SID → ไม่ชนกันระหว่างผู้ใช้ และปลอมชื่อไม่ได้)
pub fn task_name(sid: &str) -> String {
    format!("{TASK_PREFIX}{sid}")
}

/// XML ของ task (pure — มีเทสต์)
pub fn task_xml(sid: &str, exe: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let (sid, exe) = (esc(sid), esc(exe));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Quick Touchpad (เปิดพร้อม Windows แบบผู้ดูแลระบบ)</Description>
    <SecurityDescriptor>D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;{sid})</SecurityDescriptor>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{sid}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--minimized</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// ค่า `StartupApproved` = ผู้ใช้ปิดไว้ (ไบต์แรกเป็นเลขคี่: 0x03 / 0x07 …)
pub fn approval_disabled(value: Option<&[u8]>) -> bool {
    value.and_then(|v| v.first()).is_some_and(|b| b & 1 == 1)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::reg::{self, Root};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// exe ที่ติดตั้งไว้ (จาก HKLM) — `None` ถ้าไม่ได้ติดตั้ง
    pub fn installed_exe() -> Option<PathBuf> {
        let dir = reg::read_string(Root::LocalMachine, INSTALL_REG_KEY, INSTALL_REG_VALUE)?;
        let exe = PathBuf::from(dir.trim()).join(EXE_NAME);
        exe.is_file().then_some(exe)
    }

    /// exe ที่รันอยู่คือตัวที่ติดตั้งไว้ไหม
    pub fn is_installed() -> bool {
        let (Some(installed), Ok(current)) = (installed_exe(), std::env::current_exe()) else {
            return false;
        };
        match (
            std::fs::canonicalize(installed),
            std::fs::canonicalize(current),
        ) {
            (Ok(a), Ok(b)) => a
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => false,
        }
    }

    fn system32() -> Option<PathBuf> {
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        // SAFETY: buffer ขนาดตามที่บอก
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }

    fn schtasks(args: &[&std::ffi::OsStr]) -> std::io::Result<std::process::Output> {
        let exe = system32()
            .ok_or_else(|| std::io::Error::other("system directory"))?
            .join("schtasks.exe");
        std::process::Command::new(exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    }

    /// SID ของผู้ใช้ที่รันโปรเซสนี้
    pub fn current_user_sid() -> Option<String> {
        use crate::win::OwnedHandle;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows_sys::Win32::Security::{
            GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: เปิด token ของโปรเซสตัวเองแบบ query, อ่าน TOKEN_USER ลง buffer ที่ align, แปลง SID แล้วคืนหน่วยความจำ
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let token = OwnedHandle::new(token)?;
            let mut buf = vec![0u64; 64];
            let mut len = 0u32;
            if GetTokenInformation(
                token.0,
                TokenUser,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut len,
            ) == 0
            {
                return None;
            }
            let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
            let mut s: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 || s.is_null() {
                return None;
            }
            let mut n = 0;
            while *s.add(n) != 0 {
                n += 1;
            }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            LocalFree(s.cast());
            Some(out)
        }
    }

    fn task_exists(sid: &str) -> bool {
        let name = task_name(sid);
        schtasks(&["/Query".as_ref(), "/TN".as_ref(), name.as_ref()])
            .is_ok_and(|o| o.status.success())
    }

    fn run_value() -> Option<String> {
        reg::read_string(Root::CurrentUser, RUN_KEY, RUN_VALUE)
    }

    pub fn status() -> Status {
        let installed = is_installed();
        let task = current_user_sid().is_some_and(|sid| task_exists(&sid));
        let run = run_value().is_some();
        let mechanism = if task {
            Mechanism::Task
        } else if run {
            Mechanism::RunKey
        } else {
            Mechanism::None
        };
        let disabled_by_windows = mechanism == Mechanism::RunKey
            && approval_disabled(
                reg::read_binary(Root::CurrentUser, APPROVED_KEY, RUN_VALUE).as_deref(),
            );
        Status {
            installed,
            mechanism,
            disabled_by_windows,
        }
    }

    fn write_run(exe: &std::path::Path) -> Result<(), ApplyError> {
        let cmd = format!("\"{}\" --minimized", exe.display());
        reg::write_string(Root::CurrentUser, RUN_KEY, RUN_VALUE, &cmd)
            .map_err(|e| ApplyError::Failed(e.to_string()))?;
        // ผู้ใช้กดเปิดเองในโปรแกรม → ล้างค่าที่ปิดไว้ใน Settings ของ Windows
        reg::delete_value(Root::CurrentUser, APPROVED_KEY, RUN_VALUE)
            .map_err(|e| ApplyError::Failed(e.to_string()))
    }

    fn remove_run() -> Result<(), ApplyError> {
        reg::delete_value(Root::CurrentUser, RUN_KEY, RUN_VALUE)
            .map_err(|e| ApplyError::Failed(e.to_string()))?;
        let _ = reg::delete_value(Root::CurrentUser, APPROVED_KEY, RUN_VALUE);
        Ok(())
    }

    /// สร้าง/ลบ task — ต้องรันแบบ elevated
    pub fn task_op(create: bool, sid: &str) -> Result<(), String> {
        if !valid_sid(sid) {
            return Err("bad sid".into());
        }
        let name = task_name(sid);
        if !create {
            if !task_exists(sid) {
                return Ok(());
            }
            let out = schtasks(&[
                "/Delete".as_ref(),
                "/TN".as_ref(),
                name.as_ref(),
                "/F".as_ref(),
            ])
            .map_err(|e| e.to_string())?;
            return if out.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            };
        }
        let exe = installed_exe().ok_or("not installed")?;
        let dir = exe.parent().ok_or("install dir")?;
        let xml_path = dir.join("autostart-task.xml");
        let _ = std::fs::remove_file(&xml_path);
        let xml = task_xml(sid, &exe.to_string_lossy());
        let mut bytes = vec![0xFF, 0xFE]; // UTF-16 LE BOM (ตรงกับ encoding ใน XML)
        for u in xml.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&xml_path)
                .map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        let out = schtasks(&[
            "/Create".as_ref(),
            "/TN".as_ref(),
            name.as_ref(),
            "/XML".as_ref(),
            xml_path.as_os_str(),
            "/F".as_ref(),
        ]);
        let _ = std::fs::remove_file(&xml_path);
        let out = out.map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// เรียก helper แบบ elevated แล้วรอผล
    fn task_op_elevated(create: bool, sid: &str) -> Result<(), ApplyError> {
        if crate::elevation::is_elevated() {
            return task_op(create, sid).map_err(ApplyError::Failed);
        }
        let op = if create { "task" } else { "off" };
        let params = format!("{HELPER_ARG} {op} --sid {sid}");
        match crate::elevation::run_elevated_and_wait(&params) {
            Ok(0) => Ok(()),
            Ok(code) => Err(ApplyError::Failed(format!("exit code {code}"))),
            Err(crate::elevation::RelaunchError::Cancelled) => Err(ApplyError::Cancelled),
            Err(crate::elevation::RelaunchError::Failed(e)) => Err(ApplyError::Failed(e)),
        }
    }

    pub fn apply(desired: Desired) -> Result<(), ApplyError> {
        let exe = installed_exe();
        if desired != Desired::Off && (!is_installed() || exe.is_none()) {
            return Err(ApplyError::NotInstalled);
        }
        let sid = current_user_sid().ok_or_else(|| ApplyError::Failed("user SID".into()))?;
        let has_task = task_exists(&sid);
        match desired {
            Desired::Off => {
                remove_run()?;
                if has_task {
                    task_op_elevated(false, &sid)?;
                }
            }
            Desired::Normal => {
                if has_task {
                    task_op_elevated(false, &sid)?;
                }
                if let Some(exe) = &exe {
                    write_run(exe)?;
                }
            }
            Desired::Admin => {
                task_op_elevated(true, &sid)?;
                remove_run()?;
            }
        }
        Ok(())
    }

    /// ลบทุกอย่างตอนถอนการติดตั้ง (รันโดยตัวถอนการติดตั้งแบบ admin): Run ของผู้ใช้นี้ + ทุก task ของเรา
    pub fn uninstall_cleanup() {
        let _ = remove_run();
        let Ok(out) = schtasks(&[
            "/Query".as_ref(),
            "/FO".as_ref(),
            "CSV".as_ref(),
            "/NH".as_ref(),
        ]) else {
            return;
        };
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut names: Vec<String> = text
            .lines()
            .filter_map(|l| l.split(',').next())
            .map(|n| n.trim_matches('"').trim_start_matches('\\').to_string())
            .filter(|n| n.starts_with(TASK_PREFIX) && valid_sid(&n[TASK_PREFIX.len()..]))
            .collect();
        names.sort();
        names.dedup();
        for n in names {
            let _ = schtasks(&[
                "/Delete".as_ref(),
                "/TN".as_ref(),
                n.as_ref(),
                "/F".as_ref(),
            ]);
        }
    }
}

#[cfg(windows)]
pub use imp::{
    apply, current_user_sid, installed_exe, is_installed, status, task_op, uninstall_cleanup,
};

#[cfg(not(windows))]
pub fn status() -> Status {
    Status {
        installed: false,
        mechanism: Mechanism::None,
        disabled_by_windows: false,
    }
}

#[cfg(not(windows))]
pub fn apply(_: Desired) -> Result<(), ApplyError> {
    Err(ApplyError::NotInstalled)
}

/// helper ที่รันแบบ elevated: `--configure-autostart <task|off> --sid <SID>` → exit code
pub fn run_helper(args: &[String]) -> i32 {
    #[cfg(windows)]
    {
        let (Some(op), Some("--sid"), Some(sid)) = (
            args.first().map(String::as_str),
            args.get(1).map(String::as_str),
            args.get(2).map(String::as_str),
        ) else {
            return 2;
        };
        if !crate::elevation::is_elevated() || !valid_sid(sid) {
            return 3;
        }
        // สร้าง task ได้เฉพาะจาก exe ที่ติดตั้งไว้ (ไม่ให้ exe ที่ไหนก็ได้สร้าง task แบบ Highest)
        let create = match op {
            "task" => true,
            "off" => false,
            _ => return 2,
        };
        if create && !is_installed() {
            return 4;
        }
        match task_op(create, sid) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("[autostart] {e}");
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sid_validation() {
        assert!(valid_sid("S-1-5-21-1004336348-1177238915-682003330-1001"));
        assert!(!valid_sid("S-1-5-21-x"));
        assert!(!valid_sid("S-1-"));
        assert!(!valid_sid("S-1-5--1"));
        assert!(!valid_sid("S-1-5 & calc"));
        assert!(!valid_sid("s-1-5-18"));
    }

    #[test]
    fn task_xml_has_required_settings_and_escapes() {
        let x = task_xml(
            "S-1-5-21-1-2-3-1001",
            r"C:\Program Files\Quick Touchpad & Co\quick-touchpad.exe",
        );
        for want in [
            "<RunLevel>HighestAvailable</RunLevel>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<Arguments>--minimized</Arguments>",
            "<UserId>S-1-5-21-1-2-3-1001</UserId>",
            "Quick Touchpad &amp; Co",
        ] {
            assert!(x.contains(want), "{want}");
        }
        assert_eq!(task_name("S-1-5-18"), "QuickTouchpad-S-1-5-18");
    }

    #[test]
    fn startup_approved_parsing() {
        assert!(!approval_disabled(None));
        assert!(!approval_disabled(Some(&[0x02, 0, 0])));
        assert!(!approval_disabled(Some(&[0x06])));
        assert!(approval_disabled(Some(&[0x03, 1, 2])));
        assert!(approval_disabled(Some(&[0x07])));
        assert!(!approval_disabled(Some(&[])));
    }
}
