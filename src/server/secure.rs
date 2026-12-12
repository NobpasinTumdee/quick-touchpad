//! การยืนยันตัวตนและเข้ารหัสของ `/ws` และ `/audio` (protocol v3) — รายละเอียดใน `docs/PROTOCOL.md`
//!
//! 1. server ส่ง `{"type":"challenge","sn":<16 ไบต์ base64url>}` (text, ไม่เข้ารหัส)
//! 2. client ตอบ `{"type":"auth","cn":…,"mac":HMAC(K,"auth"‖channel‖sn‖cn)}` ภายใน 5 วินาที
//!    - ไม่ตอบ / รูปแบบผิด → ปิดเฉยๆ (ไม่ใช่ 4001 — ไม่ทำให้มือถือลบการจับคู่)
//!    - device id ไม่รู้จัก หรือ MAC ผิด → 4001
//! 3. หลังจากนั้นทุกข้อความเป็น binary = secretbox(Ks, nonce(ทิศทาง, counter))
//!    plaintext ไบต์แรก: `0x00` = ข้อความ binary ของ protocol, `0x01` = JSON
//!    ถอดไม่ผ่าน (แก้ไข / ส่งซ้ำ / ข้าม / text frame) → 4002
//!
//! ข้อความแรกที่เข้ารหัสจาก server (hello / format) พิสูจน์ว่า server รู้ `K` จริง

use super::ServerCtx;
use super::ws::close_with;
use crate::config::{
    WS_AUTH_TIMEOUT, WS_CLOSE_DECRYPT, WS_CLOSE_DECRYPT_REASON, WS_CLOSE_UNPAIRED,
    WS_CLOSE_UNPAIRED_REASON, WS_MAX_UNAUTHENTICATED, WS_MAX_UNAUTHENTICATED_PER_IP,
    WS_SEND_TIMEOUT,
};
use crate::crypto::{self, Channel, NONCE_BYTES, SessionCipher};
use crate::pairing;
use axum::extract::ws::{Message, WebSocket};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// ข้อความ (เข้ารหัส) ที่ส่งก่อน 4001 เมื่ออุปกรณ์ถูกลบจาก PC — มือถือลบกุญแจเฉพาะเมื่อได้ข้อความนี้
pub const UNPAIRED_JSON: &str = r#"{"type":"unpaired"}"#;

/// ไบต์แรกของ plaintext
pub const TAG_BIN: u8 = 0x00;
pub const TAG_JSON: u8 = 0x01;

#[derive(Deserialize)]
struct AuthMsg {
    #[serde(rename = "type")]
    kind: String,
    cn: String,
    mac: String,
}

/// ข้อความที่ถอดแล้ว
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    /// ข้อความ binary ของ protocol (ไบต์แรก = type)
    Bin(Vec<u8>),
    /// JSON (ยังไม่มีชนิดที่ client ส่ง — ignore แต่นับเป็น activity)
    Json(Vec<u8>),
    /// ws ping/pong หรือ plaintext ที่ไม่รู้จัก — นับเป็น activity
    Other,
    /// client ปิด / connection หลุด / หมดเวลา
    Closed,
    /// ถอดรหัสไม่ผ่าน → ผู้เรียกต้องปิดด้วย [`SecureSocket::close_decrypt`]
    Tampered,
}

/// WebSocket ที่ยืนยันตัวตนแล้ว — ส่ง/รับผ่าน secretbox เท่านั้น
pub struct SecureSocket {
    socket: WebSocket,
    cipher: SessionCipher,
    send_timeout: Duration,
}

/// ยืนยันตัวตนของ `device_id` บน `channel` — `None` = ปิดไปแล้ว (ผู้เรียกจบ session)
pub async fn handshake(
    mut socket: WebSocket,
    ctx: &ServerCtx,
    device_id: &str,
    channel: Channel,
) -> Option<SecureSocket> {
    let Some(k) = ctx.state.device_key(device_id) else {
        close_with(&mut socket, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
        return None;
    };
    let sn = pairing::random_bytes::<NONCE_BYTES>()?;
    let challenge = serde_json::json!({ "type": "challenge", "sn": crypto::b64(&sn) }).to_string();
    let sent = tokio::time::timeout(
        WS_SEND_TIMEOUT,
        socket.send(Message::Text(challenge.into())),
    );
    if !matches!(sent.await, Ok(Ok(()))) {
        return None;
    }

    // รอข้อความ auth (ws ping/pong ไม่นับ) — หมดเวลา = ปิดเฉยๆ
    let deadline = tokio::time::Instant::now() + WS_AUTH_TIMEOUT;
    let text = loop {
        match tokio::time::timeout_at(deadline, socket.recv()).await {
            Ok(Some(Ok(Message::Text(t)))) => break t,
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return None,
        }
    };
    let Ok(auth) = serde_json::from_str::<AuthMsg>(text.as_str()) else {
        return None;
    };
    let (Some(cn), Some(mac)) = (
        crypto::b64_fixed::<NONCE_BYTES>(&auth.cn),
        crypto::b64_fixed::<64>(&auth.mac),
    ) else {
        return None;
    };
    if auth.kind != "auth" {
        return None;
    }
    let expected = crypto::auth_mac(&k, channel, &sn, &cn);
    if !pairing::ct_eq(&expected, &mac) {
        close_with(&mut socket, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
        return None;
    }
    let ks = crypto::session_key(&k, channel, &sn, &cn);
    Some(SecureSocket {
        socket,
        cipher: SessionCipher::server(&ks),
        send_timeout: WS_SEND_TIMEOUT,
    })
}

impl SecureSocket {
    /// ใช้ timeout การส่งอื่น (เสียงใช้ `AUDIO_SEND_TIMEOUT`)
    pub fn with_send_timeout(mut self, t: Duration) -> Self {
        self.send_timeout = t;
        self
    }

    async fn send_plain(&mut self, tag: u8, body: &[u8]) -> bool {
        let mut plain = Vec::with_capacity(1 + body.len());
        plain.push(tag);
        plain.extend_from_slice(body);
        let Some(boxed) = self.cipher.seal(&plain) else {
            return false;
        };
        matches!(
            tokio::time::timeout(
                self.send_timeout,
                self.socket.send(Message::Binary(boxed.into()))
            )
            .await,
            Ok(Ok(()))
        )
    }

    /// ส่ง JSON (เข้ารหัส) — `false` = ส่งไม่ออก/หมดเวลา (ผู้เรียกจบ session)
    pub async fn send_json(&mut self, json: &str) -> bool {
        self.send_plain(TAG_JSON, json.as_bytes()).await
    }

    /// ส่งข้อความ binary ของ protocol (เข้ารหัส)
    pub async fn send_bin(&mut self, msg: &[u8]) -> bool {
        self.send_plain(TAG_BIN, msg).await
    }

    /// รับและถอดข้อความถัดไป (ไม่มี timeout — ผู้เรียกครอบเอง)
    pub async fn recv(&mut self) -> Incoming {
        match self.socket.recv().await {
            None | Some(Err(_)) | Some(Ok(Message::Close(_))) => Incoming::Closed,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => Incoming::Other,
            // หลังยืนยันตัวตน text frame ไม่ควรมี — ถือว่าถูกแทรก
            Some(Ok(Message::Text(_))) => Incoming::Tampered,
            Some(Ok(Message::Binary(b))) => match self.cipher.open(&b) {
                None => Incoming::Tampered,
                Some(p) => match p.split_first() {
                    Some((&TAG_BIN, rest)) => Incoming::Bin(rest.to_vec()),
                    Some((&TAG_JSON, rest)) => Incoming::Json(rest.to_vec()),
                    _ => Incoming::Other,
                },
            },
        }
    }

    /// ปิดด้วย code (ไม่เข้ารหัส — close frame ไม่มีข้อมูลลับ)
    pub async fn close(&mut self, code: u16, reason: &'static str) {
        close_with(&mut self.socket, code, reason).await;
    }

    pub async fn close_decrypt(&mut self) {
        self.close(WS_CLOSE_DECRYPT, WS_CLOSE_DECRYPT_REASON).await;
    }
}

/// งบ connection ที่ยังไม่ยืนยันตัวตน (S30): รวม ≤ [`WS_MAX_UNAUTHENTICATED`], ต่อ IP ≤ [`WS_MAX_UNAUTHENTICATED_PER_IP`]
///
/// กันคนใน Wi-Fi เดียวกันเปิด socket ค้างไว้ที่ขั้น challenge จนมือถือจริงต่อไม่ได้
/// (แต่ละอันถือได้ไม่เกิน [`WS_AUTH_TIMEOUT`] อยู่แล้ว)
#[derive(Clone, Default)]
pub struct UnauthBudget(Arc<Mutex<HashMap<IpAddr, usize>>>);

/// ช่องที่จองไว้ — คืนเมื่อ drop (ยืนยันเสร็จ / ล้มเหลว / task ถูกยกเลิก)
pub struct UnauthSlot {
    budget: UnauthBudget,
    ip: IpAddr,
}

impl UnauthBudget {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, usize>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn try_acquire(&self, ip: IpAddr) -> Option<UnauthSlot> {
        let mut m = self.lock();
        let total: usize = m.values().sum();
        let mine = m.get(&ip).copied().unwrap_or(0);
        if total >= WS_MAX_UNAUTHENTICATED || mine >= WS_MAX_UNAUTHENTICATED_PER_IP {
            return None;
        }
        *m.entry(ip).or_insert(0) += 1;
        Some(UnauthSlot {
            budget: self.clone(),
            ip,
        })
    }
}

impl Drop for UnauthSlot {
    fn drop(&mut self) {
        let mut m = self.budget.lock();
        if let Some(n) = m.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                m.remove(&self.ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauth_budget_limits_total_and_per_ip() {
        let b = UnauthBudget::default();
        let a: IpAddr = "192.168.1.5".parse().unwrap();
        let c: IpAddr = "192.168.1.6".parse().unwrap();
        let d: IpAddr = "192.168.1.7".parse().unwrap();
        let a1 = b.try_acquire(a).unwrap();
        let _a2 = b.try_acquire(a).unwrap();
        assert!(b.try_acquire(a).is_none(), "ต่อ IP");
        let _c1 = b.try_acquire(c).unwrap();
        let _c2 = b.try_acquire(c).unwrap();
        assert!(b.try_acquire(d).is_none(), "รวม");
        drop(a1);
        assert!(b.try_acquire(d).is_some());
    }
}
