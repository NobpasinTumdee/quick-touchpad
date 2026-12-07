//! Integration test: เปิด server จริงบน port ว่าง + mock backend ที่บันทึก event
//!
//! ครอบคลุม: จับคู่ผ่าน HTTP → WS → move/click/scroll/button/ping,
//! token ผิด → 4001, ลบอุปกรณ์ระหว่างเชื่อมต่อ → 4001, หลุดขณะกดปุ่มค้าง → ปล่อยปุ่ม

use futures_util::{SinkExt, StreamExt};
use quick_touchpad::input::{InputBackend, MouseButton};
use quick_touchpad::protocol::{self, ClientMsg};
use quick_touchpad::server::{self, ServerCtx};
use quick_touchpad::state::AppState;
use quick_touchpad::store::{Data, Loaded};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    Move(i32, i32),
    Button(MouseButton, bool),
    Click(MouseButton),
    Scroll(i32, i32),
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
}

struct Server {
    addr: SocketAddr,
    state: Arc<AppState>,
    mock: Arc<Mock>,
}

async fn start() -> Server {
    let state = AppState::new(
        Loaded {
            data: Data::default(),
            backup: None,
        },
        None,
        "TEST-PC".into(),
    );
    let mock = Arc::new(Mock::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = ServerCtx::new(Arc::clone(&state), mock.clone());
    tokio::spawn(server::serve(listener, ctx));
    Server { addr, state, mock }
}

/// HTTP/1.1 แบบง่าย (ไม่ต้องพึ่ง client library) → (status, body)
async fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text[9..12].parse().unwrap();
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

async fn pair(srv: &Server) -> (String, String) {
    let pin = srv.state.snapshot().pin;
    let (status, body) = http(
        srv.addr,
        "POST",
        "/api/pair",
        &format!(r#"{{"pin":"{pin}"}}"#),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["pc_name"], "TEST-PC");
    (
        v["token"].as_str().unwrap().to_string(),
        v["device_id"].as_str().unwrap().to_string(),
    )
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(addr: SocketAddr, token: &str) -> Ws {
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws?t={token}"))
        .await
        .unwrap();
    ws
}

async fn next(ws: &mut Ws) -> Option<Message> {
    tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timeout waiting for message")
        .and_then(Result::ok)
}

async fn expect_hello(ws: &mut Ws) {
    let Some(Message::Text(t)) = next(ws).await else {
        panic!("expected hello")
    };
    let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
    assert_eq!(v["type"], "hello");
    assert_eq!(v["protocol"], 1);
    assert_eq!(v["pc_name"], "TEST-PC");
}

async fn send(ws: &mut Ws, msg: ClientMsg) {
    ws.send(Message::Binary(protocol::encode(&msg).into()))
        .await
        .unwrap();
}

async fn expect_close_4001(ws: &mut Ws) {
    loop {
        match next(ws).await {
            Some(Message::Close(Some(frame))) => {
                assert_eq!(frame.code, CloseCode::from(4001));
                assert_eq!(frame.reason.as_str(), "unpaired");
                return;
            }
            Some(Message::Close(None)) | None => panic!("closed without 4001"),
            Some(_) => continue,
        }
    }
}

#[tokio::test]
async fn info_endpoint() {
    let srv = start().await;
    let (status, body) = http(srv.addr, "GET", "/api/info", "").await;
    assert_eq!(status, 200);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["name"], "TEST-PC");
    assert_eq!(v["protocol"], 1);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    let (status, _) = http(srv.addr, "GET", "/", "").await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn pair_connect_and_control() {
    let srv = start().await;
    let old_pin = srv.state.snapshot().pin;
    let (token, device_id) = pair(&srv).await;
    assert_ne!(srv.state.snapshot().pin, old_pin, "PIN ต้องเปลี่ยนหลังจับคู่");
    assert_eq!(srv.state.snapshot().devices[0].name, "iPhone");

    let mut ws = connect(srv.addr, &token).await;
    expect_hello(&mut ws).await;
    assert!(
        srv.state
            .snapshot()
            .devices
            .iter()
            .any(|d| d.id == device_id && d.online)
    );

    send(&mut ws, ClientMsg::Move { dx: 5, dy: -3 }).await;
    send(
        &mut ws,
        ClientMsg::Click {
            button: MouseButton::Left,
        },
    )
    .await;
    send(&mut ws, ClientMsg::Scroll { dx: 0, dy: -120 }).await;
    send(
        &mut ws,
        ClientMsg::Button {
            button: MouseButton::Right,
            down: true,
        },
    )
    .await;
    send(
        &mut ws,
        ClientMsg::Button {
            button: MouseButton::Right,
            down: false,
        },
    )
    .await;
    // ข้อความที่ไม่รู้จัก / สั้นเกิน ต้องถูก ignore โดยไม่ตัดการเชื่อมต่อ
    ws.send(Message::Binary(vec![0x7F, 1, 2].into()))
        .await
        .unwrap();
    ws.send(Message::Binary(vec![0x01].into())).await.unwrap();
    ws.send(Message::Text("hi".into())).await.unwrap();
    send(&mut ws, ClientMsg::Move { dx: 30000, dy: 0 }).await; // clamp
    send(&mut ws, ClientMsg::Ping).await;
    assert_eq!(
        next(&mut ws).await,
        Some(Message::Binary(vec![0x0A].into()))
    );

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
    ws.close(None).await.unwrap();
}

#[tokio::test]
async fn wrong_token_gets_4001() {
    let srv = start().await;
    let mut ws = connect(srv.addr, &"0".repeat(64)).await;
    expect_close_4001(&mut ws).await;
    let mut ws = connect(srv.addr, "").await;
    expect_close_4001(&mut ws).await;
}

#[tokio::test]
async fn removing_device_closes_with_4001() {
    let srv = start().await;
    let (token, device_id) = pair(&srv).await;
    let mut ws = connect(srv.addr, &token).await;
    expect_hello(&mut ws).await;

    let started = std::time::Instant::now();
    srv.state.remove_device(&device_id);
    expect_close_4001(&mut ws).await;
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "ต้องปิดภายใน 1 วินาที"
    );

    // token เดิมใช้ไม่ได้อีก
    let mut ws = connect(srv.addr, &token).await;
    expect_close_4001(&mut ws).await;
}

#[tokio::test]
async fn disconnect_releases_held_buttons() {
    let srv = start().await;
    let (token, _) = pair(&srv).await;
    let mut ws = connect(srv.addr, &token).await;
    expect_hello(&mut ws).await;
    send(
        &mut ws,
        ClientMsg::Button {
            button: MouseButton::Left,
            down: true,
        },
    )
    .await;
    send(
        &mut ws,
        ClientMsg::Button {
            button: MouseButton::Middle,
            down: true,
        },
    )
    .await;
    send(&mut ws, ClientMsg::Ping).await;
    assert_eq!(
        next(&mut ws).await,
        Some(Message::Binary(vec![0x0A].into()))
    );
    // ตัดการเชื่อมต่อแบบไม่บอกลา (drop TCP)
    drop(ws);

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
    // และอุปกรณ์กลับเป็นออฟไลน์
    for _ in 0..100 {
        if !srv.state.snapshot().devices[0].online {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("device still online");
}

#[tokio::test]
async fn pair_errors() {
    let srv = start().await;
    let (status, body) = http(srv.addr, "POST", "/api/pair", "not json").await;
    assert_eq!((status, body.as_str()), (400, r#"{"error":"bad_request"}"#));
    let (status, _) = http(srv.addr, "POST", "/api/pair", r#"{"pin":"12"}"#).await;
    assert_eq!(status, 400);
    let big = format!(r#"{{"pin":"{}"}}"#, "1".repeat(2000));
    let (status, _) = http(srv.addr, "POST", "/api/pair", &big).await;
    assert_eq!(status, 413, "body เกิน 1 KB");

    let pin = srv.state.snapshot().pin;
    let wrong = if pin == "0000" { "0001" } else { "0000" };
    let body = format!(r#"{{"pin":"{wrong}"}}"#);
    let started = std::time::Instant::now();
    let (status, resp) = http(srv.addr, "POST", "/api/pair", &body).await;
    assert!(
        started.elapsed() >= Duration::from_millis(750),
        "ต้องหน่วงเวลาเมื่อ PIN ผิด"
    );
    assert_eq!(status, 401);
    let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(v["error"], "wrong_pin");
    assert_eq!(v["attempts_left"], 4);

    // ผิดอีก 4 ครั้ง (ยิงพร้อมกัน) → ล็อก
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let (addr, body) = (srv.addr, body.clone());
        tasks.push(tokio::spawn(async move {
            http(addr, "POST", "/api/pair", &body).await.0
        }));
    }
    let mut codes = Vec::new();
    for t in tasks {
        codes.push(t.await.unwrap());
    }
    codes.sort();
    assert_eq!(codes, [401, 401, 401, 423]);
    // ล็อกแล้ว PIN ถูกก็ไม่ผ่าน
    let (status, resp) = http(
        srv.addr,
        "POST",
        "/api/pair",
        &format!(r#"{{"pin":"{pin}"}}"#),
    )
    .await;
    assert_eq!((status, resp.as_str()), (423, r#"{"error":"locked"}"#));
    // สร้าง PIN ใหม่ → ปลดล็อก
    srv.state.regenerate_pin();
    pair(&srv).await;
}

#[tokio::test]
async fn connection_limit() {
    let srv = start().await;
    let (token, _) = pair(&srv).await;
    let mut conns = Vec::new();
    for _ in 0..8 {
        let mut ws = connect(srv.addr, &token).await;
        expect_hello(&mut ws).await;
        conns.push(ws);
    }
    let res = tokio_tungstenite::connect_async(format!("ws://{}/ws?t={token}", srv.addr)).await;
    assert!(res.is_err(), "connection ที่ 9 ต้องถูกปฏิเสธ");
    drop(conns);
}
