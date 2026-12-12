//! helper registry เล็กๆ (Windows) — อ่าน/เขียน/ลบค่าเดี่ยวๆ โดยไม่ต้องเปิด/ปิด key เอง

#[cfg(windows)]
mod imp {
    use crate::win::wide;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY, REG_SZ, RRF_RT_REG_BINARY,
        RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    #[derive(Clone, Copy)]
    pub enum Root {
        CurrentUser,
        LocalMachine,
    }

    fn hkey(r: Root) -> HKEY {
        match r {
            Root::CurrentUser => HKEY_CURRENT_USER,
            Root::LocalMachine => HKEY_LOCAL_MACHINE,
        }
    }

    fn get(root: Root, key: &str, value: &str, flags: u32) -> Option<Vec<u8>> {
        let (k, v) = (wide(key), wide(value));
        let mut size: u32 = 0;
        // SAFETY: ถามขนาดก่อน (buffer null) แล้วอ่านจริงด้วย buffer ขนาดนั้น
        unsafe {
            let rc = RegGetValueW(
                hkey(root),
                k.as_ptr(),
                v.as_ptr(),
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != ERROR_SUCCESS || size > 64 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            let rc = RegGetValueW(
                hkey(root),
                k.as_ptr(),
                v.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            );
            if rc != ERROR_SUCCESS {
                return None;
            }
            buf.truncate(size as usize);
            Some(buf)
        }
    }

    pub fn read_string(root: Root, key: &str, value: &str) -> Option<String> {
        let b = get(root, key, value, RRF_RT_REG_SZ)?;
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16(&units).ok()
    }

    pub fn read_binary(root: Root, key: &str, value: &str) -> Option<Vec<u8>> {
        get(root, key, value, RRF_RT_REG_BINARY)
    }

    pub fn write_string(root: Root, key: &str, value: &str, data: &str) -> std::io::Result<()> {
        let (k, v, d) = (wide(key), wide(value), wide(data));
        // SAFETY: สตริงปิดท้ายด้วย 0 และมีชีวิตตลอดการเรียก; ขนาดรวม 0 ปิดท้าย
        let rc = unsafe {
            RegSetKeyValueW(
                hkey(root),
                k.as_ptr(),
                v.as_ptr(),
                REG_SZ,
                d.as_ptr().cast(),
                (d.len() * 2) as u32,
            )
        };
        ok(rc)
    }

    pub fn write_binary(root: Root, key: &str, value: &str, data: &[u8]) -> std::io::Result<()> {
        let (k, v) = (wide(key), wide(value));
        // SAFETY: เหมือน write_string
        let rc = unsafe {
            RegSetKeyValueW(
                hkey(root),
                k.as_ptr(),
                v.as_ptr(),
                REG_BINARY,
                data.as_ptr().cast(),
                data.len() as u32,
            )
        };
        ok(rc)
    }

    /// ลบค่า — ไม่มีอยู่แล้วถือว่าสำเร็จ
    pub fn delete_value(root: Root, key: &str, value: &str) -> std::io::Result<()> {
        let (k, v) = (wide(key), wide(value));
        // SAFETY: สตริงปิดท้ายด้วย 0
        let rc = unsafe { RegDeleteKeyValueW(hkey(root), k.as_ptr(), v.as_ptr()) };
        if rc == 2 || rc == 3 {
            return Ok(()); // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND
        }
        ok(rc)
    }

    fn ok(rc: u32) -> std::io::Result<()> {
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(rc as i32))
        }
    }
}

#[cfg(windows)]
pub use imp::*;
