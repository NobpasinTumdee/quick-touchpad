//! ตัวช่วยเล็กๆ สำหรับเรียก Win32 (ใช้เฉพาะบน Windows)

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

/// แปลงเป็น UTF-16 ปิดท้ายด้วย 0 (สำหรับส่งให้ API ที่รับ `PCWSTR`)
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// คัดลอกข้อความลง buffer UTF-16 ขนาดคงที่ (ตัดให้พอดีและปิดท้ายด้วย 0 เสมอ)
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let Some(max) = dst.len().checked_sub(1) else {
        return;
    };
    let mut n = 0;
    for (slot, c) in dst.iter_mut().zip(s.encode_utf16().take(max)) {
        *slot = c;
        n += 1;
    }
    dst[n] = 0;
}

/// HANDLE ที่ปิดตัวเองเมื่อ drop
pub struct OwnedHandle(pub HANDLE);

impl OwnedHandle {
    /// คืน `None` ถ้า handle เป็น null / INVALID_HANDLE_VALUE
    pub fn new(h: HANDLE) -> Option<Self> {
        (!h.is_null() && h as isize != -1).then_some(Self(h))
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: handle เป็นของเราและยังไม่ถูกปิด
        unsafe {
            CloseHandle(self.0);
        }
    }
}

// SAFETY: HANDLE ของ kernel object ใช้ข้าม thread ได้
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_wide_truncates_and_terminates() {
        let mut buf = [1u16; 4];
        copy_wide(&mut buf, "abcdef");
        assert_eq!(buf, [b'a' as u16, b'b' as u16, b'c' as u16, 0]);
        copy_wide(&mut buf, "x");
        assert_eq!(buf[..2], [b'x' as u16, 0]);
        assert_eq!(wide("ab"), [97, 98, 0]);
    }
}
