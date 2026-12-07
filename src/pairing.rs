//! การจับคู่: PIN, การล็อก, ออก token, เทียบ token แบบ constant-time, ตั้งชื่ออุปกรณ์
//!
//! โมดูลนี้ pure (ไม่มี I/O นอกจากสุ่มเลข) — การหน่วงเวลา 800 ms ตอน PIN ผิดทำที่ `server::http`

use crate::config::{DEVICE_ID_BYTES, PIN_LENGTH, PIN_MAX_ATTEMPTS, TOKEN_BYTES};

/// ผลของการลองใส่ PIN
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinResult {
    /// ถูกต้อง — PIN ถูกเปลี่ยนเป็นค่าใหม่แล้ว (ใช้ได้ครั้งเดียว)
    Accepted,
    /// ผิด — เหลือโอกาสอีก n ครั้ง
    Wrong { attempts_left: u32 },
    /// ล็อกอยู่ (รวมถึงครั้งที่ผิดครบพอดี) — ต้องกด "สร้าง PIN ใหม่" บน PC
    Locked,
    /// รูปแบบไม่ถูกต้อง (ไม่ใช่ตัวเลข 4 หลัก) — ไม่นับเป็นครั้งที่ผิด
    Malformed,
}

/// สถานะ PIN ปัจจุบัน
#[derive(Debug, Clone)]
pub struct Pairing {
    pin: String,
    failed: u32,
    locked: bool,
}

impl Default for Pairing {
    fn default() -> Self {
        Self::new()
    }
}

impl Pairing {
    /// สร้างพร้อม PIN สุ่มใหม่
    pub fn new() -> Self {
        Self {
            pin: random_pin(),
            failed: 0,
            locked: false,
        }
    }

    /// สร้างด้วย PIN ที่กำหนด (ใช้ในเทสต์)
    pub fn with_pin(pin: &str) -> Self {
        Self {
            pin: pin.to_string(),
            failed: 0,
            locked: false,
        }
    }

    pub fn pin(&self) -> &str {
        &self.pin
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn attempts_left(&self) -> u32 {
        PIN_MAX_ATTEMPTS.saturating_sub(self.failed)
    }

    /// สร้าง PIN ใหม่ + ปลดล็อก + รีเซ็ตตัวนับ
    pub fn regenerate(&mut self) {
        let old = std::mem::take(&mut self.pin);
        // กันได้ PIN ซ้ำเดิม (ให้ผู้ใช้เห็นว่าเปลี่ยนจริง)
        let mut pin = random_pin();
        for _ in 0..8 {
            if pin != old {
                break;
            }
            pin = random_pin();
        }
        self.pin = pin;
        self.failed = 0;
        self.locked = false;
    }

    /// ลองใส่ PIN — ถ้าถูกต้อง PIN จะถูกสร้างใหม่ทันที
    pub fn try_pin(&mut self, input: &str) -> PinResult {
        if self.locked {
            return PinResult::Locked;
        }
        if input.len() != PIN_LENGTH || !input.bytes().all(|b| b.is_ascii_digit()) {
            return PinResult::Malformed;
        }
        if ct_eq(input.as_bytes(), self.pin.as_bytes()) {
            self.regenerate();
            return PinResult::Accepted;
        }
        self.failed = self.failed.saturating_add(1);
        if self.failed >= PIN_MAX_ATTEMPTS {
            self.locked = true;
            PinResult::Locked
        } else {
            PinResult::Wrong {
                attempts_left: self.attempts_left(),
            }
        }
    }
}

/// สุ่มไบต์ด้วย OS RNG
pub fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).ok()?;
    Some(buf)
}

/// PIN 4 หลัก กระจายสม่ำเสมอ (rejection sampling)
fn random_pin() -> String {
    let modulus = 10u32.pow(PIN_LENGTH as u32);
    let limit = u32::MAX - (u32::MAX % modulus);
    for _ in 0..16 {
        match getrandom::u32() {
            Ok(v) if v < limit => return format!("{:0width$}", v % modulus, width = PIN_LENGTH),
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    // OS RNG ใช้ไม่ได้ (แทบเป็นไปไม่ได้บน Windows) — ใช้เวลาเป็น fallback แทนการ crash
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() ^ (d.as_secs() as u32))
        .unwrap_or(0);
    format!("{:0width$}", nanos % modulus, width = PIN_LENGTH)
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// token ใหม่ (hex 64 ตัว) — `None` ถ้า OS RNG ใช้ไม่ได้ (ห้ามออก token ที่เดาได้)
pub fn new_token() -> Option<String> {
    random_bytes::<TOKEN_BYTES>().map(|b| to_hex(&b))
}

/// device id ใหม่ (hex 8 ตัว)
pub fn new_device_id() -> Option<String> {
    random_bytes::<DEVICE_ID_BYTES>().map(|b| to_hex(&b))
}

/// เทียบแบบ constant-time (เวลาไม่ขึ้นกับตำแหน่งที่ต่างกัน)
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// ชื่อพื้นฐานจาก User-Agent: iPhone / iPad / Android / `fallback`
pub fn base_name_from_user_agent<'a>(ua: &str, fallback: &'a str) -> &'a str {
    let ua = ua.to_ascii_lowercase();
    if ua.contains("iphone") || ua.contains("ipod") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("android") {
        "Android"
    } else {
        fallback
    }
}

/// ชื่ออุปกรณ์ที่ไม่ซ้ำกับ `existing` — ถ้าซ้ำต่อท้ายด้วยเลข (`iPhone 2`, `iPhone 3`, …)
pub fn unique_device_name<'a>(
    base: &str,
    existing: impl Iterator<Item = &'a str> + Clone,
) -> String {
    let taken = |name: &str| existing.clone().any(|e| e == name);
    if !taken(base) {
        return base.to_string();
    }
    (2u32..)
        .map(|n| format!("{base} {n}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| base.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_pin_has_four_digits() {
        for _ in 0..100 {
            let p = Pairing::new();
            assert_eq!(p.pin().len(), 4);
            assert!(p.pin().bytes().all(|b| b.is_ascii_digit()));
        }
    }

    #[test]
    fn correct_pin_is_accepted_and_regenerated() {
        let mut p = Pairing::with_pin("1234");
        assert_eq!(p.try_pin("1234"), PinResult::Accepted);
        assert_ne!(p.pin(), "1234", "PIN ใช้ได้ครั้งเดียว ต้องเปลี่ยนทันที");
        assert_eq!(p.try_pin("1234"), PinResult::Wrong { attempts_left: 4 });
    }

    #[test]
    fn five_wrong_attempts_lock() {
        let mut p = Pairing::with_pin("1234");
        for left in (1..5).rev() {
            assert_eq!(
                p.try_pin("0000"),
                PinResult::Wrong {
                    attempts_left: left
                }
            );
        }
        assert_eq!(p.try_pin("0000"), PinResult::Locked);
        assert!(p.is_locked());
        // ล็อกแล้ว แม้ PIN ถูกก็ต้องปฏิเสธ
        assert_eq!(p.try_pin("1234"), PinResult::Locked);
        assert_eq!(p.pin(), "1234");
    }

    #[test]
    fn regenerate_unlocks() {
        let mut p = Pairing::with_pin("1234");
        for _ in 0..5 {
            p.try_pin("9999");
        }
        assert!(p.is_locked());
        p.regenerate();
        assert!(!p.is_locked());
        assert_eq!(p.attempts_left(), 5);
        let pin = p.pin().to_string();
        assert_eq!(p.try_pin(&pin), PinResult::Accepted);
    }

    #[test]
    fn malformed_pin_does_not_count() {
        let mut p = Pairing::with_pin("1234");
        for bad in ["", "123", "12345", "abcd", "12a4", "١٢٣٤"] {
            assert_eq!(p.try_pin(bad), PinResult::Malformed, "{bad:?}");
        }
        assert_eq!(p.attempts_left(), 5);
    }

    #[test]
    fn tokens_are_random_hex() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert_eq!(new_device_id().unwrap().len(), 8);
    }

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"abcd", b"abcd"));
        assert!(!ct_eq(b"abcd", b"abce"));
        assert!(!ct_eq(b"abcd", b"abc"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn user_agent_to_name() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15";
        let ipad = "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15";
        let android =
            "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 Chrome/131 Mobile";
        let desktop = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
        assert_eq!(base_name_from_user_agent(iphone, "มือถือ"), "iPhone");
        assert_eq!(base_name_from_user_agent(ipad, "มือถือ"), "iPad");
        assert_eq!(base_name_from_user_agent(android, "มือถือ"), "Android");
        assert_eq!(base_name_from_user_agent(desktop, "มือถือ"), "มือถือ");
        assert_eq!(base_name_from_user_agent("", "มือถือ"), "มือถือ");
    }

    #[test]
    fn duplicate_names_get_suffix() {
        let none: [&str; 0] = [];
        assert_eq!(unique_device_name("iPhone", none.iter().copied()), "iPhone");
        let one = ["iPhone"];
        assert_eq!(
            unique_device_name("iPhone", one.iter().copied()),
            "iPhone 2"
        );
        let many = ["iPhone", "iPhone 2", "Android"];
        assert_eq!(
            unique_device_name("iPhone", many.iter().copied()),
            "iPhone 3"
        );
        assert_eq!(unique_device_name("iPad", many.iter().copied()), "iPad");
    }
}
