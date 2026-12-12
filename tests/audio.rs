//! Integration test ของ `/audio` ด้วย `AudioSource` ปลอม (คลื่น sine 48 kHz)

mod common;

use common::*;
use futures_util::StreamExt;
use quick_touchpad::audio::{AudioHub, AudioSink, AudioSource, CaptureCtl};
use quick_touchpad::crypto::Channel;
use quick_touchpad::input::{InputBackend, MouseButton};
use quick_touchpad::protocol::ClientMsg;
use quick_touchpad::server::ServerCtx;
use quick_touchpad::state::AppState;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    phone: Phone,
}

async fn start() -> Srv {
    let state = new_state();
    let sine = Arc::new(Sine::default());
    let hub = AudioHub::with_grace(sine.clone(), GRACE);
    let mock = Arc::new(Mock::default());
    let ctx = ServerCtx::new(Arc::clone(&state), mock.clone())
        .with_allow_local(true)
        .with_audio(hub.clone());
    let addr = serve_ctx(ctx).await;
    let phone = pair(addr, &state).await;
    Srv {
        addr,
        state,
        hub,
        sine,
        mock,
        phone,
    }
}

/// เชื่อม `/audio` แล้วรับข้อความแรก (format หรือ ready — พิสูจน์ว่า PC รู้ K)
async fn listen(srv: &Srv) -> Ws {
    let mut ws = connect_channel(srv.addr, &srv.phone, Channel::Audio).await;
    let Plain::Json(v) = ws.recv().await else {
        panic!("ข้อความแรกต้องเป็น JSON")
    };
    assert!(v["type"] == "format" || v["type"] == "ready", "{v}");
    ws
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
async fn format_then_encrypted_frames() {
    let srv = start().await;
    let mut ws = connect_channel(srv.addr, &srv.phone, Channel::Audio).await;
    let mut format = None;
    while format.is_none() {
        match ws.recv().await {
            Plain::Json(v) if v["type"] == "format" => format = Some(v),
            Plain::Json(v) if v["type"] == "ready" => {}
            other => panic!("ต้องได้ format ก่อน frame: {other:?}"),
        }
    }
    let v = format.unwrap();
    assert_eq!(v["sample_rate"], 48_000);
    assert_eq!(v["channels"], 2);
    assert_eq!(v["codec"], "s16le");
    assert_eq!(v["frame_ms"], 20);

    let mut last_seq = None;
    for _ in 0..5 {
        let Plain::Bin(b) = ws.recv().await else {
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
    ws.send(ClientMsg::Ping).await;
    let mut pong = false;
    for _ in 0..20 {
        if ws.recv().await == Plain::Bin(vec![0x0A]) {
            pong = true;
            break;
        }
    }
    assert!(pong);
    // ข้อความที่ถูกแก้ → 4002
    let mut boxed = ws.cipher.seal(&[0x00, 0x09]).unwrap();
    boxed[0] ^= 1;
    futures_util::SinkExt::send(
        &mut ws.raw,
        tokio_tungstenite::tungstenite::Message::Binary(boxed.into()),
    )
    .await
    .unwrap();
    let code = loop {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.raw.next())
            .await
            .unwrap();
        if let Some(Ok(tokio_tungstenite::tungstenite::Message::Close(f))) = msg {
            break f.map(|f| u16::from(f.code));
        }
    };
    assert_eq!(code, Some(4002));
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

    let a = listen(&srv).await;
    let b = listen(&srv).await;
    assert!(
        wait_until(
            || srv.sine.starts.load(Ordering::SeqCst) == 1,
            Duration::from_secs(1)
        )
        .await
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        srv.sine.starts.load(Ordering::SeqCst),
        1,
        "ผู้ฟังคนที่สองใช้ capture เดิม"
    );

    drop(a);
    tokio::time::sleep(GRACE * 2).await;
    assert!(srv.hub.is_capturing(), "ยังมีผู้ฟังอีกคน");
    let left = Instant::now();
    drop(b);
    assert!(wait_until(|| srv.hub.listener_count() == 0, Duration::from_secs(2)).await);
    assert!(wait_until(|| !srv.hub.is_running(), Duration::from_secs(3)).await);
    assert!(
        left.elapsed() >= GRACE - Duration::from_millis(50),
        "{:?}",
        left.elapsed()
    );
    assert_eq!(srv.sine.stops.load(Ordering::SeqCst), 1);
    assert!(!srv.state.snapshot().devices[0].listening_audio);

    let _c = listen(&srv).await;
    assert!(
        wait_until(
            || srv.sine.starts.load(Ordering::SeqCst) == 2,
            Duration::from_secs(1)
        )
        .await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_disabled_gives_4003_and_cuts_open_sockets() {
    let srv = start().await;
    let mut ws = listen(&srv).await;
    srv.state.update_settings(|s| s.allow_audio = false);
    assert_eq!(ws.close_code().await, Some(4003));
    // ต่อใหม่ตอนปิดอยู่ → 4003 หลังยืนยันตัวตน
    let mut ws = connect_channel(srv.addr, &srv.phone, Channel::Audio).await;
    assert_eq!(ws.close_code().await, Some(4003));
    srv.state.update_settings(|s| s.allow_audio = true);
    // device ไม่รู้จัก → 4001
    let mut raw = connect_raw(srv.addr, "/audio?d=00000000").await.unwrap();
    assert_eq!(close_code(&mut raw).await, Some(4001));
    // ลบอุปกรณ์ระหว่างฟัง → 4001
    let mut ws = listen(&srv).await;
    srv.state.remove_device(&srv.phone.device_id);
    assert_eq!(ws.close_code().await, Some(4001));
}

#[tokio::test(flavor = "multi_thread")]
async fn listener_limit() {
    let srv = start().await;
    let mut conns = Vec::new();
    for _ in 0..4 {
        conns.push(listen(&srv).await);
    }
    let res = connect_raw(srv.addr, &format!("/audio?d={}", srv.phone.device_id)).await;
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
    let stalled = listen(&srv).await;
    let mem_before = private_bytes();

    // ระหว่างนั้นมือถืออีกเครื่องใช้เมาส์ผ่าน /ws และฟังเสียงตามปกติ
    let mut input = connect(srv.addr, &srv.phone).await;
    let mut listener = listen(&srv).await;

    let started = Instant::now();
    let mut worst_pong = Duration::ZERO;
    let mut frames = 0;
    while started.elapsed() < Duration::from_millis(2500) {
        input.send(ClientMsg::Move { dx: 1, dy: 0 }).await;
        worst_pong = worst_pong.max(input.ping_pong().await);
        // ผู้ฟังปกติยังได้ frame (ถอดรหัสทุกอัน — counter ต้องต่อเนื่อง)
        while let Ok(Some(Ok(m))) =
            tokio::time::timeout(Duration::from_millis(1), listener.raw.next()).await
        {
            if let tokio_tungstenite::tungstenite::Message::Binary(b) = m {
                let p = listener
                    .cipher
                    .open(&b)
                    .expect("frame must decrypt in order");
                if p[0] == 0x00 {
                    frames += 1;
                }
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
    drop(stalled);
    drop(listener);
    assert!(wait_until(|| srv.hub.listener_count() == 0, Duration::from_secs(5)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_closes_with_1001() {
    let srv = start().await;
    let mut a = listen(&srv).await;
    let mut w = connect(srv.addr, &srv.phone).await;
    srv.state.begin_shutdown();
    assert_eq!(a.close_code().await, Some(1001));
    assert_eq!(w.close_code().await, Some(1001));
}
