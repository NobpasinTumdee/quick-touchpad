//! WebSocket `/audio?t=<token>` — ส่งเสียง PC ไปมือถือ (แยกจาก `/ws` กัน head-of-line blocking)
//!
//! ลำดับ:
//! 1. จองช่อง audio (สูงสุด 4 เครื่อง, เต็ม → 503 ก่อน upgrade)
//! 2. upgrade → token ผิด → 4001, PC ปิดการส่งเสียง → 4003
//! 3. เริ่มฟัง (hub เริ่ม capture ถ้ายังไม่ทำงาน) ส่ง format ล่าสุด (ถ้ามี)
//! 4. วน: ส่ง format/frame จาก broadcast, ตอบ ping, idle 20 วินาที → ปิด
//!    - ตามไม่ทัน (`Lagged`) → ข้าม frame เก่า แล้วส่ง format ซ้ำกันพลาด
//!    - ส่งไม่ออกภายใน `AUDIO_SEND_TIMEOUT` (client ไม่อ่าน) → ปิด
//!    - อุปกรณ์ถูกลบ → 4001, ปิดการส่งเสียง → 4003, ออกจากโปรแกรม → 1001

use super::ServerCtx;
use super::ws::close_with;
use crate::audio::Packet;
use crate::config::{
    AUDIO_SEND_TIMEOUT, WS_CLOSE_AUDIO_DISABLED, WS_CLOSE_AUDIO_DISABLED_REASON,
    WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON,
    WS_IDLE_TIMEOUT, WS_MAX_MESSAGE_BYTES,
};
use crate::protocol::{self, ClientMsg};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

/// เพดาน buffer ขาออกต่อ connection (frame ละ ~4 KB) — กัน RAM โตเมื่อ client ไม่อ่าน
const MAX_WRITE_BUFFER: usize = 64 * 1024;

#[derive(Deserialize)]
pub struct AudioQuery {
    #[serde(default)]
    t: String,
}

/// `GET /audio?t=<token>`
pub async fn handler(
    State(ctx): State<ServerCtx>,
    Query(q): Query<AudioQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = ctx.state.try_acquire_audio() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many listeners").into_response();
    };
    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .write_buffer_size(MAX_WRITE_BUFFER / 4)
        .max_write_buffer_size(MAX_WRITE_BUFFER)
        .on_upgrade(move |socket| async move {
            session(socket, ctx, q.t).await;
            drop(slot);
        })
}

async fn send(socket: &mut WebSocket, msg: Message) -> bool {
    matches!(
        tokio::time::timeout(AUDIO_SEND_TIMEOUT, socket.send(msg)).await,
        Ok(Ok(()))
    )
}

async fn session(mut socket: WebSocket, ctx: ServerCtx, token: String) {
    let mut devices = ctx.state.subscribe_devices();
    devices.mark_unchanged();
    let mut version = ctx.state.subscribe_version();
    version.mark_unchanged();
    let mut shutdown = ctx.state.subscribe_shutdown();
    if *shutdown.borrow_and_update() {
        close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
        return;
    }
    let Some(device_id) = ctx.state.device_by_token(&token) else {
        close_with(&mut socket, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
        return;
    };
    drop(token);
    if !ctx.state.settings().allow_audio {
        close_with(
            &mut socket,
            WS_CLOSE_AUDIO_DISABLED,
            WS_CLOSE_AUDIO_DISABLED_REASON,
        )
        .await;
        return;
    }

    let mut listener = ctx.audio.listen();
    let _listening = ctx.state.go_listening(&device_id);
    if let Some(f) = ctx.audio.current_format()
        && !send(&mut socket, Message::Text(f.to_string().into())).await
    {
        return;
    }

    loop {
        tokio::select! {
            packet = listener.rx.recv() => {
                let msg = match packet {
                    Ok(Packet::Frame(b)) => Message::Binary(b),
                    Ok(Packet::Format(f)) => Message::Text(f.to_string().into()),
                    Err(RecvError::Lagged(_)) => {
                        // ตามไม่ทัน: frame เก่าถูกข้ามไปแล้ว — ส่ง format ซ้ำเผื่อพลาดไป
                        match ctx.audio.current_format() {
                            Some(f) => Message::Text(f.to_string().into()),
                            None => continue,
                        }
                    }
                    Err(RecvError::Closed) => break,
                };
                if !send(&mut socket, msg).await {
                    break;
                }
            }
            received = tokio::time::timeout(WS_IDLE_TIMEOUT, socket.recv()) => {
                let msg = match received {
                    Err(_) | Ok(None | Some(Err(_))) => break,
                    Ok(Some(Ok(msg))) => msg,
                };
                match msg {
                    Message::Binary(bytes) => {
                        if protocol::parse(&bytes) == Some(ClientMsg::Ping)
                            && !send(&mut socket, Message::Binary(protocol::PONG.to_vec().into())).await
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            changed = devices.changed() => {
                if changed.is_err() || !ctx.state.device_exists(&device_id) {
                    close_with(&mut socket, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON).await;
                    break;
                }
            }
            _ = version.changed() => {
                if !ctx.state.settings().allow_audio {
                    close_with(&mut socket, WS_CLOSE_AUDIO_DISABLED, WS_CLOSE_AUDIO_DISABLED_REASON).await;
                    break;
                }
            }
            _ = shutdown.changed() => {
                close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
                break;
            }
        }
    }
    // `listener` drop → hub นับผู้ฟังลด (หยุด capture หลัง grace), `_listening` drop → GUI เลิกแสดงลำโพง
}
