//! WebSocket `/audio?d=<device_id>` — ส่งเสียง PC ไปมือถือ (แยกจาก `/ws` กัน head-of-line blocking)
//!
//! ลำดับ:
//! 1. จองช่อง audio (สูงสุด 4 เครื่อง) + งบ connection ที่ยังไม่ยืนยัน — เต็ม → 503 ก่อน upgrade
//! 2. upgrade → challenge/auth (channel `audio`) ไม่ผ่าน → 4001, PC ปิดการส่งเสียง → 4003
//! 3. เริ่มฟัง (hub เริ่ม capture ถ้ายังไม่ทำงาน) ส่ง format ล่าสุด (ถ้ามี) — ทุกข้อความเข้ารหัส
//! 4. วน: ส่ง format/frame จาก broadcast, ตอบ ping, idle 20 วินาที → ปิด
//!    - ตามไม่ทัน (`Lagged`) → ข้าม frame เก่า แล้วส่ง format ซ้ำกันพลาด
//!    - ส่งไม่ออกภายใน `AUDIO_SEND_TIMEOUT` (client ไม่อ่าน) → ปิด
//!    - อุปกรณ์ถูกลบ → 4001, ปิดการส่งเสียง → 4003, ออกจากโปรแกรม → 1001

use super::secure::{self, Incoming, SecureSocket, UnauthSlot};
use super::ws::{WsQuery, acquire_unauth, close_with};
use super::{ConnPermit, ServerCtx};
use crate::audio::Packet;
use crate::config::{
    AUDIO_SEND_TIMEOUT, WS_CLOSE_AUDIO_DISABLED, WS_CLOSE_AUDIO_DISABLED_REASON,
    WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON, WS_CLOSE_UNPAIRED, WS_CLOSE_UNPAIRED_REASON,
    WS_IDLE_TIMEOUT, WS_MAX_MESSAGE_BYTES,
};
use crate::crypto::Channel;
use crate::protocol::{self, ClientMsg};
use axum::Extension;
use axum::extract::ws::{WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;
use tokio::sync::broadcast::error::RecvError;

/// เพดาน buffer ขาออกต่อ connection (frame ละ ~4 KB) — กัน RAM โตเมื่อ client ไม่อ่าน
const MAX_WRITE_BUFFER: usize = 64 * 1024;

/// `GET /audio?d=<device_id>`
pub async fn handler(
    State(ctx): State<ServerCtx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    permit: Option<Extension<ConnPermit>>,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot) = ctx.state.try_acquire_audio() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many listeners").into_response();
    };
    let unauth = match acquire_unauth(&ctx, peer) {
        Ok(u) => u,
        Err(res) => return res,
    };
    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .write_buffer_size(MAX_WRITE_BUFFER / 4)
        .max_write_buffer_size(MAX_WRITE_BUFFER)
        .on_upgrade(move |socket| async move {
            session(socket, ctx, q.d, unauth).await;
            drop(slot);
            drop(permit);
        })
}

async fn send_packet(sock: &mut SecureSocket, packet: Packet) -> bool {
    match packet {
        Packet::Frame(b) => sock.send_bin(&b).await,
        Packet::Format(f) => sock.send_json(f.as_ref()).await,
    }
}

async fn session(mut socket: WebSocket, ctx: ServerCtx, device_id: String, unauth: UnauthSlot) {
    let mut devices = ctx.state.subscribe_devices();
    devices.mark_unchanged();
    let mut version = ctx.state.subscribe_version();
    let mut shutdown = ctx.state.subscribe_shutdown();
    if *shutdown.borrow_and_update() {
        close_with(&mut socket, WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
        return;
    }
    let Some(sock) = secure::handshake(socket, &ctx, &device_id, Channel::Audio).await else {
        return;
    };
    let mut sock = sock.with_send_timeout(AUDIO_SEND_TIMEOUT);
    drop(unauth);
    version.mark_unchanged();
    if !ctx.state.settings().allow_audio {
        sock.close(WS_CLOSE_AUDIO_DISABLED, WS_CLOSE_AUDIO_DISABLED_REASON)
            .await;
        return;
    }

    let mut listener = ctx.audio.listen();
    let _listening = ctx.state.go_listening(&device_id);
    // ข้อความแรกที่เข้ารหัส (พิสูจน์ว่า PC รู้ K) — ยังไม่มี format ก็ส่ง ready
    let first = match ctx.audio.current_format() {
        Some(f) => f.to_string(),
        None => r#"{"type":"ready"}"#.to_string(),
    };
    if !sock.send_json(&first).await {
        return;
    }

    loop {
        tokio::select! {
            packet = listener.rx.recv() => {
                let packet = match packet {
                    Ok(p) => p,
                    Err(RecvError::Lagged(_)) => {
                        // ตามไม่ทัน: frame เก่าถูกข้ามไปแล้ว — ส่ง format ซ้ำเผื่อพลาดไป
                        match ctx.audio.current_format() {
                            Some(f) => Packet::Format(f),
                            None => continue,
                        }
                    }
                    Err(RecvError::Closed) => break,
                };
                if !send_packet(&mut sock, packet).await {
                    break;
                }
            }
            received = tokio::time::timeout(WS_IDLE_TIMEOUT, sock.recv()) => {
                let msg = match received {
                    Err(_) => break,
                    Ok(m) => m,
                };
                match msg {
                    Incoming::Closed => break,
                    Incoming::Tampered => {
                        sock.close_decrypt().await;
                        break;
                    }
                    Incoming::Bin(bytes) => {
                        if protocol::parse(&bytes) == Some(ClientMsg::Ping)
                            && !sock.send_bin(&protocol::PONG).await
                        {
                            break;
                        }
                    }
                    Incoming::Json(_) | Incoming::Other => {}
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
            _ = version.changed() => {
                if !ctx.state.settings().allow_audio {
                    sock.close(WS_CLOSE_AUDIO_DISABLED, WS_CLOSE_AUDIO_DISABLED_REASON).await;
                    break;
                }
            }
            _ = shutdown.changed() => {
                sock.close(WS_CLOSE_GOING_AWAY, WS_CLOSE_GOING_AWAY_REASON).await;
                break;
            }
        }
    }
    // `listener` drop → hub นับผู้ฟังลด (หยุด capture หลัง grace), `_listening` drop → GUI เลิกแสดงลำโพง
}
