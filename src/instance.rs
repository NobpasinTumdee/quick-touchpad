//! โปรเซสหลักตัวที่กำลังรัน (ต่อ session ของ Windows) — ให้ตัวติดตั้ง/ตัวถอนการติดตั้ง/ตัวอัปเดตสั่งปิดอย่างนุ่มนวล
//!
//! - โปรเซสหลักถือ mutex `Local\QuickTouchpad.Instance` ตลอดชีวิต และรอ event `Local\QuickTouchpad.Quit`
//! - `quick-touchpad.exe --quit-running` = set event แล้วรอจน mutex ว่าง (โปรเซสหลักปิดเสร็จ ลบไอคอน tray แล้ว)
//!   → ไม่ต้อง kill โปรเซสตรงๆ (kill = ไอคอนผีค้างที่ tray และปุ่มที่กดค้างไม่ถูกปล่อย)
//! - ชื่อใน `Local\` = เฉพาะ session นี้; โปรเซสที่ elevated ใน session เดียวกันเห็นชื่อเดียวกัน

use std::time::Duration;

const MUTEX_NAME: &str = r"Local\QuickTouchpad.Instance";
const EVENT_NAME: &str = r"Local\QuickTouchpad.Quit";
/// รอโปรเซสหลักปิดนานสุดเท่านี้ (shutdown ปกติใช้ < 2 s)
pub const QUIT_WAIT: Duration = Duration::from_secs(10);

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::win::{OwnedHandle, wide};
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, OpenMutexW, ReleaseMutex,
        SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
    };

    struct SendHandle(OwnedHandle);
    // SAFETY: handle ของ kernel object ใช้ข้าม thread ได้
    unsafe impl Send for SendHandle {}

    /// ตัวแทนของโปรเซสหลัก — ถือ mutex จนกว่าจะ drop (หรือโปรเซสจบ)
    pub struct Instance {
        mutex: OwnedHandle,
    }

    // SAFETY: handle ของ kernel object ใช้ข้าม thread ได้
    unsafe impl Send for Instance {}

    impl Instance {
        /// จองตำแหน่งโปรเซสหลัก แล้วเรียก `on_quit` (จาก thread แยก) เมื่อมีคนสั่ง `--quit-running`
        pub fn claim(on_quit: impl FnOnce() + Send + 'static) -> Option<Self> {
            let name = wide(MUTEX_NAME);
            // SAFETY: สร้าง mutex ที่เป็นเจ้าของทันที; ชื่อปิดท้ายด้วย 0
            let mutex =
                OwnedHandle::new(unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) })?;
            let ev_name = wide(EVENT_NAME);
            // SAFETY: auto-reset event สถานะเริ่มต้นไม่ถูก set
            let event = OwnedHandle::new(unsafe {
                CreateEventW(std::ptr::null(), 0, 0, ev_name.as_ptr())
            })?;
            let event = SendHandle(event);
            let spawned = std::thread::Builder::new()
                .name("qt-quit-listener".into())
                .spawn(move || {
                    let event = event;
                    // SAFETY: handle ถูกต้องตลอดชีวิตของ thread นี้ (ย้ายเข้ามา)
                    if unsafe { WaitForSingleObject(event.0.0, u32::MAX) } == WAIT_OBJECT_0 {
                        on_quit();
                    }
                });
            spawned.ok()?;
            Some(Self { mutex })
        }
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            // SAFETY: เราเป็นเจ้าของ mutex (CreateMutexW initial owner)
            unsafe {
                ReleaseMutex(self.mutex.0);
            }
        }
    }

    /// สั่งโปรเซสหลักปิด แล้วรอจนปิดเสร็จ — `true` = ไม่มีตัวที่รันอยู่แล้ว
    pub fn quit_running(wait: Duration) -> bool {
        let ev_name = wide(EVENT_NAME);
        // SAFETY: เปิด event ที่มีอยู่ (ถ้าไม่มี = ไม่มีโปรเซสหลัก)
        let Some(event) =
            OwnedHandle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, ev_name.as_ptr()) })
        else {
            return true;
        };
        let m_name = wide(MUTEX_NAME);
        // SAFETY: เปิด mutex เพื่อรอเท่านั้น
        let mutex = OwnedHandle::new(unsafe {
            OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, m_name.as_ptr())
        });
        // SAFETY: handle ถูกต้อง
        unsafe {
            SetEvent(event.0);
        }
        let Some(mutex) = mutex else {
            return true;
        };
        let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: handle ถูกต้อง; ได้ mutex = เจ้าของเดิมปล่อยแล้ว (ปิดเสร็จ หรือตายไป = ABANDONED)
        let r = unsafe { WaitForSingleObject(mutex.0, ms) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            // SAFETY: เราเป็นเจ้าของแล้ว → ปล่อยทันที
            unsafe {
                ReleaseMutex(mutex.0);
            }
            return true;
        }
        false
    }
}

#[cfg(windows)]
pub use imp::{Instance, quit_running};

#[cfg(not(windows))]
pub struct Instance;

#[cfg(not(windows))]
impl Instance {
    pub fn claim(_on_quit: impl FnOnce() + Send + 'static) -> Option<Self> {
        Some(Self)
    }
}

#[cfg(not(windows))]
pub fn quit_running(_wait: Duration) -> bool {
    true
}
