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
