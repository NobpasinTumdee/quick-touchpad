//! WebSocket session `/ws`: ยืนยันตัวตน (challenge), hello, heartbeat, dispatch input, cleanup
//!
//! ลำดับ:
//! 1. จองช่อง connection (เต็ม → 503) + งบ connection ที่ยังไม่ยืนยัน (เต็ม → 503) ก่อน upgrade
//! 2. upgrade → challenge/auth ([`secure::handshake`]) ไม่ผ่าน → 4001 / ปิด
//! 3. ส่ง `hello` (เข้ารหัส), อัปเดต last_seen, ทำเครื่องหมายออนไลน์
//! 4. วนรับข้อความ (เข้ารหัส): protocol → คิวของ input worker (รอถ้าคิวเต็ม), ping → pong
//!    - ถอดรหัสไม่ผ่าน → 4002
//!    - หยุดรับคำสั่งชั่วคราว → ทิ้ง input ทั้งหมด (ping ยังตอบ); ปิดคีย์บอร์ด → ทิ้ง `0x10–0x12`
//!    - ตั้งค่าเปลี่ยน → ส่ง `{"type":"state",…}`
//!    - ไม่มีข้อความเลย `WS_IDLE_TIMEOUT` → ปิด
//!    - อุปกรณ์ถูกลบ → Close 4001 ทันที
//!    - ออกจากโปรแกรม → Close 1001
//! 5. ปิดด้วยเหตุผลใดก็ตาม → ปล่อยปุ่มเมาส์/คีย์บอร์ดที่ connection นี้กดค้างไว้ทั้งหมด ([`HeldInputs`] Drop)

use super::secure::{self, Incoming, UnauthSlot};
use super::{ConnPermit, ServerCtx};
use crate::config::{
    WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON, WS_CLOSE_SEND_TIMEOUT, WS_CLOSE_UNPAIRED,
    WS_CLOSE_UNPAIRED_REASON, WS_IDLE_TIMEOUT, WS_MAX_MESSAGE_BYTES,
};
use crate::crypto::Channel;
use crate::input::MouseButton;
use crate::input::worker::{InputCmd, InputQueue, KeySet};
use crate::protocol::{self, ClientMsg};
use axum::Extension;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::net::SocketAddr;

#[derive(Deserialize)]
pub struct WsQuery {
    /// device id (ไม่ใช่ความลับ)
    #[serde(default)]
    pub d: String,
}

/// จองงบ connection ที่ยังไม่ยืนยัน — ใช้ร่วมกับ `/audio`
pub fn acquire_unauth(ctx: &ServerCtx, peer: SocketAddr) -> Result<UnauthSlot, Response> {
    ctx.unauth
        .try_acquire(peer.ip())
        .ok_or_else(|| (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response())
}

/// `GET /ws?d=<device_id>`
pub async fn handler(
    State(ctx): State<ServerCtx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    permit: Option<Extension<ConnPermit>>,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = ctx.state.try_acquire_ws() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many connections").into_response();
    };
    let unauth = match acquire_unauth(&ctx, peer) {
        Ok(u) => u,
        Err(res) => return res,
    };
    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            session(socket, ctx, q.d, unauth).await;
            drop(slot);
            drop(permit);
        })
}

/// ปุ่มเมาส์/คีย์บอร์ดที่ connection นี้กดค้างไว้ — ปล่อยทั้งหมดเมื่อ drop (รวมถึงกรณี panic / task ถูกยกเลิก)
///
/// คำสั่งปล่อยต่อท้ายคิวของ worker จึงทำหลังคำสั่งเดิมของ connection นี้เสมอ
pub struct HeldInputs {
    queue: InputQueue,
    buttons: [bool; 3],
    keys: KeySet,
}

impl HeldInputs {
    pub fn new(queue: InputQueue) -> Self {
        Self {
            queue,
            buttons: [false; 3],
            keys: KeySet::default(),
        }
    }

    pub async fn button(&mut self, b: MouseButton, down: bool) {
        self.buttons[b.index()] = down;
        self.queue.send(InputCmd::Button(b, down)).await;
    }

    pub async fn key(&mut self, hid: u8, down: bool) {
        self.keys.set(hid, down);
        self.queue.send(InputCmd::Key(hid, down)).await;
    }
}

impl Drop for HeldInputs {
    fn drop(&mut self) {
        if self.buttons.iter().any(|b| *b) || !self.keys.is_empty() {
            self.queue.send_from_sync(InputCmd::ReleaseAll {
                buttons: self.buttons,
                keys: self.keys,
            });
        }
    }
}

/// ส่ง close frame (รอไม่เกิน `WS_CLOSE_SEND_TIMEOUT`) — ใช้ร่วมกับ `/audio`
pub async fn close_with(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let frame = CloseFrame {
        code,
        reason: reason.into(),
    };
    let _ = tokio::time::timeout(
        WS_CLOSE_SEND_TIMEOUT,
        socket.send(Message::Close(Some(frame))),
    )
    .await;
}

/// ข้อความสถานะที่มือถือใช้ซ่อนปุ่ม ⌨ / แสดง "PC หยุดรับคำสั่งชั่วคราว"
fn state_json(kind: &str, ctx: &ServerCtx) -> String {
    let mut v =
        serde_json::from_str::<serde_json::Value>(&protocol::hello_json(ctx.state.pc_name()))
            .unwrap_or_else(|_| serde_json::json!({}));
    v["type"] = kind.into();
    v["keyboard"] = ctx.state.settings().allow_keyboard.into();
    v["paused"] = ctx.state.paused().into();
    v.to_string()
}

async fn session(mut socket: WebSocket, ctx: ServerCtx, device_id: String, unauth: UnauthSlot) {
    // subscribe ก่อนตรวจ เพื่อไม่พลาดการลบที่เกิดระหว่างนั้น
    let mut devices = ctx.state.subscribe_devices();
    devices.mark_unchanged();
    let mut version = ctx.state.subscribe_version();
    let mut shutdown = ctx.state.subscribe_shutdown();
    if *shutdown.borrow_and_update() {
        close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
        return;
    }
    let Some(mut sock) = secure::handshake(socket, &ctx, &device_id, Channel::Ws).await else {
        return;
    };
    drop(unauth);
    version.mark_unchanged();

    if !sock.send_json(&state_json("hello", &ctx)).await {
        return;
    }
    let mut last_state = (ctx.state.settings().allow_keyboard, ctx.state.paused());
    ctx.state.touch_last_seen(&device_id);
    let _online = ctx.state.go_online(&device_id);
    let mut held = HeldInputs::new(ctx.input.clone());

    loop {
        tokio::select! {
            received = tokio::time::timeout(WS_IDLE_TIMEOUT, sock.recv()) => {
                let msg = match received {
                    Err(_idle) => break,
                    Ok(m) => m,
                };
                match msg {
                    Incoming::Closed => break,
                    Incoming::Tampered => {
                        sock.close_decrypt().await;
                        break;
                    }
                    Incoming::Bin(bytes) => {
                        let Some(cmd) = protocol::parse(&bytes) else { continue };
                        if dispatch(cmd, &ctx, &mut held).await && !sock.send_bin(&protocol::PONG).await {
                            break;
                        }
                    }
                    // JSON จาก client / ws-ping: ignore แต่นับเป็น activity
                    Incoming::Json(_) | Incoming::Other => {}
                }
            }
            _ = version.changed() => {
                let now = (ctx.state.settings().allow_keyboard, ctx.state.paused());
                if now != last_state {
                    last_state = now;
                    if !sock.send_json(&state_json("state", &ctx)).await {
                        break;
                    }
                }
            }
            changed = devices.changed() => {
                if changed.is_err() || !ctx.state.device_exists(&device_id) {
                    // บอกแบบเข้ารหัสก่อน — close code ปลอมได้ แต่ข้อความนี้ปลอมไม่ได้
                    // (มือถือลบกุญแจเฉพาะเมื่อได้ข้อความนี้)
                    let _ = sock.send_json(secure::UNPAIRED_JSON).await;
                    sock.close(WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
                    break;
                }
            }
            _ = shutdown.changed() => {
                // ออกจากโปรแกรม: บอกลาด้วย 1001 (มือถือจะลองต่อใหม่เองเมื่อ PC กลับมา)
                sock.close(WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
                break;
            }
        }
    }
    // `held` drop → ปล่อยปุ่มที่ค้าง, `_online` drop → ออฟไลน์
}

/// ส่งคำสั่งเข้าคิวของ input worker (รอถ้าคิวเต็ม) — คืน `true` ถ้าต้องตอบ pong
async fn dispatch(cmd: ClientMsg, ctx: &ServerCtx, held: &mut HeldInputs) -> bool {
    if cmd == ClientMsg::Ping {
        return true;
    }
    // หยุดชั่วคราว → ทิ้งทุก input (ปุ่มที่ค้างถูกปล่อยไปแล้วตอนกดหยุด)
    if ctx.state.paused() {
        return false;
    }
    let keyboard = matches!(
        cmd,
        ClientMsg::Text(_) | ClientMsg::Key { .. } | ClientMsg::KeyTap { .. }
    );
    if keyboard && !ctx.state.settings().allow_keyboard {
        return false;
    }
    let cmd = match cmd {
        ClientMsg::Ping => return true,
        ClientMsg::Button { button, down } => {
            held.button(button, down).await;
            return false;
        }
        ClientMsg::Key { hid, down } => {
            held.key(hid, down).await;
            return false;
        }
        ClientMsg::Move { dx, dy } => InputCmd::Move(dx, dy),
        ClientMsg::Click { button } => InputCmd::Click(button),
        ClientMsg::Scroll { dx, dy } => InputCmd::Scroll(dx, dy),
        ClientMsg::Text(text) => InputCmd::Text(text),
        ClientMsg::KeyTap { mods, hid } => InputCmd::KeyTap(mods, hid),
    };
    ctx.input.send(cmd).await;
    false
}
