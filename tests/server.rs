//! Integration test: เปิด server จริงบน port ว่าง + mock backend ที่บันทึก event (protocol v3)
//!
//! ครอบคลุม: ด่าน Host/Origin/local source, header ความปลอดภัย, จับคู่ (QR/PIN, ผิด/ล็อก/หมดอายุ/ปิดรับ),
//! challenge (MAC ผิด / device ไม่รู้จัก / v0.3 → 4001, ไม่ตอบ → ปิด), ข้อความถูกแก้/ส่งซ้ำ/ข้าม → 4002,
//! ลบอุปกรณ์ → 4001, หลุดขณะกดค้าง → ปล่อย, คีย์บอร์ด (ลำดับ/ปิดใช้), หยุดรับคำสั่งชั่วคราว, ขีดจำกัด

mod common;

use common::*;
use futures_util::SinkExt;
use quick_touchpad::crypto::{self, Channel};
use quick_touchpad::input::{InputBackend, MouseButton};
use quick_touchpad::protocol::ClientMsg;
use quick_touchpad::server::ServerCtx;
use quick_touchpad::state::AppState;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    Move(i32, i32),
    Button(MouseButton, bool),
    Click(MouseButton),
    Scroll(i32, i32),
    Text(String),
    Key(u8, bool),
    KeyTap(u8, u8),
}

#[derive(Default)]
struct Mock {
    events: Mutex<Vec<Ev>>,
}

impl Mock {
    fn push(&self, e: Ev) {
        self.events.lock().unwrap().push(e);
    }
    fn events(&self) -> Vec<Ev> {
        self.events.lock().unwrap().clone()
    }
    /// รอจนมี event ครบ `n` ตัว (สูงสุด 3 วินาที)
    async fn wait_for(&self, n: usize) -> Vec<Ev> {
        for _ in 0..300 {
            let ev = self.events();
            if ev.len() >= n {
                return ev;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.events()
    }
}

impl InputBackend for Mock {
    fn move_rel(&self, dx: i32, dy: i32) {
        self.push(Ev::Move(dx, dy));
    }
    fn button(&self, b: MouseButton, down: bool) {
        self.push(Ev::Button(b, down));
    }
    fn click(&self, b: MouseButton) {
        self.push(Ev::Click(b));
    }
    fn scroll(&self, dx: i32, dy: i32) {
        self.push(Ev::Scroll(dx, dy));
    }
    fn text(&self, text: &str) {
        // จำลองการพิมพ์ที่ใช้เวลา (ชุดละ 32 ตัว + พัก) — ข้อความ 512 ไบต์ ≈ 30 ms
        std::thread::sleep(Duration::from_micros(60) * text.len() as u32);
        self.push(Ev::Text(text.to_string()));
    }
    fn key(&self, hid: u8, down: bool) {
        self.push(Ev::Key(hid, down));
    }
    fn key_tap(&self, mods: u8, hid: u8) {
        self.push(Ev::KeyTap(mods, hid));
    }
}

struct Server {
    addr: SocketAddr,
    state: Arc<AppState>,
    mock: Arc<Mock>,
}

async fn start() -> Server {
    let state = new_state();
    let mock = Arc::new(Mock::default());
    let addr = serve(&state, mock.clone()).await;
    Server { addr, state, mock }
}

async fn paired() -> (Server, Phone) {
    let srv = start().await;
    let phone = pair(srv.addr, &srv.state).await;
    (srv, phone)
}

#[tokio::test]
async fn info_endpoint_and_security_headers() {
    let srv = start().await;
    let (status, body) = http(srv.addr, "GET", "/api/info", "").await;
    assert_eq!(status, 200);
    let v = json(&body);
    assert_eq!(v["name"], "TEST-PC");
    assert_eq!(v["protocol"], 3);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    let req = format!(
        "GET / HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        srv.addr
    );
    let (status, all, body) = http_raw(srv.addr, &req).await;
    assert_eq!(status, 200);
    let lower = all.to_ascii_lowercase();
    assert!(
        lower.contains("content-security-policy: default-src 'self'"),
        "{all}"
    );
    assert!(lower.contains("frame-ancestors 'none'"));
    assert!(lower.contains("x-content-type-options: nosniff"));
    assert!(lower.contains("referrer-policy: no-referrer"));
    assert!(!lower.contains("access-control-allow-origin"));
    // ลำดับ script: nacl → qt-crypto → kbd-core → audio → app
    let order: Vec<usize> = [
        "/vendor/nacl-fast.js",
        "/qt-crypto.js",
        "/kbd-core.js",
        "/audio.js",
        "/app.js",
    ]
    .iter()
    .map(|s| body.find(s).unwrap_or_else(|| panic!("{s} missing")))
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    for path in [
        "/vendor/nacl-fast.js",
        "/qt-crypto.js",
        "/app.js",
        "/audio.js",
        "/kbd-core.js",
    ] {
        assert_eq!(http(srv.addr, "GET", path, "").await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn host_allowlist_blocks_dns_rebinding() {
    let srv = start().await;
    let port = srv.addr.port();
    for (host, want) in [
        (format!("127.0.0.1:{port}"), 200),
        (format!("localhost:{port}"), 200),
        (format!("test-pc.local:{port}"), 200),
        (format!("evil.example:{port}"), 403),
        ("127.0.0.1:1".to_string(), 403),
        ("127.0.0.1".to_string(), 403),
    ] {
        let req = format!("GET /api/info HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        assert_eq!(http_raw(srv.addr, &req).await.0, want, "{host}");
    }
    // ไม่มี Host เลย
    let req = "GET /api/info HTTP/1.0\r\n\r\n";
    assert_eq!(http_raw(srv.addr, req).await.0, 403);
}

#[tokio::test]
async fn origin_required_for_post_and_websocket() {
    let srv = start().await;
    let a = srv.addr;
    let body = r#"{"cpk":"AAAA"}"#;
    for origin in ["", "Origin: http://evil.example\r\n", "Origin: null\r\n"] {
        let req = format!(
            "POST /api/pair/start HTTP/1.1\r\nHost: {a}\r\n{origin}Content-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(http_raw(a, &req).await.0, 403, "{origin:?}");
    }
    // WebSocket ไม่มี Origin / Origin อื่น → 403 ก่อน upgrade
    let res = tokio_tungstenite::connect_async(format!("ws://{a}/ws?d=x")).await;
    assert!(res.is_err());
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = format!("ws://{a}/audio?d=x").into_client_request().unwrap();
    req.headers_mut()
        .insert("origin", "http://evil.example".parse().unwrap());
    assert!(tokio_tungstenite::connect_async(req).await.is_err());
}

#[tokio::test]
async fn local_sources_rejected_without_allow_local() {
    let state = new_state();
    let addr = serve_ctx(ServerCtx::new(
        Arc::clone(&state),
        Arc::new(Mock::default()),
    ))
    .await;
    assert_eq!(
        http(addr, "GET", "/api/info", "").await.0,
        200,
        "หน้าเว็บ/info ยังเปิดได้"
    );
    let (status, _) = http(addr, "POST", "/api/pair/start", r#"{"cpk":"x"}"#).await;
    assert_eq!(status, 403);
    assert!(connect_raw(addr, "/ws?d=x").await.is_err());
    assert!(connect_raw(addr, "/audio?d=x").await.is_err());
}

#[tokio::test]
async fn pair_with_qr_and_pin_then_control() {
    let srv = start().await;
    let before = srv.state.snapshot();
    let phone = pair(srv.addr, &srv.state).await;
    let after = srv.state.snapshot();
    assert_ne!(after.pin, before.pin, "PIN ต้องเปลี่ยนหลังจับคู่");
    assert_ne!(after.qr_secret, before.qr_secret, "QR secret ต้องเปลี่ยนด้วย");
    assert_eq!(after.devices[0].name, "iPhone");
    // QR เดิมใช้ซ้ำไม่ได้
    let old = crypto::b64_fixed::<16>(&before.qr_secret).unwrap();
    assert_eq!(
        try_pair(srv.addr, Secret::Qr(&old))
            .await
            .err()
            .map(|e| e.0),
        Some(401)
    );
    // PIN
    let pin = srv.state.snapshot().pin;
    let phone2 = try_pair(srv.addr, Secret::Pin(&pin)).await.unwrap();
    assert_ne!(phone2.device_id, phone.device_id);

    let mut ws = connect(srv.addr, &phone).await;
    assert!(
        srv.state
            .snapshot()
            .devices
            .iter()
            .any(|d| d.id == phone.device_id && d.online)
    );
    ws.send(ClientMsg::Move { dx: 5, dy: -3 }).await;
    ws.send(ClientMsg::Click {
        button: MouseButton::Left,
    })
    .await;
    ws.send(ClientMsg::Scroll { dx: 0, dy: -120 }).await;
    ws.send(ClientMsg::Button {
        button: MouseButton::Right,
        down: true,
    })
    .await;
    ws.send(ClientMsg::Button {
        button: MouseButton::Right,
        down: false,
    })
    .await;
    // ข้อความที่ไม่รู้จัก / สั้นเกิน / JSON ต้องถูก ignore โดยไม่ตัดการเชื่อมต่อ
    ws.send_bytes(&[0x7F, 1, 2]).await;
    ws.send_bytes(&[0x01]).await;
    ws.send_plain(b"\x01{}").await;
    ws.send_plain(b"\x09junk").await;
    ws.send(ClientMsg::Move { dx: 30000, dy: 0 }).await; // clamp
    ws.ping_pong().await;
    let ev = srv.mock.wait_for(6).await;
    assert_eq!(
        ev,
        [
            Ev::Move(5, -3),
            Ev::Click(MouseButton::Left),
            Ev::Scroll(0, -120),
            Ev::Button(MouseButton::Right, true),
            Ev::Button(MouseButton::Right, false),
            Ev::Move(2000, 0),
        ]
    );
    ws.raw.close(None).await.unwrap();
}

#[tokio::test]
async fn pairing_closed_while_window_closed() {
    let srv = start().await;
    srv.state.set_window_open(false);
    let qr = crypto::b64_fixed::<16>(&srv.state.snapshot().qr_secret).unwrap();
    let (status, body) = try_pair(srv.addr, Secret::Qr(&qr)).await.err().unwrap();
    assert_eq!(
        (status, body.as_str()),
        (423, r#"{"error":"pairing_closed"}"#)
    );
    srv.state.set_window_open(true);
    try_pair(srv.addr, Secret::Qr(&qr)).await.unwrap();
}

#[tokio::test]
async fn bad_auth_gets_4001() {
    let (srv, phone) = paired().await;
    // MAC ผิด (กุญแจผิด)
    let mut raw = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    let sn = read_challenge(&mut raw).await;
    raw.send(auth_msg(&[9; 32], Channel::Ws, &sn, &[1; 16]))
        .await
        .unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
    // MAC ของ channel อื่น (audio) ใช้กับ /ws ไม่ได้
    let mut raw = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    let sn = read_challenge(&mut raw).await;
    raw.send(auth_msg(&phone.key, Channel::Audio, &sn, &[1; 16]))
        .await
        .unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
    // device ไม่รู้จัก → 4001 ทันที (ไม่มี challenge)
    let mut raw = connect_raw(srv.addr, "/ws?d=deadbeef").await.unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
    // มือถือ v0.3 (`?t=<token>`) → 4001 → จับคู่ใหม่
    let mut raw = connect_raw(srv.addr, &format!("/ws?t={}", "ab".repeat(32)))
        .await
        .unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
    // คำตอบรูปแบบผิด → ปิดเฉยๆ (ไม่ใช่ 4001 — ไม่ทำให้มือถือลบการจับคู่)
    let mut raw = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    read_challenge(&mut raw).await;
    raw.send(Message::Text("{\"type\":\"auth\"}".into()))
        .await
        .unwrap();
    assert_ne!(close_code(&mut raw).await, Some(4001));
    // ยังใช้งานได้ปกติ
    connect(srv.addr, &phone).await.ping_pong().await;
}

#[tokio::test]
async fn silent_client_is_dropped_after_auth_timeout() {
    let (srv, phone) = paired().await;
    let mut raw = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    read_challenge(&mut raw).await;
    let started = std::time::Instant::now();
    assert_ne!(close_code(&mut raw).await, Some(4001));
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(4) && took < Duration::from_secs(7),
        "{took:?}"
    );
}

#[tokio::test]
async fn tampered_replayed_or_skipped_messages_get_4002() {
    let (srv, phone) = paired().await;
    // แก้ 1 ไบต์
    let mut ws = connect(srv.addr, &phone).await;
    let mut boxed = ws.cipher.seal(&[0x00, 0x09]).unwrap();
    let last = boxed.len() - 1;
    boxed[last] ^= 1;
    ws.raw.send(Message::Binary(boxed.into())).await.unwrap();
    assert_eq!(ws.close_code().await, Some(4002));
    // ส่งซ้ำ (replay)
    let mut ws = connect(srv.addr, &phone).await;
    let boxed = ws.cipher.seal(&[0x00, 0x09]).unwrap();
    ws.raw
        .send(Message::Binary(boxed.clone().into()))
        .await
        .unwrap();
    ws.raw.send(Message::Binary(boxed.into())).await.unwrap();
    assert_eq!(ws.recv().await, Plain::Bin(vec![0x0A]));
    assert_eq!(ws.close_code().await, Some(4002));
    // ข้าม counter (ข้อความหนึ่งหาย/ถูกลบ)
    let mut ws = connect(srv.addr, &phone).await;
    let _lost = ws.cipher.seal(&[0x00, 0x09]).unwrap();
    let boxed = ws.cipher.seal(&[0x00, 0x09]).unwrap();
    ws.raw.send(Message::Binary(boxed.into())).await.unwrap();
    assert_eq!(ws.close_code().await, Some(4002));
    // text frame หลังยืนยันตัวตน
    let mut ws = connect(srv.addr, &phone).await;
    ws.raw.send(Message::Text("hi".into())).await.unwrap();
    assert_eq!(ws.close_code().await, Some(4002));
    assert!(srv.mock.events().is_empty(), "ข้อความที่ถูกแก้ต้องไม่ถึง backend");
}

#[tokio::test]
async fn removing_device_closes_with_4001() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    let started = std::time::Instant::now();
    srv.state.remove_device(&phone.device_id);
    // ข้อความยืนยันแบบเข้ารหัสมาก่อน close 4001 (close code ปลอมได้)
    assert_eq!(
        ws.recv().await,
        Plain::Json(serde_json::json!({"type":"unpaired"}))
    );
    assert_eq!(ws.close_code().await, Some(4001));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "ต้องปิดภายใน 1 วินาที"
    );
    let mut raw = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
}

#[tokio::test]
async fn disconnect_releases_held_buttons() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    ws.send(ClientMsg::Button {
        button: MouseButton::Left,
        down: true,
    })
    .await;
    ws.send(ClientMsg::Button {
        button: MouseButton::Middle,
        down: true,
    })
    .await;
    ws.ping_pong().await;
    drop(ws); // ตัดการเชื่อมต่อแบบไม่บอกลา
    let ev = srv.mock.wait_for(4).await;
    assert_eq!(
        ev[..2],
        [
            Ev::Button(MouseButton::Left, true),
            Ev::Button(MouseButton::Middle, true)
        ]
    );
    let mut released: Vec<_> = ev[2..].to_vec();
    released.sort_by_key(|e| format!("{e:?}"));
    assert_eq!(
        released,
        [
            Ev::Button(MouseButton::Left, false),
            Ev::Button(MouseButton::Middle, false)
        ]
    );
    for _ in 0..100 {
        if !srv.state.snapshot().devices[0].online {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("device still online");
}

#[tokio::test]
async fn pair_errors_and_lockout() {
    let srv = start().await;
    let a = srv.addr;
    let (status, body) = http(a, "POST", "/api/pair/start", "not json").await;
    assert_eq!((status, body.as_str()), (400, r#"{"error":"bad_request"}"#));
    assert_eq!(
        http(a, "POST", "/api/pair/start", r#"{"cpk":"AAAA"}"#)
            .await
            .0,
        400
    );
    // จุด low-order → 400 (ไม่นับเป็นครั้งที่ผิด)
    let zero = crypto::b64(&[0u8; 32]);
    assert_eq!(
        http(
            a,
            "POST",
            "/api/pair/start",
            &format!(r#"{{"cpk":"{zero}"}}"#)
        )
        .await
        .0,
        400
    );
    let big = format!(r#"{{"cpk":"{}"}}"#, "A".repeat(2000));
    assert_eq!(
        http(a, "POST", "/api/pair/start", &big).await.0,
        413,
        "body เกิน 1 KB"
    );
    // pair_id ไม่รู้จัก → 410 (ไม่นับ)
    let proof = crypto::b64(&[0u8; 64]);
    let body = format!(r#"{{"pair_id":"nope","mode":"pin","proof_c":"{proof}"}}"#);
    assert_eq!(http(a, "POST", "/api/pair/finish", &body).await.0, 410);
    let bad_mode = format!(r#"{{"pair_id":"nope","mode":"x","proof_c":"{proof}"}}"#);
    assert_eq!(http(a, "POST", "/api/pair/finish", &bad_mode).await.0, 400);

    let pin = srv.state.snapshot().pin;
    let wrong = if pin == "0000" { "0001" } else { "0000" };
    let started = std::time::Instant::now();
    let (status, resp) = try_pair(a, Secret::Pin(wrong)).await.err().unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(750),
        "ต้องหน่วงเวลาเมื่อผิด"
    );
    assert_eq!(status, 401);
    let v = json(&resp);
    assert_eq!(v["error"], "wrong_secret");
    assert_eq!(v["attempts_left"], 4);
    // ผิดอีก 4 ครั้ง (ยิงพร้อมกัน) → ล็อก
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let w = wrong.to_string();
        tasks.push(tokio::spawn(async move {
            try_pair(a, Secret::Pin(&w)).await.err().unwrap().0
        }));
    }
    let mut codes = Vec::new();
    for t in tasks {
        codes.push(t.await.unwrap());
    }
    codes.sort();
    assert_eq!(codes, [401, 401, 401, 423]);
    // ล็อกแล้ว PIN ถูกก็ไม่ผ่าน (ตั้งแต่ขั้น start)
    let (status, resp) = try_pair(a, Secret::Pin(&pin)).await.err().unwrap();
    assert_eq!((status, resp.as_str()), (423, r#"{"error":"locked"}"#));
    srv.state.regenerate_pin();
    pair(a, &srv.state).await;
}

#[tokio::test]
async fn connection_limit() {
    let (srv, phone) = paired().await;
    let mut conns = Vec::new();
    for _ in 0..8 {
        conns.push(connect(srv.addr, &phone).await);
    }
    assert!(
        connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
            .await
            .is_err()
    );
    drop(conns);
}

#[tokio::test]
async fn unauthenticated_connections_are_budgeted() {
    let (srv, phone) = paired().await;
    // ค้างที่ขั้น challenge 2 อัน (ต่อ IP สูงสุด 2) → อันที่ 3 ถูกปฏิเสธก่อน upgrade
    let mut a = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    let mut b = connect_raw(srv.addr, &format!("/ws?d={}", phone.device_id))
        .await
        .unwrap();
    read_challenge(&mut a).await;
    read_challenge(&mut b).await;
    assert!(
        connect_raw(srv.addr, &format!("/audio?d={}", phone.device_id))
            .await
            .is_err()
    );
    // ยืนยันเสร็จ → คืนงบ
    drop(a);
    tokio::time::sleep(Duration::from_millis(100)).await;
    connect(srv.addr, &phone).await.ping_pong().await;
    drop(b);
}

#[tokio::test]
async fn slow_headers_are_dropped() {
    let srv = start().await;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(srv.addr).await.unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: x").await.unwrap();
    let started = std::time::Instant::now();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(15), s.read_to_end(&mut buf)).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(13), "header ช้าต้องถูกตัด: {took:?}");
}

#[tokio::test]
async fn keyboard_and_mouse_keep_order() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    let click = ClientMsg::Click {
        button: MouseButton::Left,
    };
    ws.send(click.clone()).await;
    ws.send(ClientMsg::Text("สวัสดี ".into())).await;
    ws.send(click.clone()).await;
    ws.send(ClientMsg::Text("😀 hi".into())).await;
    ws.send(ClientMsg::KeyTap { mods: 1, hid: 0x06 }).await;
    ws.send(click).await;
    // UTF-8 เสีย / HID ไม่รู้จัก → ignore ไม่ตัดการเชื่อมต่อ
    ws.send_bytes(&[0x10, 0x02, 0x00, 0xE0, 0xB8]).await;
    ws.send_bytes(&[0x11, 0x00, 0x01]).await;
    ws.ping_pong().await;
    let l = Ev::Click(MouseButton::Left);
    assert_eq!(
        srv.mock.wait_for(6).await,
        [
            l.clone(),
            Ev::Text("สวัสดี ".into()),
            l.clone(),
            Ev::Text("😀 hi".into()),
            Ev::KeyTap(1, 0x06),
            l
        ]
    );
}

async fn expect_state(ws: &mut Ws, keyboard: bool, paused: bool) {
    loop {
        match ws.recv().await {
            Plain::Json(v) if v["type"] == "state" => {
                assert_eq!(
                    (v["keyboard"].as_bool(), v["paused"].as_bool()),
                    (Some(keyboard), Some(paused))
                );
                return;
            }
            Plain::Close(c) => panic!("closed {c:?}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn keyboard_can_be_disabled() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    ws.send(ClientMsg::Key {
        hid: 0xE1,
        down: true,
    })
    .await; // Shift ค้าง
    ws.ping_pong().await;
    srv.state.update_settings(|s| s.allow_keyboard = false);
    expect_state(&mut ws, false, false).await;
    ws.send(ClientMsg::Text("secret".into())).await;
    ws.send(ClientMsg::KeyTap { mods: 0, hid: 0x04 }).await;
    ws.send(ClientMsg::Click {
        button: MouseButton::Left,
    })
    .await;
    ws.ping_pong().await;
    let ev = srv.mock.wait_for(3).await;
    assert_eq!(
        ev,
        [
            Ev::Key(0xE1, true),
            Ev::Key(0xE1, false),
            Ev::Click(MouseButton::Left)
        ]
    );
    // hello ของ connection ใหม่บอกสถานะ
    let mut ws2 = connect_channel(srv.addr, &phone, Channel::Ws).await;
    let Plain::Json(v) = ws2.recv().await else {
        panic!()
    };
    assert_eq!(v["keyboard"], false);
}

#[tokio::test]
async fn pause_drops_input_and_releases_held() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    ws.send(ClientMsg::Button {
        button: MouseButton::Left,
        down: true,
    })
    .await;
    ws.send(ClientMsg::Key {
        hid: 0xE0,
        down: true,
    })
    .await;
    ws.ping_pong().await;
    srv.state.set_paused(true);
    expect_state(&mut ws, true, true).await;
    let ev = srv.mock.wait_for(4).await;
    assert_eq!(
        ev[..2],
        [Ev::Button(MouseButton::Left, true), Ev::Key(0xE0, true)]
    );
    let mut released = ev[2..].to_vec();
    released.sort_by_key(|e| format!("{e:?}"));
    assert_eq!(
        released,
        [Ev::Button(MouseButton::Left, false), Ev::Key(0xE0, false)]
    );
    ws.send(ClientMsg::Move { dx: 1, dy: 1 }).await;
    ws.send(ClientMsg::Text("x".into())).await;
    ws.ping_pong().await; // ping ยังตอบ
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(srv.mock.events().len(), 4, "input ระหว่างหยุดต้องถูกทิ้ง");
    srv.state.set_paused(false);
    expect_state(&mut ws, true, false).await;
    ws.send(ClientMsg::Move { dx: 1, dy: 1 }).await;
    assert_eq!(srv.mock.wait_for(5).await[4], Ev::Move(1, 1));
    // ปล่อยตอนหลุดไม่ซ้ำ (ปล่อยไปแล้ว)
    drop(ws);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(srv.mock.events().len(), 5);
}

#[tokio::test]
async fn disconnect_releases_held_keys() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    ws.send(ClientMsg::Key {
        hid: 0xE2,
        down: true,
    })
    .await; // Alt ค้าง
    ws.send(ClientMsg::KeyTap { mods: 0, hid: 0x2B }).await; // Tab
    ws.send(ClientMsg::Key {
        hid: 0xE0,
        down: true,
    })
    .await; // Ctrl ค้าง
    ws.send(ClientMsg::Key {
        hid: 0xE0,
        down: false,
    })
    .await; // ปล่อย Ctrl เอง
    ws.ping_pong().await;
    drop(ws); // หลุดขณะ Alt ค้าง
    let ev = srv.mock.wait_for(5).await;
    assert_eq!(
        ev,
        [
            Ev::Key(0xE2, true),
            Ev::KeyTap(0, 0x2B),
            Ev::Key(0xE0, true),
            Ev::Key(0xE0, false),
            Ev::Key(0xE2, false)
        ]
    );
}

#[tokio::test]
async fn mouse_still_works_with_long_text_queued() {
    let (srv, phone) = paired().await;
    let mut ws = connect(srv.addr, &phone).await;
    let long = "ก".repeat(170); // 510 ไบต์
    for _ in 0..20 {
        ws.send(ClientMsg::Text(long.clone())).await;
    }
    let worst = ws.ping_pong().await;
    for _ in 0..50 {
        ws.send(ClientMsg::Move { dx: 2, dy: 1 }).await;
    }
    assert!(worst < Duration::from_millis(100), "ping ช้า: {worst:?}");
    let started = std::time::Instant::now();
    loop {
        let ev = srv.mock.events();
        let moved: i32 = ev
            .iter()
            .filter_map(|e| match e {
                Ev::Move(dx, _) => Some(*dx),
                _ => None,
            })
            .sum();
        if moved == 100 {
            let texts = ev.iter().filter(|e| matches!(e, Ev::Text(_))).count();
            assert_eq!(texts, 20, "เมาส์ต้องตามหลังข้อความ (ลำดับเดิม)");
            let moves = ev.iter().filter(|e| matches!(e, Ev::Move(..))).count();
            assert!(moves < 50, "move ที่ค้างในคิวต้องถูกรวม ({moves})");
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "เมาส์ค้าง");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// เวลาจากส่ง move ทาง WebSocket จนถึง backend (ผ่าน input worker) — `--nocapture` เพื่อดูตัวเลข
#[tokio::test(flavor = "multi_thread")]
async fn mouse_latency_through_worker() {
    #[derive(Default)]
    struct Stamp(Mutex<Vec<(i32, std::time::Instant)>>);
    impl InputBackend for Stamp {
        fn move_rel(&self, dx: i32, _: i32) {
            self.0.lock().unwrap().push((dx, std::time::Instant::now()));
        }
        fn button(&self, _: MouseButton, _: bool) {}
        fn click(&self, _: MouseButton) {}
        fn scroll(&self, _: i32, _: i32) {}
        fn text(&self, _: &str) {}
        fn key(&self, _: u8, _: bool) {}
        fn key_tap(&self, _: u8, _: u8) {}
    }
    let state = new_state();
    let stamp = Arc::new(Stamp::default());
    let addr = serve(&state, stamp.clone()).await;
    let phone = pair(addr, &state).await;
    let mut ws = connect(addr, &phone).await;
    // 300 move ห่างกัน 8 ms (~120 Hz) — dx ไม่ซ้ำกันเพื่อจับคู่เวลา
    let mut sent = Vec::new();
    for i in 1..=300 {
        sent.push(std::time::Instant::now());
        ws.send(ClientMsg::Move { dx: i, dy: 0 }).await;
        tokio::time::sleep(Duration::from_millis(8)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let got = stamp.0.lock().unwrap().clone();
    let mut lat: Vec<Duration> = got
        .iter()
        .filter_map(|&(dx, at)| sent.get(dx as usize - 1).map(|s| at - *s))
        .collect();
    lat.sort();
    let p = |q: f64| lat[((lat.len() - 1) as f64 * q) as usize];
    eprintln!(
        "mouse latency ws→backend (encrypted): n={} p50={:?} p99={:?} max={:?}",
        lat.len(),
        p(0.5),
        p(0.99),
        lat[lat.len() - 1]
    );
    assert_eq!(lat.len(), 300, "ไม่ควรรวม move ที่มาห่างกัน 8 ms");
    assert!(p(0.99) < Duration::from_millis(20));
}

/// หน้าต่างปิดระหว่าง start กับ finish → PIN/QR เปลี่ยนทันที (proof_c ที่ถูกดักไปเดา PIN ได้ ต้องใช้ไม่ได้แล้ว)
#[tokio::test]
async fn pairing_closed_mid_flow_rotates_secrets() {
    let state = new_state();
    let addr = serve(&state, Arc::new(Mock::default())).await;
    let pin = state.snapshot().pin;
    let qr = state.snapshot().qr_secret;
    let (kp, pair_id, spk, sn) = pair_start(addr).await.unwrap();
    state.set_window_open(false);
    let t = crypto::transcript(&kp.public, &spk, &sn);
    let proof_c = crypto::proof_client(pin.as_bytes(), &t);
    let (status, body) = http(
        addr,
        "POST",
        "/api/pair/finish",
        &format!(
            r#"{{"pair_id":"{pair_id}","mode":"pin","proof_c":"{}"}}"#,
            crypto::b64(&proof_c)
        ),
    )
    .await;
    assert_eq!(status, 423, "{body}");
    let snap = state.snapshot();
    assert_ne!(snap.pin, pin);
    assert_ne!(snap.qr_secret, qr);
    assert!(snap.devices.is_empty());
}
