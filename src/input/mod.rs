//! Input backend — จุดต่อขยายสำหรับระบบปฏิบัติการอื่น
//!
//! server รู้จักแค่ trait [`InputBackend`] ถ้าจะเพิ่ม macOS (CGEvent) หรือ Linux (uinput)
//! ให้เพิ่มไฟล์ backend ใหม่ แล้วเลือกใน [`default_backend`] โดยไม่ต้องแก้ server

pub mod log;
pub mod plan;
#[cfg(windows)]
pub mod windows;
pub mod worker;

use std::sync::Arc;

/// ปุ่มเมาส์
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    /// ทุกปุ่ม (ใช้ตอนปล่อยปุ่มที่ค้างทั้งหมด)
    pub const ALL: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

    /// index 0..3 สำหรับใช้กับ array
    pub fn index(self) -> usize {
        match self {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        }
    }
}

/// สิ่งที่ server สั่งได้ — ถูกเรียกจาก input worker thread เดียว ([`worker`]) ตามลำดับที่มือถือส่งมา
///
/// implementation ต้องไม่ panic (ถ้า panic worker จับไว้แล้วทำงานต่อ) และไม่ block นาน
/// (`text` พักสั้นๆ ระหว่างชุดได้)
pub trait InputBackend: Send + Sync {
    /// ขยับเมาส์แบบ relative (pixel)
    fn move_rel(&self, dx: i32, dy: i32);
    /// กด (`down = true`) หรือปล่อยปุ่ม
    fn button(&self, b: MouseButton, down: bool);
    /// คลิก (down+up ในครั้งเดียว)
    fn click(&self, b: MouseButton);
    /// scroll หน่วย wheel (120 = 1 notch): `dy` → แนวตั้ง (บวก = ขึ้น), `dx` → แนวนอน (บวก = ขวา)
    fn scroll(&self, dx: i32, dy: i32);
    /// พิมพ์ข้อความ Unicode (ไม่ขึ้นกับ layout ภาษาของ PC) — LF = Enter, TAB = Tab, CR ข้าม
    fn text(&self, text: &str);
    /// กด/ปล่อยปุ่มคีย์บอร์ด (USB HID usage, ดู [`crate::keys`])
    fn key(&self, hid: u8, down: bool);
    /// กดปุ่มหนึ่งครั้งพร้อม modifier ([`crate::keys::modbits`]) แบบ atomic (ไม่มี modifier ค้าง)
    fn key_tap(&self, mods: u8, hid: u8);
}

/// backend ที่ใช้จริง: Windows → SendInput, อื่นๆ หรือ `dry_run` → log อย่างเดียว
pub fn default_backend(dry_run: bool) -> Arc<dyn InputBackend> {
    #[cfg(windows)]
    if !dry_run {
        return Arc::new(windows::WindowsBackend::new());
    }
    let _ = dry_run;
    Arc::new(log::LogBackend::new())
}
