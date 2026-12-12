//! เข้ารหัสค่าลับก่อนเขียนลง `data.json` ด้วย Windows DPAPI (`CryptProtectData`, ขอบเขต CurrentUser)
//!
//! - ไฟล์ที่ถูกคัดลอกไปเครื่องอื่น / บัญชีอื่น → [`unprotect`] คืน `None` (ผู้เรียกถือว่าไม่มีอุปกรณ์นั้น)
//! - **ไม่กัน** malware ที่รันด้วยบัญชีเดียวกัน (มันเรียก DPAPI เองได้) — ดู `docs/SECURITY.md` S18
//! - non-Windows: ไม่มี DPAPI → เก็บแบบไม่เข้ารหัส (ไม่ใช่เป้าหมายของโปรแกรม แค่ให้ build/test ได้)

/// entropy เสริม — แยกค่าของเราออกจากข้อมูล DPAPI อื่นของ user เดียวกัน (domain separation)
const ENTROPY: &[u8] = b"QuickTouchpad.device-key.v3";

#[cfg(windows)]
mod imp {
    use super::ENTROPY;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        }
    }

    /// คัดลอกผลลัพธ์ออกมาแล้วคืนหน่วยความจำที่ DPAPI จองไว้
    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if out.pbData.is_null() {
            return Vec::new();
        }
        // SAFETY: DPAPI คืน buffer ขนาด cbData ที่จองด้วย LocalAlloc — อ่านแล้วคืนด้วย LocalFree
        unsafe {
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData.cast());
            v
        }
    }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        if u32::try_from(plain.len()).is_err() {
            return None;
        }
        let input = blob(plain);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: input/entropy ชี้ไป slice ที่มีชีวิตตลอดการเรียก; out เป็น out-pointer
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| take(out))
    }

    pub fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
        if u32::try_from(sealed.len()).is_err() {
            return None;
        }
        let input = blob(sealed);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: เหมือน protect
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| take(out))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        Some(plain.to_vec())
    }
    pub fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
        Some(sealed.to_vec())
    }
}

/// เข้ารหัสด้วย DPAPI (CurrentUser) — `None` ถ้า DPAPI ล้มเหลว
pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    imp::protect(plain)
}

/// ถอดรหัส — `None` ถ้าไม่ใช่ข้อมูลของ user นี้บนเครื่องนี้ หรือข้อมูลเสีย
pub fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    imp::unprotect(sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let secret = [42u8; 32];
        let sealed = protect(&secret).unwrap();
        assert_eq!(unprotect(&sealed).unwrap(), secret);
        #[cfg(windows)]
        {
            assert!(!sealed.windows(32).any(|w| w == secret), "ต้องไม่มีค่าเดิมในไฟล์");
            let mut bad = sealed.clone();
            let i = bad.len() - 5;
            bad[i] ^= 1;
            assert!(unprotect(&bad).is_none());
            assert!(unprotect(b"garbage").is_none());
            assert!(unprotect(&[]).is_none());
        }
    }
}
