//! WebSocket session: ตรวจ token, hello, heartbeat, dispatch input, cleanup
//!
//! ลำดับ:
//! 1. จองช่อง connection (เต็ม → 503 ก่อน upgrade)
//! 2. upgrade → ตรวจ token ไม่ผ่าน → Close 4001 "unpaired"
//! 3. ส่ง `hello` (text JSON), อัปเดต last_seen, ทำเครื่องหมายออนไลน์
//! 4. วนรับข้อความ: binary → protocol → InputBackend, ping → pong
//!    - ไม่มีข้อความเลย `WS_IDLE_TIMEOUT` → ปิด
//!    - อุปกรณ์ถูกลบ → Close 4001 ทันที
//!    - ออกจากโปรแกรม → Close 1001
//! 5. ปิดด้วยเหตุผลใดก็ตาม → ปล่อยปุ่มที่ connection นี้กดค้างไว้ทั้งหมด ([`HeldButtons`] Drop)

use super::ServerCtx;
use crate::config::{
    WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON, WS_CLOSE_SEND_TIMEOUT, WS_CLOSE_UNPAIRED,
    WS_CLOSE_UNPAIRED_REASON, WS_IDLE_TIMEOUT, WS_MAX_MESSAGE_BYTES,
};
use crate::input::{InputBackend, MouseButton};
use crate::protocol::{self, ClientMsg};
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
pub struct WsQuery {
    #[serde(default)]
    t: String,
}

/// `GET /ws?t=<token>`
pub async fn handler(
    State(ctx): State<ServerCtx>,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = ctx.state.try_acquire_ws() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many connections").into_response();
    };
    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            session(socket, ctx, q.t).await;
            drop(slot);
        })
}

/// ปุ่มที่ connection นี้กดค้างไว้ — ปล่อยทั้งหมดเมื่อ drop (รวมถึงกรณี panic / task ถูกยกเลิก)
pub struct HeldButtons {
    input: Arc<dyn InputBackend>,
    held: [bool; 3],
}

impl HeldButtons {
    pub fn new(input: Arc<dyn InputBackend>) -> Self {
        Self {
            input,
            held: [false; 3],
        }
    }

    pub fn button(&mut self, b: MouseButton, down: bool) {
        self.input.button(b, down);
        self.held[b.index()] = down;
    }
}

impl Drop for HeldButtons {
    fn drop(&mut self) {
        for b in MouseButton::ALL {
            if self.held[b.index()] {
                self.input.button(b, false);
            }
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

async fn close_unpaired(socket: &mut WebSocket) {
    close_with(socket, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
}

async fn session(mut socket: WebSocket, ctx: ServerCtx, token: String) {
    // subscribe ก่อนตรวจ token เพื่อไม่พลาดการลบที่เกิดระหว่างนั้น
    let mut devices = ctx.state.subscribe_devices();
    devices.mark_unchanged();
    let mut shutdown = ctx.state.subscribe_shutdown();
    if *shutdown.borrow_and_update() {
        close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
        return;
    }

    let Some(device_id) = ctx.state.device_by_token(&token) else {
        close_unpaired(&mut socket).await;
        return;
    };
    drop(token);

    let hello = protocol::hello_json(ctx.state.pc_name());
    if socket.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    ctx.state.touch_last_seen(&device_id);
    let _online = ctx.state.go_online(&device_id);
    let mut held = HeldButtons::new(Arc::clone(&ctx.input));

    loop {
        tokio::select! {
            received = tokio::time::timeout(WS_IDLE_TIMEOUT, socket.recv()) => {
                let msg = match received {
                    Err(_idle) => break,
                    Ok(None | Some(Err(_))) => break,
                    Ok(Some(Ok(msg))) => msg,
                };
                match msg {
                    Message::Binary(bytes) => {
                        let Some(cmd) = protocol::parse(&bytes) else { continue };
                        if dispatch(cmd, &ctx.input, &mut held)
                            && socket.send(Message::Binary(protocol::PONG.to_vec().into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    // text / ws-ping / ws-pong: ignore (axum ตอบ ws-ping ให้เอง) แต่นับเป็น activity
                    _ => {}
                }
            }
            changed = devices.changed() => {
                if changed.is_err() || !ctx.state.device_exists(&device_id) {
                    close_unpaired(&mut socket).await;
                    break;
                }
            }
            _ = shutdown.changed() => {
                // ออกจากโปรแกรม: บอกลาด้วย 1001 (มือถือจะลองต่อใหม่เองเมื่อ PC กลับมา)
                close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
                break;
            }
        }
    }
    // `held` drop → ปล่อยปุ่มที่ค้าง, `_online` drop → ออฟไลน์
}

/// ส่งคำสั่งไป backend — คืน `true` ถ้าต้องตอบ pong
fn dispatch(cmd: ClientMsg, input: &Arc<dyn InputBackend>, held: &mut HeldButtons) -> bool {
    match cmd {
        ClientMsg::Move { dx, dy } => input.move_rel(dx, dy),
        ClientMsg::Button { button, down } => held.button(button, down),
        ClientMsg::Click { button } => input.click(button),
        ClientMsg::Scroll { dx, dy } => input.scroll(dx, dy),
        ClientMsg::Ping => return true,
    }
    false
}
