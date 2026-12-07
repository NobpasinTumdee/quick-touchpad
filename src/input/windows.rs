//! Windows backend — เรียก `SendInput` โดยตรงผ่าน `windows-sys`
//!
//! ข้อจำกัด (UIPI): ถ้าโปรแกรมไม่ได้รันแบบ admin จะส่ง input ไปหน้าต่างที่รันแบบ admin ไม่ได้
//! และส่งไปหน้าจอ UAC (secure desktop) ไม่ได้เลย — SendInput จะคืน 0 หรือถูกทิ้งเงียบๆ

use super::{InputBackend, MouseButton};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
};

/// log error ของ SendInput ไม่เกินทุกๆ เท่านี้ (กัน log รัวตอนอยู่หน้า UAC)
const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(5);

/// backend ที่ใช้ SendInput
pub struct WindowsBackend {
    started: Instant,
    /// เวลา (ms นับจาก `started`) ที่ log error ครั้งล่าสุด + 1 (0 = ยังไม่เคย)
    last_error_log_ms: AtomicU64,
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn mouse_input(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                // mouseData เป็น u32 แต่ wheel delta มีเครื่องหมาย → reinterpret bits ตามที่ Win32 กำหนด
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn button_flags(b: MouseButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match b {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

impl WindowsBackend {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            last_error_log_ms: AtomicU64::new(0),
        }
    }

    fn send(&self, inputs: &[INPUT]) {
        if inputs.is_empty() {
            return;
        }
        let count = inputs.len() as u32; // ไม่เกิน 2 ตัวเสมอ
        let size = std::mem::size_of::<INPUT>() as i32;
        // SAFETY: `inputs` เป็น slice ที่ valid ตลอดการเรียก, ขนาด struct ถูกต้อง
        let sent = unsafe { SendInput(count, inputs.as_ptr(), size) };
        if sent != count {
            self.log_error(sent, count);
        }
    }

    fn log_error(&self, sent: u32, count: u32) {
        let now_ms = (self.started.elapsed().as_millis() as u64).saturating_add(1);
        let last = self.last_error_log_ms.load(Ordering::Relaxed);
        let interval = ERROR_LOG_INTERVAL.as_millis() as u64;
        if last == 0 || now_ms.saturating_sub(last) >= interval {
            self.last_error_log_ms.store(now_ms, Ordering::Relaxed);
            let err = std::io::Error::last_os_error();
            eprintln!(
                "[input] SendInput sent {sent}/{count} ({err}) — หน้าต่างที่ active อาจรันแบบ admin หรือเป็นหน้าจอ UAC"
            );
        }
    }
}

impl InputBackend for WindowsBackend {
    fn move_rel(&self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        self.send(&[mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE)]);
    }

    fn button(&self, b: MouseButton, down: bool) {
        let (d, u) = button_flags(b);
        self.send(&[mouse_input(0, 0, 0, if down { d } else { u })]);
    }

    fn click(&self, b: MouseButton) {
        let (d, u) = button_flags(b);
        self.send(&[mouse_input(0, 0, 0, d), mouse_input(0, 0, 0, u)]);
    }

    fn scroll(&self, dx: i32, dy: i32) {
        let mut inputs = Vec::with_capacity(2);
        if dy != 0 {
            inputs.push(mouse_input(0, 0, dy, MOUSEEVENTF_WHEEL));
        }
        if dx != 0 {
            inputs.push(mouse_input(0, 0, dx, MOUSEEVENTF_HWHEEL));
        }
        self.send(&inputs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    fn cursor() -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: pointer ไปยัง POINT ที่ valid
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// ขยับเมาส์จริง จึง ignore ไว้: `cargo test -- --ignored sendinput`
    #[test]
    #[ignore = "moves the real cursor"]
    fn sendinput_moves_cursor() {
        let b = WindowsBackend::new();
        let start = cursor();
        b.move_rel(40, 0);
        std::thread::sleep(Duration::from_millis(50));
        let moved = cursor();
        b.move_rel(-40, 0);
        assert_ne!(
            start, moved,
            "cursor should move (ignore if at screen edge / secure desktop)"
        );
        b.scroll(0, 0); // ไม่มี input → ไม่เรียก SendInput
    }

    #[test]
    fn input_struct_layout() {
        // ขนาด INPUT บน x64 ต้องเป็น 40 ไบต์ ไม่งั้น SendInput จะ fail
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<INPUT>(), 40);
        let i = mouse_input(0, 0, -120, MOUSEEVENTF_WHEEL);
        // SAFETY: เพิ่งเขียน union ด้วย field `mi`
        assert_eq!(unsafe { i.Anonymous.mi.mouseData } as i32, -120);
    }
}
