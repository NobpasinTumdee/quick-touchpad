//! Integration test ของ local control API (`/local/*`)
//!
//! เรียก router ตรงๆ ด้วย `tower::ServiceExt::oneshot` (ไม่เปิดพอร์ตจริง) จึงกำหนด IP ต้นทางเองได้
//! ผ่าน extension `ConnectInfo` — ทดสอบกรณี "ไม่ใช่ loopback" ได้โดยไม่ต้องใช้ network จริง

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use quick_touchpad::control::{AppCommand, Snapshot};
use quick_touchpad::input::{InputBackend, MouseButton};
use quick_touchpad::server::{self, ServerCtx};
use quick_touchpad::state::AppState;
use quick_touchpad::store::{Data, Loaded};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const SECRET: &str = "test-secret-0123456789";

struct Nop;
impl InputBackend for Nop {
    fn move_rel(&self, _: i32, _: i32) {}
    fn button(&self, _: MouseButton, _: bool) {}
    fn click(&self, _: MouseButton) {}
    fn scroll(&self, _: i32, _: i32) {}
    fn text(&self, _: &str) {}
    fn key(&self, _: u8, _: bool) {}
    fn key_tap(&self, _: u8, _: u8) {}
}

struct Fixture {
    app: axum::Router,
    state: Arc<AppState>,
    commands: Arc<Mutex<Vec<AppCommand>>>,
}

/// จับคู่ 1 เครื่องผ่าน AppState (ขั้นตอนเดียวกับมือถือ)
fn pair_device(state: &AppState) {
    use quick_touchpad::crypto::{self, KeyPair};
    use quick_touchpad::pairing::PairMode;
    use quick_touchpad::state::{PairFinishOutcome, PairStartOutcome};
    state.set_window_open(true);
    let kp = KeyPair::random().unwrap();
    let PairStartOutcome::Started(st) = state.pair_start(&kp.public) else {
        panic!("start")
    };
    let t = crypto::transcript(&kp.public, &st.spk, &st.sn);
    let pin = state.snapshot().pin;
    let proof = crypto::proof_client(pin.as_bytes(), &t);
    assert!(matches!(
        state.pair_finish(&st.pair_id, PairMode::Pin, &proof, "Android"),
        PairFinishOutcome::Paired { .. }
    ));
}

fn fixture() -> Fixture {
    let state = AppState::new(
        Loaded {
            data: Data::default(),
            backup: None,
        },
        None,
        "TEST-PC".into(),
    );
    let commands = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&commands);
    let ctx = ServerCtx::new(Arc::clone(&state), Arc::new(Nop))
        .with_secret(SECRET)
        .with_commands(move |c| sink.lock().unwrap().push(c));
    Fixture {
        app: server::router(ctx),
        state,
        commands,
    }
}

struct Req<'a> {
    method: &'a str,
    path: &'a str,
    from: &'a str,
    secret: Option<&'a str>,
    origin: Option<&'a str>,
    body: &'a str,
}

impl<'a> Req<'a> {
    fn new(method: &'a str, path: &'a str) -> Self {
        Self {
            method,
            path,
            from: "127.0.0.1:50000",
            secret: Some(SECRET),
            origin: None,
            body: "",
        }
    }
}

async fn call(app: &axum::Router, r: Req<'_>) -> (StatusCode, axum::http::HeaderMap, String) {
    // router ที่ไม่ผ่าน serve() มีพอร์ต 0 → Host ต้องเป็น :0
    let mut b = Request::builder()
        .method(r.method)
        .uri(r.path)
        .header("Host", "127.0.0.1:0");
    if let Some(s) = r.secret {
        b = b.header("X-QT-Secret", s);
    }
    if let Some(o) = r.origin {
        b = b.header("Origin", o);
    }
    let mut req = b.body(Body::from(r.body.to_string())).unwrap();
    let addr: SocketAddr = r.from.parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).to_string())
}

fn no_cors(h: &axum::http::HeaderMap) {
    assert!(
        !h.keys().any(|k| k.as_str().starts_with("access-control-")),
        "ห้ามมี CORS header: {h:?}"
    );
}

#[tokio::test]
async fn rejects_missing_secret_origin_and_remote() {
    let f = fixture();
    let paths = [
        ("GET", "/local/state"),
        ("POST", "/local/new-pin"),
        ("POST", "/local/quit"),
        ("POST", "/local/restart-elevated"),
        ("POST", "/local/settings"),
        ("POST", "/local/remove-device"),
        ("POST", "/local/preferred-ip"),
        ("POST", "/local/dismiss-notice"),
    ];
    let pin = f.state.snapshot().pin;
    for (method, path) in paths {
        // ไม่มี secret
        let mut r = Req::new(method, path);
        r.secret = None;
        let (status, h, _) = call(&f.app, r).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path} ไม่มี secret");
        no_cors(&h);
        // secret ผิด
        let mut r = Req::new(method, path);
        r.secret = Some("wrong");
        assert_eq!(call(&f.app, r).await.0, StatusCode::UNAUTHORIZED);
        // มี Origin (เว็บในเบราว์เซอร์) แม้ secret ถูก
        let mut r = Req::new(method, path);
        r.origin = Some("http://127.0.0.1:47888");
        assert_eq!(
            call(&f.app, r).await.0,
            StatusCode::FORBIDDEN,
            "{path} Origin"
        );
        // มาจาก LAN (ไม่ใช่ loopback) แม้ secret ถูก
        let mut r = Req::new(method, path);
        r.from = "192.168.1.50:40000";
        assert_eq!(call(&f.app, r).await.0, StatusCode::FORBIDDEN, "{path} LAN");
    }
    // /local/show: ไม่ต้องมี secret แต่ยังต้องเป็น loopback และไม่มี Origin
    let mut r = Req::new("POST", "/local/show");
    r.origin = Some("http://example.com");
    assert_eq!(call(&f.app, r).await.0, StatusCode::FORBIDDEN);
    let mut r = Req::new("POST", "/local/show");
    r.from = "10.0.0.2:1";
    assert_eq!(call(&f.app, r).await.0, StatusCode::FORBIDDEN);
    // สาธารณะ → โดน ip_filter ก่อน
    let mut r = Req::new("POST", "/local/show");
    r.from = "8.8.8.8:1";
    assert_eq!(call(&f.app, r).await.0, StatusCode::FORBIDDEN);

    // ไม่มีอะไรเกิดขึ้นจริงเลย
    assert!(f.commands.lock().unwrap().is_empty());
    assert_eq!(f.state.snapshot().pin, pin);
}

#[tokio::test]
async fn show_needs_no_secret_and_answers_marker_header() {
    let f = fixture();
    let mut r = Req::new("POST", "/local/show");
    r.secret = None;
    let (status, h, _) = call(&f.app, r).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.get("x-quick-touchpad").unwrap(), "1");
    no_cors(&h);
    assert_eq!(*f.commands.lock().unwrap(), [AppCommand::ShowWindow]);
}

#[tokio::test]
async fn actions_change_state_and_send_commands() {
    let f = fixture();
    let pin = f.state.snapshot().pin;
    assert_eq!(
        call(&f.app, Req::new("POST", "/local/new-pin")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_ne!(f.state.snapshot().pin, pin);

    let mut r = Req::new("POST", "/local/settings");
    r.body = r#"{"allow_audio":false,"run_as_admin":true}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    let s = f.state.settings();
    assert!(!s.allow_audio && s.run_as_admin);

    let mut r = Req::new("POST", "/local/preferred-ip");
    r.body = r#"{"ip":"10.1.2.3"}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    assert_eq!(f.state.preferred_ip().as_deref(), Some("10.1.2.3"));

    let mut r = Req::new("POST", "/local/settings");
    r.body = "not json";
    assert_eq!(call(&f.app, r).await.0, StatusCode::BAD_REQUEST);

    // จับคู่ 1 เครื่องแล้วลบผ่าน API
    pair_device(&f.state);
    let id = f.state.snapshot().devices[0].id.clone();
    let body = format!(r#"{{"id":"{id}"}}"#);
    let mut r = Req::new("POST", "/local/remove-device");
    r.body = &body;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    assert!(f.state.snapshot().devices.is_empty());

    assert_eq!(
        call(&f.app, Req::new("POST", "/local/restart-elevated"))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        call(&f.app, Req::new("POST", "/local/quit")).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        *f.commands.lock().unwrap(),
        [AppCommand::RestartElevated, AppCommand::Quit]
    );

    // /local/action: หยุดชั่วคราว (state โดยตรง) / คำสั่งของ main thread / ข้ามเวอร์ชัน
    let mut r = Req::new("POST", "/local/action");
    r.body = r#"{"SetPaused":true}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    assert!(f.state.snapshot().paused);
    let mut r = Req::new("POST", "/local/action");
    r.body = r#"{"Command":{"SetAutostart":true}}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    let mut r = Req::new("POST", "/local/action");
    r.body = r#"{"Command":"CheckUpdate"}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    assert_eq!(
        f.commands.lock().unwrap()[2..],
        [AppCommand::SetAutostart(true), AppCommand::CheckUpdate]
    );
    f.state.update_view(|u| u.available = Some("9.0.0".into()));
    let mut r = Req::new("POST", "/local/action");
    r.body = r#""SkipUpdate""#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::NO_CONTENT);
    assert_eq!(f.state.snapshot().update.available, None);
    assert_eq!(f.state.skipped_version().as_deref(), Some("9.0.0"));
    let mut r = Req::new("POST", "/local/action");
    r.body = r#"{"Bogus":1}"#;
    assert_eq!(call(&f.app, r).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn state_long_poll() {
    let f = fixture();
    // since=0 → ตอบทันที
    let started = Instant::now();
    let (status, h, body) = call(&f.app, Req::new("GET", "/local/state?since=0")).await;
    assert_eq!(status, StatusCode::OK);
    no_cors(&h);
    assert!(started.elapsed() < Duration::from_millis(500));
    let snap: Snapshot = serde_json::from_str(&body).unwrap();
    assert_eq!(snap.pc_name, "TEST-PC");
    assert_eq!(snap.app_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(snap.pin, f.state.snapshot().pin);
    assert!(snap.version >= 1);

    // since=ปัจจุบัน → รอ จนกว่ามีการเปลี่ยน
    let path = format!("/local/state?since={}", snap.version);
    let app = f.app.clone();
    let waiter = tokio::spawn(async move {
        let started = Instant::now();
        let r = call(&app, Req::new("GET", &path)).await;
        (r, started.elapsed())
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiter.is_finished(), "ต้องรอ (long-poll)");
    f.state.regenerate_pin();
    let ((status, _, body), waited) = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("ต้องตอบทันทีเมื่อ state เปลี่ยน")
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(waited >= Duration::from_millis(250));
    let snap2: Snapshot = serde_json::from_str(&body).unwrap();
    assert!(snap2.version > snap.version);
    assert_eq!(snap2.pin, f.state.snapshot().pin);
    assert_ne!(snap2.pin, snap.pin);
}

#[tokio::test(start_paused = true)]
async fn state_long_poll_times_out_after_25s() {
    let f = fixture();
    let v = f.state.version();
    let path = format!("/local/state?since={v}");
    let started = tokio::time::Instant::now();
    let (status, _, body) = call(&f.app, Req::new("GET", &path)).await;
    assert_eq!(status, StatusCode::OK);
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(25) && waited < Duration::from_secs(26),
        "{waited:?}"
    );
    let snap: Snapshot = serde_json::from_str(&body).unwrap();
    assert_eq!(snap.version, v);
}

/// เปิด server จริงบน 127.0.0.1 (พอร์ตสุ่ม) แล้วใช้ `LocalClient` (ureq) คุย
async fn real_server() -> (u16, Arc<AppState>, Arc<Mutex<Vec<AppCommand>>>) {
    let state = AppState::new(
        Loaded {
            data: Data::default(),
            backup: None,
        },
        None,
        "TEST-PC".into(),
    );
    let commands = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&commands);
    let ctx = ServerCtx::new(Arc::clone(&state), Arc::new(Nop))
        .with_secret(SECRET)
        .with_commands(move |c| sink.lock().unwrap().push(c));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(server::serve(listener, ctx));
    (port, state, commands)
}

#[tokio::test(flavor = "multi_thread")]
async fn client_roundtrip_over_tcp() {
    use quick_touchpad::client::{self, ClientError, LocalClient};
    use quick_touchpad::control::SettingsPatch;

    let (port, state, commands) = real_server().await;
    let c = LocalClient::new(port, SECRET.into());
    let st = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        let snap = c.state(0).unwrap();
        assert_eq!(snap.pin, st.snapshot().pin);
        c.new_pin().unwrap();
        let snap2 = c.state(snap.version).unwrap();
        assert!(snap2.version > snap.version);
        assert_ne!(snap2.pin, snap.pin);
        c.set_settings(SettingsPatch {
            allow_audio: Some(false),
            ..Default::default()
        })
        .unwrap();
        assert!(!st.settings().allow_audio);
        c.quit().unwrap();

        // secret ผิด → 401
        let bad = LocalClient::new(port, "nope".into());
        assert!(matches!(bad.new_pin(), Err(ClientError::Status(401))));
        // exe ซ้ำ → /local/show ได้ header ยืนยัน
        assert!(client::request_show(port));
    })
    .await
    .unwrap();
    assert_eq!(
        *commands.lock().unwrap(),
        [AppCommand::Quit, AppCommand::ShowWindow]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn request_show_to_foreign_server_is_false() {
    // โปรแกรมอื่นที่ใช้พอร์ตเดียวกัน: ตอบ HTTP แต่ไม่มี header ยืนยัน
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        }
    });
    let shown = tokio::task::spawn_blocking(move || quick_touchpad::client::request_show(port))
        .await
        .unwrap();
    assert!(!shown);
    // ไม่มีใครฟังพอร์ตเลย
    let free = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let shown = tokio::task::spawn_blocking(move || quick_touchpad::client::request_show(free))
        .await
        .unwrap();
    assert!(!shown);
}
