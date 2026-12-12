//! โปรเซส Window (`--window`) ที่โปรเซส Main เป็นคนเปิด
//!
//! - มีได้ทีละโปรเซสเดียว: เปิดอยู่แล้ว → ดึงหน้าต่างขึ้นมาข้างหน้าแทน
//! - secret / พอร์ต ส่งผ่าน env var (ไม่ใส่ใน command line ซึ่งโปรเซสอื่นอ่านได้)
//! - อยู่ใน Job Object ที่ตั้ง `KILL_ON_JOB_CLOSE`: Main ตาย (handle ของ job ถูกปิด) → Window ปิดตาม
//! - Window ปิดเอง / crash → thread เฝ้าเรียก `on_exit` (Main เปิดใหม่ได้เมื่อคลิก tray)

use crate::control::{ENV_PORT, ENV_SECRET};
use std::process::{Child, Command};

/// ตัวจัดการโปรเซส Window
pub struct WindowProcess {
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<crate::win::OwnedHandle>,
}

impl Default for WindowProcess {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowProcess {
    pub fn new() -> Self {
        Self {
            child: None,
            #[cfg(windows)]
            job: imp::create_kill_on_close_job(),
        }
    }

    /// โปรเซส Window ยังทำงานอยู่ไหม
    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }

    pub fn pid(&mut self) -> Option<u32> {
        if self.is_running() {
            self.child.as_ref().map(Child::id)
        } else {
            None
        }
    }

    /// เปิดหน้าต่าง: ยังไม่มี → เปิดโปรเซสใหม่ (คืน `Ok(true)`), มีแล้ว → ดึงขึ้นมาข้างหน้า (`Ok(false)`)
    ///
    /// `on_exit` ถูกเรียก (จาก thread อื่น) เมื่อโปรเซสที่เพิ่งเปิดปิดลง ไม่ว่าด้วยเหตุผลใด
    pub fn show(
        &mut self,
        port: u16,
        secret: &str,
        on_exit: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<bool> {
        if let Some(pid) = self.pid() {
            #[cfg(windows)]
            imp::bring_to_front(pid);
            let _ = pid;
            return Ok(false);
        }
        // เก็บกวาดโปรเซสเดิมที่ปิดไปแล้ว
        if let Some(mut old) = self.child.take() {
            let _ = old.wait();
        }
        let exe = std::env::current_exe()?;
        let child = Command::new(exe)
            .arg("--window")
            .env(ENV_SECRET, secret)
            .env(ENV_PORT, port.to_string())
            .spawn()?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            if let Some(job) = &self.job {
                imp::assign_to_job(job, child.as_raw_handle());
            }
            imp::allow_foreground(child.id());
            imp::watch_exit(child.id(), on_exit);
        }
        #[cfg(not(windows))]
        let _ = on_exit;
        self.child = Some(child);
        Ok(true)
    }

    /// ปิดโปรเซส Window (ถ้ามี) และรอให้ปิดจริง
    pub fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(windows)]
mod imp {
    use crate::win::OwnedHandle;
    use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };

    pub fn create_kill_on_close_job() -> Option<OwnedHandle> {
        // SAFETY: สร้าง job ไม่มีชื่อ ด้วย security attributes ค่าเริ่มต้น
        let job =
            OwnedHandle::new(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })?;
        // SAFETY: struct เป็น POD ค่าศูนย์ใช้ได้
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: ส่ง pointer + ขนาดของ struct ที่ถูกต้อง
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            eprintln!("[window] job object: {}", std::io::Error::last_os_error());
            return None;
        }
        Some(job)
    }

    pub fn assign_to_job(job: &OwnedHandle, process: std::os::windows::io::RawHandle) {
        // SAFETY: ทั้งสอง handle ยังเปิดอยู่
        if unsafe { AssignProcessToJobObject(job.0, process as HANDLE) } == 0 {
            eprintln!("[window] assign job: {}", std::io::Error::last_os_error());
        }
    }

    pub fn allow_foreground(pid: u32) {
        // SAFETY: เรียกได้เสมอ; ล้มเหลวถ้าเราไม่มีสิทธิ์ foreground เอง (ไม่เป็นไร)
        unsafe {
            AllowSetForegroundWindow(pid);
        }
    }

    /// thread เฝ้าโปรเซส — เรียก `on_exit` เมื่อโปรเซสจบ
    pub fn watch_exit(pid: u32, on_exit: impl FnOnce() + Send + 'static) {
        // SAFETY: เปิด handle แบบ SYNCHRONIZE อย่างเดียว
        let h = OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) });
        let spawned = std::thread::Builder::new()
            .name("qt-window-watch".into())
            .spawn(move || {
                if let Some(h) = h {
                    // SAFETY: handle ถูกต้องจนจบ thread
                    unsafe {
                        WaitForSingleObject(h.0, INFINITE);
                    }
                }
                on_exit();
            });
        if let Err(e) = spawned {
            eprintln!("[window] watch thread: {e}");
        }
    }

    struct Find {
        pid: u32,
        hwnd: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: lparam คือ &mut Find ที่ส่งมาจาก bring_to_front และมีชีวิตตลอดการ enum
        let find = unsafe { &mut *(lparam as *mut Find) };
        let mut pid = 0u32;
        // SAFETY: hwnd มาจาก EnumWindows
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == find.pid && GetWindow(hwnd, GW_OWNER).is_null() && IsWindowVisible(hwnd) != 0
            {
                find.hwnd = hwnd;
                return 0; // หยุด enum
            }
        }
        1
    }

    /// หา top-level window ของ pid แล้ว restore + ดึงขึ้นข้างหน้า
    pub fn bring_to_front(pid: u32) {
        let mut find = Find {
            pid,
            hwnd: std::ptr::null_mut(),
        };
        // SAFETY: callback ใช้ lparam เป็น &mut Find ระหว่างการเรียกนี้เท่านั้น
        unsafe {
            EnumWindows(Some(enum_proc), &mut find as *mut Find as LPARAM);
            if find.hwnd.is_null() {
                return;
            }
            let cmd = if IsIconic(find.hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindow(find.hwnd, cmd);
            SetForegroundWindow(find.hwnd);
        }
    }
}

/// อนุญาตให้โปรเซสอื่นดึงหน้าต่างขึ้นมาข้างหน้า (exe ตัวที่สองเรียกก่อนขอ `/local/show`)
pub fn allow_any_foreground() {
    #[cfg(windows)]
    // SAFETY: เรียก Win32 ธรรมดา
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
            windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
        );
    }
}

/// S24: เจ้าของพอร์ต `127.0.0.1:<port>` / `0.0.0.0:<port>` (ที่ listen อยู่) คือ exe เดียวกับเราไหม
/// — ใช้ก่อนเชื่อคำตอบของ `/local/show` (โปรแกรมอื่นแย่งพอร์ตแล้วตอบ header เดียวกันได้)
#[cfg(windows)]
pub fn port_owner_is_self(port: u16) -> bool {
    use crate::win::OwnedHandle;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };

    // ตาราง listener ทั้งหมด (ขนาดเปลี่ยนได้ระหว่างเรียก → ลองซ้ำ)
    let mut buf: Vec<u32> = Vec::new();
    let mut size: u32 = 0;
    let mut ok = false;
    for _ in 0..4 {
        // SAFETY: buffer ขนาด `size` ไบต์ (u32 align ตรงกับโครงสร้าง)
        let rc = unsafe {
            GetExtendedTcpTable(
                if buf.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buf.as_mut_ptr().cast()
                },
                &mut size,
                0,
                u32::from(AF_INET),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc == 0 && !buf.is_empty() {
            ok = true;
            break;
        }
        if size == 0 || size > 16 << 20 {
            return false;
        }
        buf = vec![0u32; (size as usize).div_ceil(4) + 16];
        size = (buf.len() * 4) as u32;
    }
    if !ok {
        return false;
    }
    let count = buf[0] as usize;
    let row_words = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / 4;
    if buf.len() < 1 + count.saturating_mul(row_words) {
        return false;
    }
    let want_port = u32::from(port.to_be());
    let mut pids: Vec<u32> = buf[1..1 + count * row_words]
        .chunks_exact(row_words)
        .filter(|r| r[2] == want_port) // dwLocalPort (network order ใน 16 บิตล่าง)
        .map(|r| r[5])
        .collect();
    pids.sort_unstable();
    pids.dedup();
    let Ok(me) = std::env::current_exe().and_then(std::fs::canonicalize) else {
        return false;
    };
    let me = me.to_string_lossy().to_lowercase();
    // ทุก listener ของพอร์ตนี้ต้องเป็น exe เดียวกับเรา
    !pids.is_empty()
        && pids.iter().all(|&pid| {
            // SAFETY: เปิดแบบ query อย่างเดียว; ปิด handle ผ่าน OwnedHandle
            let Some(h) =
                OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
            else {
                return false;
            };
            let mut name = [0u16; 1024];
            let mut len = name.len() as u32;
            // SAFETY: buffer ขนาด len
            if unsafe {
                QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len)
            } == 0
            {
                return false;
            }
            let path = String::from_utf16_lossy(&name[..len as usize]);
            std::fs::canonicalize(&path).is_ok_and(|p| p.to_string_lossy().to_lowercase() == me)
        })
}

#[cfg(not(windows))]
pub fn port_owner_is_self(_port: u16) -> bool {
    true
}

/// S25: เปิด exe ของตัวเองค้างไว้โดยไม่แชร์ write/delete ตลอดอายุโปรเซส → rename/แทนที่ไฟล์ไม่ได้
/// (กันโปรแกรมสิทธิ์ user สลับ exe ใน Downloads ก่อนโปรเซส elevated เปิดหน้าต่าง/ตัวเองใหม่จาก path เดิม)
pub fn lock_own_exe() {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        if let Ok(exe) = std::env::current_exe() {
            match std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&exe)
            {
                // ตั้งใจไม่ปิด — ถือไว้จนโปรเซสจบ
                Ok(f) => std::mem::forget(f),
                Err(e) => eprintln!("[main] cannot lock own exe: {e}"),
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn port_owner_detection() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(super::port_owner_is_self(port), "listener ของเราเอง");
        drop(l);
        assert!(!super::port_owner_is_self(port), "ไม่มีใคร listen");
        // 135 = RPC endpoint mapper (svchost) — มีทุกเครื่อง Windows
        assert!(!super::port_owner_is_self(135), "โปรเซสอื่น");
    }
}
