//! การเข้ารหัสของ protocol v3 (pure — ไม่มี I/O นอกจากสุ่มเลข) ดู `docs/PROTOCOL.md` และ `docs/SECURITY.md`
//!
//! **ห้ามคิด primitive เอง** — ใช้เฉพาะ:
//! - X25519 (`x25519-dalek`) — แลก key ตอนจับคู่
//! - HMAC-SHA512 (`hmac` + `sha2`, RFC 2104) — proof, กุญแจอุปกรณ์ `K`, กุญแจ session `Ks`, MAC ของ challenge
//! - XSalsa20-Poly1305 (`crypto_secretbox` = `nacl.secretbox`) — เข้ารหัสทุกข้อความหลังยืนยันตัวตน
//!
//! ฝั่งเว็บมีของคู่กันใน `web/qt-crypto.js` — ทั้งสองฝั่งต้องให้ผลตรงกับ `tests/vectors/crypto-v3.json`

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use crypto_secretbox::aead::{Aead, KeyInit as AeadKeyInit};
use crypto_secretbox::{Nonce, XSalsa20Poly1305};
use hmac::{Hmac, Mac};
use sha2::Sha512;
use x25519_dalek::{PublicKey, StaticSecret};

/// ป้ายขึ้นต้น transcript ของการจับคู่
pub const PAIR_LABEL: &[u8] = b"qt-pair-v3";
/// ความยาว nonce ที่สุ่ม (`sn` ของ server, `cn` ของ client)
pub const NONCE_BYTES: usize = 16;
/// ความยาวของ tag ของ secretbox (ต่อหน้า ciphertext)
pub const BOX_OVERHEAD: usize = 16;

/// ช่องทางของ session (อยู่ใน MAC และ `Ks` — key ของ `/ws` ใช้กับ `/audio` ไม่ได้)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Ws,
    Audio,
}

impl Channel {
    pub fn label(self) -> &'static [u8] {
        match self {
            Channel::Ws => b"ws",
            Channel::Audio => b"audio",
        }
    }
}

/// HMAC-SHA512(key, parts[0] ‖ parts[1] ‖ …)
pub fn hmac_sha512(key: &[u8], parts: &[&[u8]]) -> [u8; 64] {
    // HMAC รับ key ทุกความยาว (ยาวเกิน block → hash ก่อน ตาม RFC 2104) จึงไม่มีทาง error
    let mut mac = match <Hmac<Sha512> as hmac::KeyInit>::new_from_slice(key) {
        Ok(m) => m,
        Err(_) => return [0; 64],
    };
    for p in parts {
        mac.update(p);
    }
    let out = mac.finalize().into_bytes();
    let mut buf = [0u8; 64];
    buf.copy_from_slice(&out);
    buf
}

fn first32(full: &[u8; 64]) -> [u8; 32] {
    let mut k = [0u8; 32];
    k.copy_from_slice(&full[..32]);
    k
}

// ---------------------------------------------------------------------------
// การจับคู่
// ---------------------------------------------------------------------------

/// `T = "qt-pair-v3" ‖ cpk ‖ spk ‖ sn`
pub fn transcript(cpk: &[u8; 32], spk: &[u8; 32], sn: &[u8; NONCE_BYTES]) -> Vec<u8> {
    let mut t = Vec::with_capacity(PAIR_LABEL.len() + 32 + 32 + NONCE_BYTES);
    t.extend_from_slice(PAIR_LABEL);
    t.extend_from_slice(cpk);
    t.extend_from_slice(spk);
    t.extend_from_slice(sn);
    t
}

/// `proof_c = HMAC(S, "client" ‖ T)` — มือถือพิสูจน์ว่ารู้ secret `S`
pub fn proof_client(secret: &[u8], t: &[u8]) -> [u8; 64] {
    hmac_sha512(secret, &[b"client", t])
}

/// `proof_s = HMAC(S, "server" ‖ T)` — PC พิสูจน์ว่ารู้ secret `S` (กัน PC ปลอม)
pub fn proof_server(secret: &[u8], t: &[u8]) -> [u8; 64] {
    hmac_sha512(secret, &[b"server", t])
}

/// `K = HMAC(shared, "device-key" ‖ T)[0..32]` — กุญแจถาวรของอุปกรณ์
pub fn device_key(shared: &[u8; 32], t: &[u8]) -> [u8; 32] {
    first32(&hmac_sha512(shared, &[b"device-key", t]))
}

/// keypair X25519 (secret อยู่ในหน่วยความจำของ server ไม่เกิน 60 วินาที)
pub struct KeyPair {
    secret: StaticSecret,
    pub public: [u8; 32],
}

impl KeyPair {
    pub fn from_secret(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    /// keypair ใหม่จาก OS RNG — `None` ถ้า RNG ใช้ไม่ได้
    pub fn random() -> Option<Self> {
        crate::pairing::random_bytes::<32>().map(Self::from_secret)
    }

    /// X25519(secret, peer) — `None` ถ้า peer เป็นจุด low-order (ผลเป็นศูนย์ทั้งหมด)
    pub fn shared(&self, peer: &[u8; 32]) -> Option<[u8; 32]> {
        let s = self.secret.diffie_hellman(&PublicKey::from(*peer));
        s.was_contributory().then(|| s.to_bytes())
    }
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// `mac = HMAC(K, "auth" ‖ channel ‖ sn ‖ cn)`
pub fn auth_mac(
    k: &[u8; 32],
    channel: Channel,
    sn: &[u8; NONCE_BYTES],
    cn: &[u8; NONCE_BYTES],
) -> [u8; 64] {
    hmac_sha512(k, &[b"auth", channel.label(), sn, cn])
}

/// `Ks = HMAC(K, "session" ‖ channel ‖ sn ‖ cn)[0..32]` — ใหม่ทุกครั้งที่ต่อ
pub fn session_key(
    k: &[u8; 32],
    channel: Channel,
    sn: &[u8; NONCE_BYTES],
    cn: &[u8; NONCE_BYTES],
) -> [u8; 32] {
    first32(&hmac_sha512(k, &[b"session", channel.label(), sn, cn]))
}

/// ทิศทางของข้อความ (ไบต์แรกของ nonce)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Direction {
    ClientToServer = 0x01,
    ServerToClient = 0x02,
}

/// nonce 24 ไบต์ = `[ทิศทาง][0 × 15][counter u64 LE]`
pub fn nonce(dir: Direction, counter: u64) -> [u8; 24] {
    let mut n = [0u8; 24];
    n[0] = dir as u8;
    n[16..].copy_from_slice(&counter.to_le_bytes());
    n
}

/// ตัวเข้ารหัสของ session หนึ่ง — counter ทั้งสองทิศนับเอง (ไม่ส่งไปกับข้อความ)
///
/// - ข้อความถูกแก้ / ส่งซ้ำ / สลับลำดับ / หาย → [`SessionCipher::open`] คืน `None` แล้วใช้ต่อไม่ได้อีก
///   (ผู้เรียกต้องปิด connection ด้วย 4002)
/// - counter หมด (2^64 ข้อความ — ไม่มีทางเกิดจริง) → `seal` คืน `None`
pub struct SessionCipher {
    cipher: XSalsa20Poly1305,
    send_dir: Direction,
    recv_dir: Direction,
    send_ctr: u64,
    recv_ctr: u64,
    broken: bool,
}

impl SessionCipher {
    fn new(ks: &[u8; 32], send_dir: Direction, recv_dir: Direction) -> Self {
        Self {
            cipher: <XSalsa20Poly1305 as AeadKeyInit>::new(ks.into()),
            send_dir,
            recv_dir,
            send_ctr: 0,
            recv_ctr: 0,
            broken: false,
        }
    }

    /// ฝั่ง server: ส่ง 0x02, รับ 0x01
    pub fn server(ks: &[u8; 32]) -> Self {
        Self::new(ks, Direction::ServerToClient, Direction::ClientToServer)
    }

    /// ฝั่ง client (ใช้ในเทสต์ — ของจริงอยู่ใน `web/qt-crypto.js`)
    pub fn client(ks: &[u8; 32]) -> Self {
        Self::new(ks, Direction::ClientToServer, Direction::ServerToClient)
    }

    /// เข้ารหัส: ผลลัพธ์ = tag 16 ไบต์ ‖ ciphertext (เหมือน `nacl.secretbox`)
    pub fn seal(&mut self, plain: &[u8]) -> Option<Vec<u8>> {
        if self.broken || self.send_ctr == u64::MAX {
            return None;
        }
        let n = nonce(self.send_dir, self.send_ctr);
        let out = self.cipher.encrypt(Nonce::from_slice(&n), plain).ok()?;
        self.send_ctr += 1;
        Some(out)
    }

    /// ถอดรหัสข้อความถัดไป — ผิดครั้งเดียว = ใช้ session นี้ต่อไม่ได้
    pub fn open(&mut self, boxed: &[u8]) -> Option<Vec<u8>> {
        if self.broken || self.recv_ctr == u64::MAX {
            self.broken = true;
            return None;
        }
        let n = nonce(self.recv_dir, self.recv_ctr);
        match self.cipher.decrypt(Nonce::from_slice(&n), boxed) {
            Ok(plain) => {
                self.recv_ctr += 1;
                Some(plain)
            }
            Err(_) => {
                self.broken = true;
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// base64url (ไม่มี padding) — ใช้ใน JSON และ QR
// ---------------------------------------------------------------------------

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// ถอด base64url เป็น array ขนาดตายตัว (ความยาวผิด / ตัวอักษรผิด → `None`)
pub fn b64_fixed<const N: usize>(s: &str) -> Option<[u8; N]> {
    // จำกัดความยาวก่อนถอด (กัน input ยาวมาก)
    if s.len() > N.div_ceil(3) * 4 {
        return None;
    }
    URL_SAFE_NO_PAD.decode(s).ok()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn rfc7748_x25519() {
        let a: [u8; 32] = hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
            .try_into()
            .unwrap();
        let b: [u8; 32] = hex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb")
            .try_into()
            .unwrap();
        let ka = KeyPair::from_secret(a);
        let kb = KeyPair::from_secret(b);
        assert_eq!(
            ka.public.to_vec(),
            hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        );
        let shared = hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(ka.shared(&kb.public).unwrap().to_vec(), shared);
        assert_eq!(kb.shared(&ka.public).unwrap().to_vec(), shared);
    }

    #[test]
    fn low_order_point_is_rejected() {
        let k = KeyPair::random().unwrap();
        assert!(k.shared(&[0u8; 32]).is_none());
        let mut one = [0u8; 32];
        one[0] = 1;
        assert!(k.shared(&one).is_none());
    }

    #[test]
    fn nonce_layout() {
        let n = nonce(Direction::ServerToClient, 0x0102_0304_0506_0708);
        assert_eq!(n[0], 2);
        assert!(n[1..16].iter().all(|b| *b == 0));
        assert_eq!(&n[16..], &[8, 7, 6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn session_roundtrip_and_rejections() {
        let ks = [7u8; 32];
        let mut c = SessionCipher::client(&ks);
        let mut s = SessionCipher::server(&ks);
        let m0 = c.seal(b"hello").unwrap();
        let m1 = c.seal(b"world").unwrap();
        assert_eq!(m0.len(), 5 + BOX_OVERHEAD);
        assert_eq!(s.open(&m0).unwrap(), b"hello");
        assert_eq!(s.open(&m1).unwrap(), b"world");
        // ส่งซ้ำ (replay) → ผิด และ session เสีย
        assert!(s.open(&m1).is_none());
        assert!(s.open(&c.seal(b"x").unwrap()).is_none(), "เสียแล้วต้องเสียตลอด");

        // แก้ไบต์เดียว
        let mut c = SessionCipher::client(&ks);
        let mut s = SessionCipher::server(&ks);
        let mut m = c.seal(b"abc").unwrap();
        m[BOX_OVERHEAD] ^= 1;
        assert!(s.open(&m).is_none());

        // counter ข้าม (ข้อความหาย)
        let mut c = SessionCipher::client(&ks);
        let mut s = SessionCipher::server(&ks);
        let _lost = c.seal(b"a").unwrap();
        assert!(s.open(&c.seal(b"b").unwrap()).is_none());

        // ทิศทางกลับกัน (สะท้อนข้อความของ server กลับมา) → ผิด
        let mut s1 = SessionCipher::server(&ks);
        let mut s2 = SessionCipher::server(&ks);
        let echo = s1.seal(b"hi").unwrap();
        assert!(s2.open(&echo).is_none());

        // key ต่าง
        let mut c = SessionCipher::client(&ks);
        let mut s = SessionCipher::server(&[8u8; 32]);
        assert!(s.open(&c.seal(b"a").unwrap()).is_none());
        // สั้นกว่า tag
        let mut s = SessionCipher::server(&ks);
        assert!(s.open(&[0u8; 5]).is_none());
    }

    #[test]
    fn channels_give_different_keys() {
        let k = [1u8; 32];
        let (sn, cn) = ([2u8; 16], [3u8; 16]);
        assert_ne!(
            session_key(&k, Channel::Ws, &sn, &cn),
            session_key(&k, Channel::Audio, &sn, &cn)
        );
        assert_ne!(
            auth_mac(&k, Channel::Ws, &sn, &cn),
            auth_mac(&k, Channel::Audio, &sn, &cn)
        );
        assert_ne!(
            first32(&auth_mac(&k, Channel::Ws, &sn, &cn)),
            session_key(&k, Channel::Ws, &sn, &cn)
        );
    }

    #[test]
    fn base64url() {
        assert_eq!(b64(&[0xfb, 0xff]), "-_8");
        assert_eq!(b64_fixed::<2>("-_8"), Some([0xfb, 0xff]));
        assert_eq!(b64_fixed::<3>("-_8"), None);
        assert_eq!(b64_fixed::<2>("+/8"), None, "ต้องเป็น url-safe");
        assert_eq!(b64_fixed::<2>("-_8="), None, "ไม่มี padding");
        assert_eq!(b64_fixed::<16>(&"A".repeat(10_000)), None);
    }
}
