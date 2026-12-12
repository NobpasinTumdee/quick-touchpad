//! การจับคู่ (protocol v3): PIN + pairing secret ของ QR, การล็อก, session การจับคู่, ตั้งชื่ออุปกรณ์
//!
//! โมดูลนี้ pure (ไม่มี I/O นอกจากสุ่มเลข) — การหน่วงเวลา 800 ms ตอนผิดทำที่ `server::http`
//! ขั้นตอนเต็มอยู่ใน `docs/PROTOCOL.md` → "การจับคู่"

use crate::config::{
    DEVICE_ID_BYTES, MAX_PAIR_SESSIONS, PAIR_SESSION_TTL, PIN_LENGTH, PIN_MAX_ATTEMPTS,
    QR_SECRET_BYTES, TOKEN_BYTES,
};
use crate::crypto::{self, KeyPair, NONCE_BYTES};
use std::time::Instant;

/// วิธีที่มือถือได้ secret มา
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairMode {
    /// สแกน QR: secret สุ่ม 16 ไบต์ (`#p=<base64url>`)
    Qr,
    /// พิมพ์ PIN 4 หลัก (UTF-8)
    Pin,
}

/// คำตอบของ `pair/start`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub pair_id: String,
    pub spk: [u8; 32],
    pub sn: [u8; NONCE_BYTES],
}

/// ผลของ `pair/finish`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finish {
    /// ถูกต้อง — PIN และ QR secret ถูกเปลี่ยนแล้ว (ใช้ได้ครั้งเดียว)
    Accepted { key: [u8; 32], proof_s: [u8; 64] },
    /// proof ผิด — เหลือโอกาสอีก n ครั้ง
    Wrong { attempts_left: u32 },
    /// ล็อกอยู่ (รวมครั้งที่ผิดครบพอดี) — ต้องกด "สร้าง PIN ใหม่" บน PC
    Locked,
    /// ไม่มี `pair_id` นี้ / หมดอายุ / ถูกใช้ไปแล้ว — ไม่นับเป็นครั้งที่ผิด (มือถือเริ่มใหม่)
    Expired,
}

/// ผลของ `pair/start` ที่ไม่สำเร็จ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartError {
    Locked,
    /// public key ของมือถือใช้ไม่ได้ (จุด low-order)
    BadKey,
    /// OS RNG ใช้ไม่ได้
    Internal,
}

struct Session {
    id: String,
    shared: [u8; 32],
    transcript: Vec<u8>,
    created: Instant,
}

/// สถานะการจับคู่ปัจจุบัน
pub struct Pairing {
    pin: String,
    qr_secret: [u8; QR_SECRET_BYTES],
    failed: u32,
    locked: bool,
    sessions: Vec<Session>,
}

impl Default for Pairing {
    fn default() -> Self {
        Self::new()
    }
}

impl Pairing {
    /// สร้างพร้อม PIN และ QR secret สุ่มใหม่
    pub fn new() -> Self {
        Self::with_secrets(&random_pin(), random_qr_secret())
    }

    /// สร้างด้วยค่าที่กำหนด (ใช้ในเทสต์)
    pub fn with_secrets(pin: &str, qr_secret: [u8; QR_SECRET_BYTES]) -> Self {
        Self {
            pin: pin.to_string(),
            qr_secret,
            failed: 0,
            locked: false,
            sessions: Vec::new(),
        }
    }

    pub fn pin(&self) -> &str {
        &self.pin
    }

    pub fn qr_secret(&self) -> &[u8; QR_SECRET_BYTES] {
        &self.qr_secret
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn attempts_left(&self) -> u32 {
        PIN_MAX_ATTEMPTS.saturating_sub(self.failed)
    }

    /// สร้าง PIN + QR secret ใหม่พร้อมกัน + ปลดล็อก + รีเซ็ตตัวนับ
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
        self.qr_secret = random_qr_secret();
        self.failed = 0;
        self.locked = false;
    }

    fn prune(&mut self) {
        self.sessions
            .retain(|s| s.created.elapsed() < PAIR_SESSION_TTL);
    }

    /// ขั้นที่ 1: รับ public key ของมือถือ → keypair ชั่วคราวของ PC + `sn` (เก็บ 60 วินาที, สูงสุด 8 รายการ)
    pub fn start(&mut self, cpk: &[u8; 32]) -> Result<Started, StartError> {
        if self.locked {
            return Err(StartError::Locked);
        }
        self.prune();
        let kp = KeyPair::random().ok_or(StartError::Internal)?;
        let sn = random_bytes::<NONCE_BYTES>().ok_or(StartError::Internal)?;
        let id = random_bytes::<8>().ok_or(StartError::Internal)?;
        let shared = kp.shared(cpk).ok_or(StartError::BadKey)?;
        let transcript = crypto::transcript(cpk, &kp.public, &sn);
        if self.sessions.len() >= MAX_PAIR_SESSIONS {
            self.sessions.remove(0); // เก่าสุด
        }
        let pair_id = to_hex(&id);
        self.sessions.push(Session {
            id: pair_id.clone(),
            shared,
            transcript,
            created: Instant::now(),
        });
        Ok(Started {
            pair_id,
            spk: kp.public,
            sn,
        })
        // secret ของ keypair ชั่วคราวถูกทิ้งตรงนี้ (เก็บไว้แค่ shared)
    }

    /// ขั้นที่ 2: ตรวจ `proof_c` (constant-time) — `pair_id` หนึ่งลองได้ครั้งเดียว
    pub fn finish(&mut self, pair_id: &str, mode: PairMode, proof_c: &[u8; 64]) -> Finish {
        if self.locked {
            return Finish::Locked;
        }
        self.prune();
        let Some(i) = self.sessions.iter().position(|s| s.id == pair_id) else {
            return Finish::Expired;
        };
        let session = self.sessions.remove(i);
        let secret: Vec<u8> = match mode {
            PairMode::Qr => self.qr_secret.to_vec(),
            PairMode::Pin => self.pin.as_bytes().to_vec(),
        };
        let expected = crypto::proof_client(&secret, &session.transcript);
        if ct_eq(&expected, proof_c) {
            let key = crypto::device_key(&session.shared, &session.transcript);
            let proof_s = crypto::proof_server(&secret, &session.transcript);
            self.regenerate();
            // secret เปลี่ยนแล้ว → session อื่นที่ค้างอยู่ใช้ไม่ได้อยู่ดี ทิ้งเลย
            self.sessions.clear();
            return Finish::Accepted { key, proof_s };
        }
        self.failed = self.failed.saturating_add(1);
        if self.failed >= PIN_MAX_ATTEMPTS {
            self.locked = true;
            self.sessions.clear();
            Finish::Locked
        } else {
            Finish::Wrong {
                attempts_left: self.attempts_left(),
            }
        }
    }

    /// ทิ้ง session ที่ไปต่อไม่ได้ (เช่นหน้าต่างปิดระหว่างจับคู่) — ถ้ามีอยู่จริง สร้าง PIN/QR ใหม่ด้วย
    /// เพราะ `proof_c` ที่ถูกดักไปเดา PIN แบบ offline ได้ และ PIN นั้นยังไม่ถูกใช้ — คืน `true` ถ้าสร้างใหม่
    pub fn discard(&mut self, pair_id: &str) -> bool {
        self.prune();
        let Some(i) = self.sessions.iter().position(|s| s.id == pair_id) else {
            return false;
        };
        self.sessions.remove(i);
        let locked = self.locked;
        let failed = self.failed;
        self.regenerate();
        // การสร้างใหม่นี้ไม่ใช่การปลดล็อก
        self.locked = locked;
        self.failed = failed;
        true
    }

    /// จำนวน session การจับคู่ที่ค้างอยู่ (เทสต์)
    pub fn pending(&self) -> usize {
        self.sessions.len()
    }
}

fn random_qr_secret() -> [u8; QR_SECRET_BYTES] {
    // OS RNG ใช้ไม่ได้ → secret ที่ไม่มีใครรู้ (ศูนย์) ไม่ได้ — ใช้ PIN fallback ไม่ได้ด้วย
    // จึงใช้ค่าสุ่มจากเวลา+ที่อยู่หน่วยความจำ; ในทางปฏิบัติ getrandom บน Windows ไม่ล้มเหลว
    random_bytes::<QR_SECRET_BYTES>().unwrap_or_else(|| {
        let mut b = [0u8; QR_SECRET_BYTES];
        let pin = random_pin();
        b[..pin.len()].copy_from_slice(pin.as_bytes());
        b
    })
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

    use crate::crypto::{KeyPair, proof_client, proof_server, transcript};

    /// มือถือจำลอง: start → proof
    fn client_proof(p: &mut Pairing, secret: &[u8]) -> (Started, KeyPair, [u8; 64]) {
        let kp = KeyPair::random().unwrap();
        let st = p.start(&kp.public).unwrap();
        let t = transcript(&kp.public, &st.spk, &st.sn);
        let proof = proof_client(secret, &t);
        (st, kp, proof)
    }

    #[test]
    fn random_pin_has_four_digits() {
        for _ in 0..100 {
            let p = Pairing::new();
            assert_eq!(p.pin().len(), 4);
            assert!(p.pin().bytes().all(|b| b.is_ascii_digit()));
        }
    }

    #[test]
    fn qr_and_pin_both_work_and_rotate_together() {
        for mode in [PairMode::Qr, PairMode::Pin] {
            let mut p = Pairing::with_secrets("1234", [9; 16]);
            let secret: Vec<u8> = match mode {
                PairMode::Qr => vec![9; 16],
                PairMode::Pin => b"1234".to_vec(),
            };
            let (st, kp, proof) = client_proof(&mut p, &secret);
            let Finish::Accepted { key, proof_s } = p.finish(&st.pair_id, mode, &proof) else {
                panic!("{mode:?} failed")
            };
            // มือถือคำนวณ K และตรวจ proof_s ได้ตรงกัน
            let t = transcript(&kp.public, &st.spk, &st.sn);
            let shared = kp.shared(&st.spk).unwrap();
            assert_eq!(key, crypto::device_key(&shared, &t));
            assert_eq!(proof_s, proof_server(&secret, &t));
            assert_ne!(p.pin(), "1234", "ใช้ได้ครั้งเดียว");
            assert_ne!(p.qr_secret(), &[9; 16], "QR secret เปลี่ยนพร้อมกัน");
            // pair_id เดิมใช้ซ้ำไม่ได้
            assert_eq!(p.finish(&st.pair_id, mode, &proof), Finish::Expired);
        }
    }

    #[test]
    fn wrong_proofs_lock_after_five_and_mix_modes() {
        let mut p = Pairing::with_secrets("1234", [9; 16]);
        for left in (1..5).rev() {
            let (st, _, _) = client_proof(&mut p, b"1234");
            let mode = if left % 2 == 0 {
                PairMode::Qr
            } else {
                PairMode::Pin
            };
            assert_eq!(
                p.finish(&st.pair_id, mode, &[0u8; 64]),
                Finish::Wrong {
                    attempts_left: left
                }
            );
            // ลองซ้ำด้วย pair_id เดิม (เดาต่อใน session เดียว) ไม่ได้
            assert_eq!(p.finish(&st.pair_id, mode, &[1u8; 64]), Finish::Expired);
        }
        let (st, _, proof) = client_proof(&mut p, b"0000");
        assert_eq!(p.finish(&st.pair_id, PairMode::Pin, &proof), Finish::Locked);
        assert!(p.is_locked());
        assert!(matches!(
            p.start(&KeyPair::random().unwrap().public),
            Err(StartError::Locked)
        ));
        p.regenerate();
        assert!(!p.is_locked());
        assert_eq!(p.attempts_left(), 5);
        let pin = p.pin().as_bytes().to_vec();
        let (st, _, proof) = client_proof(&mut p, &pin);
        assert!(matches!(
            p.finish(&st.pair_id, PairMode::Pin, &proof),
            Finish::Accepted { .. }
        ));
    }

    #[test]
    fn discard_rotates_secrets_only_for_known_sessions() {
        let mut p = Pairing::with_secrets("1234", [9; 16]);
        let (st, _, _) = client_proof(&mut p, b"1234");
        assert!(!p.discard("nope"));
        assert_eq!(p.pin(), "1234");
        assert!(p.discard(&st.pair_id));
        assert_ne!(p.pin(), "1234");
        assert_ne!(p.qr_secret(), &[9; 16]);
        assert_eq!(p.attempts_left(), 5);
    }

    #[test]
    fn proof_for_one_mode_does_not_work_for_the_other() {
        let mut p = Pairing::with_secrets("1234", [9; 16]);
        let (st, _, proof) = client_proof(&mut p, b"1234");
        assert!(matches!(
            p.finish(&st.pair_id, PairMode::Qr, &proof),
            Finish::Wrong { .. }
        ));
    }

    #[test]
    fn sessions_are_bounded_and_low_order_rejected() {
        let mut p = Pairing::new();
        for _ in 0..20 {
            p.start(&KeyPair::random().unwrap().public).unwrap();
        }
        assert_eq!(p.pending(), MAX_PAIR_SESSIONS);
        assert_eq!(p.start(&[0u8; 32]), Err(StartError::BadKey));
        assert_eq!(p.attempts_left(), 5, "ไม่นับเป็นครั้งที่ผิด");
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
