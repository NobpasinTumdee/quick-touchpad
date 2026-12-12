//! โหมดผู้ดูแลระบบ: ตรวจว่า elevated ไหม, relaunch ด้วย `runas`, รอโปรเซสเดิมปิด (`--wait-pid`)
//!
//! ทำไมต้อง elevated: `SendInput` อยู่ใต้กฎ UIPI — ส่ง input ได้เฉพาะหน้าต่างที่ integrity level
//! เท่ากันหรือต่ำกว่า บนบัญชี admin Task Manager รันแบบ elevated เสมอ จึงคลิกไม่ได้จากโหมดปกติ
//! (ไม่ใช้ `uiAccess` — ต้อง sign exe และติดตั้งใน Program Files ดู CLAUDE.md → Decisions)

use std::time::Duration;

/// ผลของการ relaunch แบบผู้ดูแลระบบ
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelaunchError {
    /// ผู้ใช้กด "No" ที่หน้าต่าง UAC (`ERROR_CANCELLED`)
    Cancelled,
    /// เปิดไม่ได้ด้วยเหตุผลอื่น
    Failed(String),
}

/// สร้าง command line ของโปรเซสใหม่: argument เดิมที่ควรคงไว้ + `--wait-pid <pid>`
pub fn relaunch_args(keep: &[&str], pid: u32) -> String {
    let mut parts: Vec<String> = keep.iter().map(|a| quote_arg(a)).collect();
    parts.push("--wait-pid".into());
    parts.push(pid.to_string());
    parts.join(" ")
}

/// ใส่ "" ให้ argument ที่มีช่องว่าง (argument ของเราไม่มี " อยู่ข้างใน)
fn quote_arg(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '\t']) {
        format!("\"{}\"", a.replace('"', ""))
    } else {
        a.to_string()
    }
}

#[cfg(windows)]
mod imp {
    use super::RelaunchError;
    use crate::win::{OwnedHandle, wide};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    pub fn is_elevated() -> bool {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess คืน pseudo handle; token เป็น out pointer ที่ถูกต้อง
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        let Some(token) = OwnedHandle::new(token) else {
            return false;
        };
        let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        // SAFETY: buffer คือ struct TOKEN_ELEVATION ขนาดตรงกับที่บอก
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                (&mut info as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
        };
        ok != 0 && info.TokenIsElevated != 0
    }

    pub fn relaunch_elevated(params: &str) -> Result<(), RelaunchError> {
        let exe = std::env::current_exe().map_err(|e| RelaunchError::Failed(e.to_string()))?;
        let exe = wide(&exe.to_string_lossy());
        let verb = wide("runas");
        let params = wide(params);
        // SAFETY: SHELLEXECUTEINFOW เป็น POD ค่าศูนย์ใช้ได้
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        // SAFETY: สตริงทั้งหมดมีชีวิตจนจบการเรียก; block จนกว่าผู้ใช้ตอบ UAC
        if unsafe { ShellExecuteExW(&mut info) } != 0 {
            return Ok(());
        }
        // SAFETY: อ่าน error ของ thread นี้
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            Err(RelaunchError::Cancelled)
        } else {
            Err(RelaunchError::Failed(
                std::io::Error::from_raw_os_error(err as i32).to_string(),
            ))
        }
    }

    /// รัน exe ตัวเองแบบ elevated แล้วรอจนจบ — คืน exit code (UAC ถูกยกเลิก → `Cancelled`)
    pub fn run_elevated_and_wait(params: &str) -> Result<u32, RelaunchError> {
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE};
        use windows_sys::Win32::UI::Shell::SEE_MASK_NOCLOSEPROCESS;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let exe = std::env::current_exe().map_err(|e| RelaunchError::Failed(e.to_string()))?;
        let exe = wide(&exe.to_string_lossy());
        let verb = wide("runas");
        let params = wide(params);
        // SAFETY: SHELLEXECUTEINFOW เป็น POD ค่าศูนย์ใช้ได้
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        // SAFETY: สตริงมีชีวิตจนจบการเรียก
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            // SAFETY: อ่าน error ของ thread นี้
            let err = unsafe { GetLastError() };
            return Err(if err == ERROR_CANCELLED {
                RelaunchError::Cancelled
            } else {
                RelaunchError::Failed(std::io::Error::from_raw_os_error(err as i32).to_string())
            });
        }
        let Some(h) = OwnedHandle::new(info.hProcess) else {
            return Err(RelaunchError::Failed("no process handle".into()));
        };
        let mut code = 1u32;
        // SAFETY: handle ของโปรเซสลูกที่ถูกต้อง
        unsafe {
            WaitForSingleObject(h.0, INFINITE);
            GetExitCodeProcess(h.0, &mut code);
        }
        Ok(code)
    }

    pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
        // SAFETY: เปิด handle แบบ SYNCHRONIZE อย่างเดียว; ล้มเหลว = โปรเซสไม่มีแล้ว
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        let Some(h) = OwnedHandle::new(h) else {
            return true;
        };
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: handle ถูกต้อง
        unsafe { WaitForSingleObject(h.0, ms) == 0 }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::RelaunchError;
    use std::time::Duration;

    pub fn is_elevated() -> bool {
        false
    }
    pub fn relaunch_elevated(_params: &str) -> Result<(), RelaunchError> {
        Err(RelaunchError::Failed("not supported on this OS".into()))
    }
    pub fn wait_for_pid(_pid: u32, _timeout: Duration) -> bool {
        true
    }
}

/// โปรเซสนี้รันแบบผู้ดูแลระบบ (elevated) อยู่ไหม
pub fn is_elevated() -> bool {
    imp::is_elevated()
}

/// เปิด exe ตัวเองใหม่ด้วย verb `runas` (block จนกว่าผู้ใช้ตอบหน้าต่าง UAC)
///
/// `params` = command line ของโปรเซสใหม่ (ดู [`relaunch_args`])
pub fn relaunch_elevated(params: &str) -> Result<(), RelaunchError> {
    imp::relaunch_elevated(params)
}

/// รัน exe ตัวเองแบบ elevated (UAC) แล้วรอ exit code
#[cfg(windows)]
pub fn run_elevated_and_wait(params: &str) -> Result<u32, RelaunchError> {
    imp::run_elevated_and_wait(params)
}

/// รอให้โปรเซส `pid` ปิด (สูงสุด `timeout`) — คืน `true` ถ้าปิดแล้ว / ไม่มีอยู่แล้ว
pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
    imp::wait_for_pid(pid, timeout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_relaunch_args() {
        assert_eq!(relaunch_args(&[], 42), "--wait-pid 42");
        assert_eq!(
            relaunch_args(&["--minimized", "--dry-run"], 7),
            "--minimized --dry-run --wait-pid 7"
        );
        assert_eq!(relaunch_args(&["a b"], 1), "\"a b\" --wait-pid 1");
    }

    #[test]
    fn elevation_check_does_not_panic() {
        let _ = is_elevated();
    }

    #[test]
    fn wait_for_missing_pid_returns_immediately() {
        let started = std::time::Instant::now();
        // pid 0 = System Idle Process (เปิดไม่ได้) / pid ที่ไม่มีอยู่
        assert!(wait_for_pid(0xFFFF_FFF0, Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[cfg(windows)]
    #[test]
    fn wait_for_pid_times_out_for_live_process() {
        let started = std::time::Instant::now();
        assert!(!wait_for_pid(
            std::process::id(),
            Duration::from_millis(200)
        ));
        assert!(started.elapsed() >= Duration::from_millis(150));
    }
}
