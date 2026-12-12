//! ปุ่มคีย์บอร์ดแบบไม่ผูกกับ OS — ใช้รหัส USB HID Usage ID (Keyboard page 0x07)
//!
//! protocol (`0x11`, `0x12`) ส่งรหัสชุดนี้ แต่ละ backend แปลงเป็นปุ่มของ OS เอง
//! (Windows: `input/windows.rs::hid_to_vk`) — เพิ่มปุ่มใหม่: เพิ่มใน [`KEYS`] + ตารางของทุก backend + `docs/PROTOCOL.md`

pub const A: u8 = 0x04;
pub const C: u8 = 0x06;
pub const ENTER: u8 = 0x28;
pub const ESCAPE: u8 = 0x29;
pub const BACKSPACE: u8 = 0x2A;
pub const TAB: u8 = 0x2B;
pub const SPACE: u8 = 0x2C;
pub const F1: u8 = 0x3A;
pub const DELETE: u8 = 0x4C;
pub const RIGHT: u8 = 0x4F;
pub const LEFT: u8 = 0x50;
pub const DOWN: u8 = 0x51;
pub const UP: u8 = 0x52;
pub const LEFT_CTRL: u8 = 0xE0;
pub const LEFT_SHIFT: u8 = 0xE1;
pub const LEFT_ALT: u8 = 0xE2;
pub const LEFT_GUI: u8 = 0xE3;
pub const RIGHT_CTRL: u8 = 0xE4;
pub const RIGHT_ALT: u8 = 0xE6;

/// bit ของ `mods` ในข้อความ `0x12`
pub mod modbits {
    pub const CTRL: u8 = 0x01;
    pub const SHIFT: u8 = 0x02;
    pub const ALT: u8 = 0x04;
    pub const WIN: u8 = 0x08;
    /// bit ที่รู้จักทั้งหมด (ที่เหลือถูกตัดทิ้ง)
    pub const ALL: u8 = 0x0F;
}

/// modifier ตามลำดับที่กด (ปล่อยย้อนลำดับ): bit → HID
pub const MODIFIER_ORDER: [(u8, u8); 4] = [
    (modbits::CTRL, LEFT_CTRL),
    (modbits::SHIFT, LEFT_SHIFT),
    (modbits::ALT, LEFT_ALT),
    (modbits::WIN, LEFT_GUI),
];

/// ทุกปุ่มที่รองรับ: (HID, ชื่อ) — เรียงตาม HID
pub const KEYS: &[(u8, &str)] = &[
    (0x04, "A"),
    (0x05, "B"),
    (0x06, "C"),
    (0x07, "D"),
    (0x08, "E"),
    (0x09, "F"),
    (0x0A, "G"),
    (0x0B, "H"),
    (0x0C, "I"),
    (0x0D, "J"),
    (0x0E, "K"),
    (0x0F, "L"),
    (0x10, "M"),
    (0x11, "N"),
    (0x12, "O"),
    (0x13, "P"),
    (0x14, "Q"),
    (0x15, "R"),
    (0x16, "S"),
    (0x17, "T"),
    (0x18, "U"),
    (0x19, "V"),
    (0x1A, "W"),
    (0x1B, "X"),
    (0x1C, "Y"),
    (0x1D, "Z"),
    (0x1E, "1"),
    (0x1F, "2"),
    (0x20, "3"),
    (0x21, "4"),
    (0x22, "5"),
    (0x23, "6"),
    (0x24, "7"),
    (0x25, "8"),
    (0x26, "9"),
    (0x27, "0"),
    (0x28, "Enter"),
    (0x29, "Escape"),
    (0x2A, "Backspace"),
    (0x2B, "Tab"),
    (0x2C, "Space"),
    (0x2D, "- _"),
    (0x2E, "= +"),
    (0x2F, "[ {"),
    (0x30, "] }"),
    (0x31, "\\ |"),
    (0x33, "; :"),
    (0x34, "' \""),
    (0x35, "` ~"),
    (0x36, ", <"),
    (0x37, ". >"),
    (0x38, "/ ?"),
    (0x39, "CapsLock"),
    (0x3A, "F1"),
    (0x3B, "F2"),
    (0x3C, "F3"),
    (0x3D, "F4"),
    (0x3E, "F5"),
    (0x3F, "F6"),
    (0x40, "F7"),
    (0x41, "F8"),
    (0x42, "F9"),
    (0x43, "F10"),
    (0x44, "F11"),
    (0x45, "F12"),
    (0x46, "PrintScreen"),
    (0x47, "ScrollLock"),
    (0x48, "Pause"),
    (0x49, "Insert"),
    (0x4A, "Home"),
    (0x4B, "PageUp"),
    (0x4C, "Delete"),
    (0x4D, "End"),
    (0x4E, "PageDown"),
    (0x4F, "ArrowRight"),
    (0x50, "ArrowLeft"),
    (0x51, "ArrowDown"),
    (0x52, "ArrowUp"),
    (0x65, "ContextMenu"),
    (0xE0, "LeftCtrl"),
    (0xE1, "LeftShift"),
    (0xE2, "LeftAlt"),
    (0xE3, "LeftWin"),
    (0xE4, "RightCtrl"),
    (0xE5, "RightShift"),
    (0xE6, "RightAlt"),
    (0xE7, "RightWin"),
];

/// รองรับปุ่มนี้ไหม (ไม่รองรับ → protocol ignore)
pub fn is_supported(hid: u8) -> bool {
    KEYS.binary_search_by_key(&hid, |&(h, _)| h).is_ok()
}

/// ชื่อปุ่ม (ใช้ใน log / เอกสาร)
pub fn name(hid: u8) -> Option<&'static str> {
    KEYS.binary_search_by_key(&hid, |&(h, _)| h)
        .ok()
        .map(|i| KEYS[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        assert!(KEYS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn lookups() {
        assert!(is_supported(A));
        assert!(is_supported(LEFT_GUI));
        assert!(!is_supported(0x00));
        assert!(!is_supported(0x32)); // Non-US # — ไม่รองรับ
        assert!(!is_supported(0xFF));
        assert_eq!(name(ENTER), Some("Enter"));
        for (_, hid) in MODIFIER_ORDER {
            assert!(is_supported(hid));
        }
    }
}
