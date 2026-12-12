//! Integration test ของ `/audio` ด้วย `AudioSource` ปลอม (คลื่น sine 48 kHz)

use futures_util::{SinkExt, StreamExt};
use quick_touchpad::audio::{AudioHub, AudioSink, AudioSource, CaptureCtl};
use quick_touchpad::input::{InputBackend, MouseButton};
use quick_touchpad::protocol::{self, ClientMsg};
use quick_touchpad::server::{self, ServerCtx};
use quick_touchpad::state::{AppState, PairOutcome};
use quick_touchpad::store::{Data, Loaded};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const GRACE: Duration = Duration::from_millis(400);

/// sine 440 Hz, ส่งทีละ 20 ms ตามเวลาจริง
#[derive(Default)]
struct Sine {
    starts: AtomicUsize,
    stops: AtomicUsize,
}

impl AudioSource for Sine {
    fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        sink.format(48_000);
        let mut t = 0u64;
        let mut buf = Vec::with_capacity(960 * 2);
        let started = Instant::now();
        let mut chunks = 0u32;
        while !ctl.should_stop() {
            buf.clear();
            for _ in 0..960 {
                let v =
                    ((t as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
                buf.push(v);
                buf.push(v);
                t += 1;
            }
            sink.samples(&buf);
            chunks += 1;
            // ตามเวลาจริง (ไม่สะสมความคลาดเคลื่อน)
            let due = started + Duration::from_millis(20) * chunks;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        self.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Default)]
struct Mock {
    moves: Mutex<Vec<(i32, i32)>>,
}
impl InputBackend for Mock {
    fn move_rel(&self, dx: i32, dy: i32) {
        self.moves.lock().unwrap().push((dx, dy));
    }
    fn button(&self, _: MouseButton, _: bool) {}
    fn click(&self, _: MouseButton) {}
    fn scroll(&self, _: i32, _: i32) {}
    fn text(&self, _: &str) {}
    fn key(&self, _: u8, _: bool) {}
    fn key_tap(&self, _: u8, _: u8) {}
}

struct Srv {
    addr: SocketAddr,
    state: Arc<AppState>,
    hub: AudioHub,
    sine: Arc<Sine>,
    mock: Arc<Mock>,
    token: String,
}

async fn start() -> Srv {
    let state = AppState::new(
        Loaded {
            data: Data::default(),
            backup: None,
        },
        None,
        "TEST-PC".into(),
    );
    let pin = state.snapshot().pin;
    let PairOutcome::Paired { token, .. } = state.try_pair(&pin, "Android") else {
        panic!("pair")
    };
    let sine = Arc::new(Sine::default());
    let hub = AudioHub::with_grace(sine.clone(), GRACE);
    let mock = Arc::new(Mock::default());
    let ctx = ServerCtx::new(Arc::clone(&state), mock.clone()).with_audio(hub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, ctx));
    Srv {
        addr,
        state,
        hub,
        sine,
        mock,
        token,
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(addr: SocketAddr, path: &str, token: &str) -> Ws {
    tokio_tungstenite::connect_async(format!("ws://{addr}{path}?t={token}"))
        .await
        .unwrap()
        .0
}

async fn next(ws: &mut Ws) -> Option<Message> {
    tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timeout")
        .and_then(Result::ok)
}

async fn expect_close(ws: &mut Ws, code: u16) {
    loop {
        match next(ws).await {
            Some(Message::Close(Some(f))) => {
                assert_eq!(f.code, CloseCode::from(code));
                return;
            }
            Some(Message::Close(None)) | None => panic!("closed without {code}"),
            Some(_) => continue,
        }
    }
}

async fn wait_until(mut f: impl FnMut() -> bool, max: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < max {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f()
}

#[tokio::test(flavor = "multi_thread")]
async fn format_first_then_frames() {
    let srv = start().await;
    let mut ws = connect(srv.addr, "/audio", &srv.token).await;
    let Some(Message::Text(t)) = next(&mut ws).await else {
        panic!("ข้อความแรกต้องเป็น format")
    };
    let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
    assert_eq!(v["type"], "format");
    assert_eq!(v["sample_rate"], 48_000);
    assert_eq!(v["channels"], 2);
    assert_eq!(v["codec"], "s16le");
    assert_eq!(v["frame_ms"], 20);

    let mut last_seq = None;
    for _ in 0..5 {
        let Some(Message::Binary(b)) = next(&mut ws).await else {
            panic!("expected frame")
        };
        assert_eq!(b.len(), 4 + 960 * 2 * 2);
        let seq = u32::from_le_bytes(b[..4].try_into().unwrap());
        if let Some(prev) = last_seq {
            assert!(seq > prev);
        }
        last_seq = Some(seq);
    }
    assert!(srv.state.snapshot().devices[0].listening_audio);
    // ping → pong
    ws.send(Message::Binary(protocol::encode(&ClientMsg::Ping).into()))
        .await
        .unwrap();
    let mut pong = false;
    for _ in 0..20 {
        if next(&mut ws).await == Some(Message::Binary(vec![0x0A].into())) {
            pong = true;
            break;
        }
    }
    assert!(pong);
}

#[tokio::test(flavor = "multi_thread")]
async fn capture_runs_only_while_listening() {
    let srv = start().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        srv.sine.starts.load(Ordering::SeqCst),
        0,
        "ไม่มีผู้ฟัง → ไม่ capture"
    );
    assert!(!srv.hub.is_running());

    let mut a = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut a).await, Some(Message::Text(_))));
    let mut b = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut b).await, Some(Message::Text(_))));
    assert_eq!(
        srv.sine.starts.load(Ordering::SeqCst),
        1,
        "ผู้ฟังคนที่สองใช้ capture เดิม"
    );

    a.close(None).await.unwrap();
    drop(a);
    tokio::time::sleep(GRACE * 2).await;
    assert!(srv.hub.is_capturing(), "ยังมีผู้ฟังอีกคน");
    // จับเวลาก่อนปิด: ผู้ฟังออกจริง (เริ่มนับ grace) หลังจุดนี้เสมอ — ไม่ขึ้นกับว่าเทสต์ poll ช้าแค่ไหนตอนเครื่องโหลดหนัก
    let left = Instant::now();
    b.close(None).await.unwrap();
    drop(b);
    // ผู้ฟังคนสุดท้ายออก → ยังทำงานในช่วง grace แล้วหยุด
    assert!(wait_until(|| srv.hub.listener_count() == 0, Duration::from_secs(2)).await);
    assert!(wait_until(|| !srv.hub.is_running(), Duration::from_secs(3)).await);
    assert!(
        left.elapsed() >= GRACE - Duration::from_millis(50),
        "{:?}",
        left.elapsed()
    );
    assert_eq!(srv.sine.stops.load(Ordering::SeqCst), 1);
    assert!(!srv.state.snapshot().devices[0].listening_audio);

    // กลับมาฟังใหม่ → เริ่ม capture ใหม่
    let mut c = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut c).await, Some(Message::Text(_))));
    assert_eq!(srv.sine.starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_disabled_gives_4003_and_cuts_open_sockets() {
    let srv = start().await;
    let mut ws = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut ws).await, Some(Message::Text(_))));
    srv.state.update_settings(|s| s.allow_audio = false);
    expect_close(&mut ws, 4003).await;
    // ต่อใหม่ตอนปิดอยู่ → 4003 ทันที
    let mut ws = connect(srv.addr, "/audio", &srv.token).await;
    expect_close(&mut ws, 4003).await;
    // token ผิด → 4001
    srv.state.update_settings(|s| s.allow_audio = true);
    let mut ws = connect(srv.addr, "/audio", &"0".repeat(64)).await;
    expect_close(&mut ws, 4001).await;
    // ลบอุปกรณ์ระหว่างฟัง → 4001
    let mut ws = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut ws).await, Some(Message::Text(_))));
    let id = srv.state.snapshot().devices[0].id.clone();
    srv.state.remove_device(&id);
    expect_close(&mut ws, 4001).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn listener_limit() {
    let srv = start().await;
    let mut conns = Vec::new();
    for _ in 0..4 {
        let mut ws = connect(srv.addr, "/audio", &srv.token).await;
        assert!(matches!(next(&mut ws).await, Some(Message::Text(_))));
        conns.push(ws);
    }
    let res =
        tokio_tungstenite::connect_async(format!("ws://{}/audio?t={}", srv.addr, srv.token)).await;
    assert!(res.is_err(), "เครื่องที่ 5 ต้องถูกปฏิเสธ");
}

/// process memory (private bytes) ของโปรเซสเทสต์ — ใช้ดูว่า server ไม่สะสม buffer
fn private_bytes() -> Option<usize> {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[allow(non_snake_case)]
        struct Counters {
            cb: u32,
            PageFaultCount: u32,
            PeakWorkingSetSize: usize,
            WorkingSetSize: usize,
            QuotaPeakPagedPoolUsage: usize,
            QuotaPagedPoolUsage: usize,
            QuotaPeakNonPagedPoolUsage: usize,
            QuotaNonPagedPoolUsage: usize,
            PagefileUsage: usize,
            PeakPagefileUsage: usize,
            PrivateUsage: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32;
            fn GetCurrentProcess() -> isize;
        }
        // SAFETY: struct ขนาดตรงกับ PROCESS_MEMORY_COUNTERS_EX
        unsafe {
            let mut c: Counters = std::mem::zeroed();
            c.cb = std::mem::size_of::<Counters>() as u32;
            (K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0)
                .then_some(c.PrivateUsage)
        }
    }
    #[cfg(not(windows))]
    None
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_listener_does_not_grow_memory_or_block_input() {
    let srv = start().await;
    // ผู้ฟังที่ไม่อ่านข้อมูลเลย
    let mut stalled = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut stalled).await, Some(Message::Text(_))));
    let mem_before = private_bytes();

    // ระหว่างนั้นมือถืออีกเครื่องใช้เมาส์ผ่าน /ws และฟังเสียงตามปกติ
    let mut input = connect(srv.addr, "/ws", &srv.token).await;
    assert!(matches!(next(&mut input).await, Some(Message::Text(_)))); // hello
    let mut listener = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut listener).await, Some(Message::Text(_))));

    let started = Instant::now();
    let mut worst_pong = Duration::ZERO;
    let mut frames = 0;
    while started.elapsed() < Duration::from_millis(2500) {
        input
            .send(Message::Binary(
                protocol::encode(&ClientMsg::Move { dx: 1, dy: 0 }).into(),
            ))
            .await
            .unwrap();
        let t = Instant::now();
        input
            .send(Message::Binary(protocol::encode(&ClientMsg::Ping).into()))
            .await
            .unwrap();
        assert_eq!(
            next(&mut input).await,
            Some(Message::Binary(vec![0x0A].into()))
        );
        worst_pong = worst_pong.max(t.elapsed());
        // ผู้ฟังปกติยังได้ frame
        while let Ok(Some(Ok(m))) =
            tokio::time::timeout(Duration::from_millis(1), listener.next()).await
        {
            if matches!(m, Message::Binary(_)) {
                frames += 1;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        worst_pong < Duration::from_millis(250),
        "input ช้า: {worst_pong:?}"
    );
    assert!(frames >= 80, "ผู้ฟังปกติต้องได้เสียงต่อเนื่อง (ได้ {frames} frame)");
    assert!(srv.mock.moves.lock().unwrap().len() >= 20);
    if let (Some(a), Some(b)) = (mem_before, private_bytes()) {
        let grown = b.saturating_sub(a);
        assert!(grown < 16 << 20, "RAM โต {} KB", grown / 1024);
    }
    // ผู้ฟังที่ค้างกลับมาอ่านได้ (หรือถูกตัดไปแล้ว) — ไม่ทำให้อะไรค้าง
    drop(stalled);
    drop(listener);
    assert!(wait_until(|| srv.hub.listener_count() == 0, Duration::from_secs(5)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_closes_with_1001() {
    let srv = start().await;
    let mut a = connect(srv.addr, "/audio", &srv.token).await;
    assert!(matches!(next(&mut a).await, Some(Message::Text(_))));
    let mut w = connect(srv.addr, "/ws", &srv.token).await;
    assert!(matches!(next(&mut w).await, Some(Message::Text(_))));
    srv.state.begin_shutdown();
    expect_close(&mut a, 1001).await;
    expect_close(&mut w, 1001).await;
}
