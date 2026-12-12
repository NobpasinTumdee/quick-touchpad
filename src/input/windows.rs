//! Windows backend — เรียก `SendInput` โดยตรงผ่าน `windows-sys`
//!
//! ข้อจำกัด (UIPI): ถ้าโปรแกรมไม่ได้รันแบบ admin จะส่ง input ไปหน้าต่างที่รันแบบ admin ไม่ได้
//! และส่งไปหน้าจอ UAC (secure desktop) ไม่ได้เลย — SendInput จะคืน 0 หรือถูกทิ้งเงียบๆ
//!
//! คีย์บอร์ด:
//! - ข้อความ → `KEYEVENTF_UNICODE` ทีละ UTF-16 code unit (ไม่ขึ้นกับ layout ภาษาของ PC) เป็นชุดๆ ตาม [`plan::text_batches`]
//! - ปุ่ม → ตาราง [`hid_to_vk`] + `wScan` จาก `MapVirtualKeyW` + `KEYEVENTF_EXTENDEDKEY` สำหรับปุ่ม extended
//!   (ไม่ใส่ → ลูกศร/Home/End/… ถูกตีความเป็นปุ่ม numpad ในบางโปรแกรม)
//! - Ctrl+Alt+Del ส่งไม่ได้ (Windows สงวนไว้ — Secure Attention Sequence)

use super::plan::{self, KeyEvent};
use super::{InputBackend, MouseButton};
use crate::config::TEXT_BATCH_PAUSE;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW, SendInput,
};

/// HID usage (Keyboard page) → (Windows virtual-key, ต้องตั้ง `KEYEVENTF_EXTENDEDKEY` ไหม)
///
/// ต้องครอบคลุมทุกปุ่มใน [`crate::keys::KEYS`] (มีเทสต์ตรวจ)
pub fn hid_to_vk(hid: u8) -> Option<(u16, bool)> {
    let h = u16::from(hid);
    let vk = match hid {
        0x04..=0x1D => (0x41 + h - 0x04, false), // A–Z
        0x1E..=0x26 => (0x31 + h - 0x1E, false), // 1–9
        0x27 => (0x30, false),                   // 0
        0x28 => (0x0D, false),                   // VK_RETURN
        0x29 => (0x1B, false),                   // VK_ESCAPE
        0x2A => (0x08, false),                   // VK_BACK
        0x2B => (0x09, false),                   // VK_TAB
        0x2C => (0x20, false),                   // VK_SPACE
        0x2D => (0xBD, false),                   // VK_OEM_MINUS
        0x2E => (0xBB, false),                   // VK_OEM_PLUS
        0x2F => (0xDB, false),                   // VK_OEM_4  [
        0x30 => (0xDD, false),                   // VK_OEM_6  ]
        0x31 => (0xDC, false),                   // VK_OEM_5  \
        0x33 => (0xBA, false),                   // VK_OEM_1  ;
        0x34 => (0xDE, false),                   // VK_OEM_7  '
        0x35 => (0xC0, false),                   // VK_OEM_3  `
        0x36 => (0xBC, false),                   // VK_OEM_COMMA
        0x37 => (0xBE, false),                   // VK_OEM_PERIOD
        0x38 => (0xBF, false),                   // VK_OEM_2  /
        0x39 => (0x14, false),                   // VK_CAPITAL
        0x3A..=0x45 => (0x70 + h - 0x3A, false), // F1–F12
        0x46 => (0x2C, true),                    // VK_SNAPSHOT
        0x47 => (0x91, false),                   // VK_SCROLL
        0x48 => (0x13, false),                   // VK_PAUSE
        0x49 => (0x2D, true),                    // VK_INSERT
        0x4A => (0x24, true),                    // VK_HOME
        0x4B => (0x21, true),                    // VK_PRIOR
        0x4C => (0x2E, true),                    // VK_DELETE
        0x4D => (0x23, true),                    // VK_END
        0x4E => (0x22, true),                    // VK_NEXT
        0x4F => (0x27, true),                    // VK_RIGHT
        0x50 => (0x25, true),                    // VK_LEFT
        0x51 => (0x28, true),                    // VK_DOWN
        0x52 => (0x26, true),                    // VK_UP
        0x65 => (0x5D, true),                    // VK_APPS
        0xE0 => (0xA2, false),                   // VK_LCONTROL
        0xE1 => (0xA0, false),                   // VK_LSHIFT
        0xE2 => (0xA4, false),                   // VK_LMENU
        0xE3 => (0x5B, true),                    // VK_LWIN
        0xE4 => (0xA3, true),                    // VK_RCONTROL
        0xE5 => (0xA1, false),                   // VK_RSHIFT
        0xE6 => (0xA5, true),                    // VK_RMENU (AltGr)
        0xE7 => (0x5C, true),                    // VK_RWIN
        _ => return None,
    };
    Some(vk)
}

fn keybd_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// [`KeyEvent`] → `INPUT` ของ SendInput (`scan_of` แยกออกมาเพื่อให้ทดสอบได้โดยไม่เรียก Win32)
fn to_input(ev: KeyEvent, scan_of: impl Fn(u16) -> u16) -> Option<INPUT> {
    let up = |u: bool| if u { KEYEVENTF_KEYUP } else { 0 };
    Some(match ev {
        KeyEvent::Unicode { unit, up: u } => keybd_input(0, unit, KEYEVENTF_UNICODE | up(u)),
        KeyEvent::Key { hid, up: u } => {
            let (vk, extended) = hid_to_vk(hid)?;
            let ext = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
            keybd_input(vk, scan_of(vk), ext | up(u))
        }
    })
}

fn scan_code(vk: u16) -> u16 {
    // SAFETY: ฟังก์ชันอ่านอย่างเดียว ไม่มี pointer
    (unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) }) as u16
}

fn to_inputs(events: &[KeyEvent]) -> Vec<INPUT> {
    events
        .iter()
        .filter_map(|&e| to_input(e, scan_code))
        .collect()
}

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
        let count = inputs.len() as u32; // ไม่เกิน ~70 ตัว (ชุดข้อความ / key tap)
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

    fn text(&self, text: &str) {
        for (i, batch) in plan::text_batches(text).iter().enumerate() {
            if i > 0 {
                std::thread::sleep(TEXT_BATCH_PAUSE);
            }
            self.send(&to_inputs(batch));
        }
    }

    fn key(&self, hid: u8, down: bool) {
        self.send(&to_inputs(&[KeyEvent::Key { hid, up: !down }]));
    }

    fn key_tap(&self, mods: u8, hid: u8) {
        self.send(&to_inputs(&plan::key_tap(mods, hid)));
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
    fn every_supported_key_has_a_vk() {
        for &(hid, name) in crate::keys::KEYS {
            assert!(hid_to_vk(hid).is_some(), "{name} ({hid:#x}) ไม่มี VK");
        }
        assert_eq!(hid_to_vk(0x00), None);
        assert_eq!(hid_to_vk(0x32), None);
    }

    #[test]
    fn extended_flag_on_the_right_keys() {
        use crate::keys::KEYS;
        // ลูกศร, Home/End, PgUp/PgDn, Ins/Del, Ctrl/Alt ขวา, Win, Menu, PrintScreen
        let extended = [
            0x46, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E, 0x4F, 0x50, 0x51, 0x52, 0x65, 0xE3, 0xE4,
            0xE6, 0xE7,
        ];
        for &(hid, name) in KEYS {
            let (_, ext) = hid_to_vk(hid).unwrap();
            assert_eq!(ext, extended.contains(&hid), "{name}");
        }
        // ตรวจผ่าน INPUT ที่สร้างจริง
        let i = to_input(
            KeyEvent::Key {
                hid: crate::keys::LEFT,
                up: true,
            },
            |_| 0x4B,
        )
        .unwrap();
        // SAFETY: เพิ่งเขียน union ด้วย field `ki`
        let ki = unsafe { i.Anonymous.ki };
        assert_eq!(ki.wVk, 0x25);
        assert_eq!(ki.wScan, 0x4B);
        assert_eq!(ki.dwFlags, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
        let i = to_input(
            KeyEvent::Key {
                hid: crate::keys::A,
                up: false,
            },
            |_| 0x1E,
        )
        .unwrap();
        // SAFETY: เช่นเดียวกัน
        assert_eq!(unsafe { i.Anonymous.ki.dwFlags }, 0);
    }

    #[test]
    fn unicode_events() {
        let i = to_input(
            KeyEvent::Unicode {
                unit: 0x0E17,
                up: true,
            },
            |_| unreachable!(),
        )
        .unwrap();
        // SAFETY: เพิ่งเขียน union ด้วย field `ki`
        let ki = unsafe { i.Anonymous.ki };
        assert_eq!(ki.wVk, 0);
        assert_eq!(ki.wScan, 0x0E17);
        assert_eq!(ki.dwFlags, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
        assert!(
            to_input(
                KeyEvent::Key {
                    hid: 0x00,
                    up: false
                },
                |_| 0
            )
            .is_none()
        );
        assert_eq!(scan_code(0x41), 0x1E, "MapVirtualKeyW(VK_A)");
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
