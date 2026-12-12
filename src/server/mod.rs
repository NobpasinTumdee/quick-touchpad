//! HTTP + WebSocket server (axum บน tokio `current_thread` ใน background thread)
//!
//! - server ไม่รู้จัก egui: อัปเดตสถานะผ่าน [`AppState`] เท่านั้น
//! - bind ไม่ได้ → ตั้ง [`ServerStatus::PortInUse`] / [`ServerStatus::Failed`] ห้าม crash
//! - task ที่ panic (handler / session) ไม่พาทั้งโปรแกรมล้ม (`panic = "unwind"`)

pub mod audio;
pub mod guard;
pub mod http;
pub mod local;
pub mod secure;
pub mod ws;

use crate::audio::{AudioHub, default_source};
use crate::config::{HTTP_HEADER_TIMEOUT, HTTP_MAX_CONNECTIONS, HTTP_REQUEST_TIMEOUT};
use crate::control::AppCommand;
use crate::input::InputBackend;
use crate::input::worker::InputQueue;
use crate::netinfo::IfaceCache;
use crate::state::{AppState, ServerStatus};
use crate::{netinfo, pairing};
use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceExt;

/// ช่วงห่างระหว่างการลอง bind ซ้ำ
const BIND_RETRY_INTERVAL: Duration = Duration::from_millis(250);

/// ตัวรับคำสั่งที่ต้องทำบน main thread (เปิดหน้าต่าง / relaunch / ออก)
pub type CommandFn = Arc<dyn Fn(AppCommand) + Send + Sync>;

/// ของที่ handler ทุกตัวใช้ร่วมกัน
#[derive(Clone)]
pub struct ServerCtx {
    pub state: Arc<AppState>,
    /// คิวของ input worker (thread เดียว เรียง input ทุก connection ตามลำดับ)
    pub input: InputQueue,
    /// secret ของ local control API (สุ่มใหม่ทุกครั้งที่รัน)
    pub control_secret: Arc<str>,
    pub commands: CommandFn,
    /// ตัวกระจายเสียงของ `/audio`
    pub audio: AudioHub,
    /// พอร์ตที่ฟังอยู่จริง (ตั้งใน [`serve`]) — ใช้ตรวจ `Host`
    pub port: u16,
    /// ยอมให้ `/ws`, `/audio`, การจับคู่ มาจากเครื่องนี้เอง (`--allow-local` / `--dry-run` / เทสต์)
    pub allow_local: bool,
    /// interface ของเครื่อง (cache) — ตรวจ IP ต้นทางและ `Host`
    pub ifaces: Arc<IfaceCache>,
    /// connection ที่ยังไม่ยืนยันตัวตน (S30)
    pub unauth: secure::UnauthBudget,
}

impl ServerCtx {
    /// เริ่ม input worker ของ `input`; secret สุ่มใหม่, คำสั่งถูกทิ้ง (ตั้งเองด้วย [`ServerCtx::with_commands`])
    pub fn new(state: Arc<AppState>, input: Arc<dyn InputBackend>) -> Self {
        Self {
            state,
            input: InputQueue::spawn(input),
            control_secret: pairing::new_token().unwrap_or_default().into(),
            commands: Arc::new(|_| {}),
            audio: AudioHub::new(default_source()),
            port: 0,
            allow_local: false,
            ifaces: Arc::new(IfaceCache::new()),
            unauth: secure::UnauthBudget::default(),
        }
    }

    pub fn with_allow_local(mut self, allow: bool) -> Self {
        self.allow_local = allow;
        self
    }

    pub fn with_audio(mut self, hub: AudioHub) -> Self {
        self.audio = hub;
        self
    }

    pub fn with_commands(mut self, f: impl Fn(AppCommand) + Send + Sync + 'static) -> Self {
        self.commands = Arc::new(f);
        self
    }

    pub fn with_secret(mut self, secret: &str) -> Self {
        self.control_secret = secret.into();
        self
    }
}

/// สร้าง router พร้อมด่านตรวจ ([`guard::check_request`])
pub fn router(ctx: ServerCtx) -> Router {
    let small = || DefaultBodyLimit::max(crate::config::MAX_PAIR_BODY_BYTES);
    Router::new()
        .route("/", get(http::index))
        .route("/index.html", get(http::index))
        .route("/app.js", get(http::app_js))
        .route("/audio.js", get(http::audio_js))
        .route("/kbd-core.js", get(http::kbd_core_js))
        .route("/qt-crypto.js", get(http::qt_crypto_js))
        .route("/vendor/nacl-fast.js", get(http::nacl_js))
        .route("/style.css", get(http::style_css))
        .route("/icon.png", get(http::icon_png))
        .route("/manifest.webmanifest", get(http::manifest))
        .route("/api/info", get(http::info))
        .route("/api/pair/start", post(http::pair_start).layer(small()))
        .route("/api/pair/finish", post(http::pair_finish).layer(small()))
        .route("/ws", get(ws::handler))
        .route("/audio", get(self::audio::handler))
        .merge(local_router(&ctx))
        .layer(middleware::from_fn_with_state(
            ctx.clone(),
            guard::check_request,
        ))
        .with_state(ctx)
}

/// `/local/*` — ดูกติกาใน [`local`]
fn local_router(ctx: &ServerCtx) -> Router<ServerCtx> {
    let limit = DefaultBodyLimit::max(crate::config::MAX_PAIR_BODY_BYTES);
    let open = Router::new()
        .route("/local/show", post(local::show))
        .route_layer(middleware::from_fn_with_state(
            ctx.clone(),
            local::guard_open,
        ));
    let secured = Router::new()
        .route("/local/state", get(local::state))
        .route("/local/new-pin", post(local::new_pin))
        .route("/local/remove-device", post(local::remove_device))
        .route("/local/preferred-ip", post(local::preferred_ip))
        .route("/local/settings", post(local::settings))
        .route("/local/dismiss-notice", post(local::dismiss_notice))
        .route("/local/restart-elevated", post(local::restart_elevated))
        .route("/local/quit", post(local::quit))
        .route("/local/action", post(local::action))
        .route_layer(middleware::from_fn_with_state(
            ctx.clone(),
            local::guard_secret,
        ));
    open.merge(secured).layer(limit)
}

/// อัปเดตรายการ IP ทุก 5 วินาที — เฉพาะตอนมีหน้าต่างเปิดอยู่ (ตอนอยู่ใน tray ไม่ตื่นเลย)
async fn refresh_net_while_window_open(state: Arc<AppState>) {
    let mut open = state.subscribe_window_open();
    // DHCP / ประเภทเครือข่าย / mDNS ช้ากว่า (PowerShell, resolver) → ตอนเปิดหน้าต่าง แล้วทุก 12 รอบ (~1 นาที)
    let mut round: u32 = 0;
    loop {
        if !*open.borrow_and_update() {
            round = 0;
            if open.changed().await.is_err() {
                return;
            }
            continue;
        }
        state.set_net(netinfo::list_ipv4());
        if round.is_multiple_of(12) {
            let st = Arc::clone(&state);
            // blocking pool ของ tokio — ไม่บล็อก server
            tokio::task::spawn_blocking(move || {
                st.set_net_flags(netinfo::probe_adapter_flags());
                let ok = netinfo::probe_mdns(st.pc_name(), &st.net());
                st.set_mdns_ok(ok);
            });
        }
        round = round.wrapping_add(1);
        tokio::select! {
            _ = tokio::time::sleep(crate::config::NET_REFRESH_INTERVAL) => {}
            changed = open.changed() => if changed.is_err() { return },
        }
    }
}

/// หยุดรับคำสั่ง / ปิดคีย์บอร์ด → ทิ้งคำสั่งที่ค้างในคิวและปล่อยทุกปุ่มที่กดอยู่ทันที (S29)
async fn release_on_pause(state: Arc<AppState>, input: InputQueue) {
    let mut version = state.subscribe_version();
    let mut last = (state.paused(), state.settings().allow_keyboard);
    while version.changed().await.is_ok() {
        let now = (state.paused(), state.settings().allow_keyboard);
        if (now.0 && !last.0) || (!now.1 && last.1) {
            input.release_everything();
        }
        last = now;
    }
}

/// ช่อง TCP connection หนึ่งช่อง (S9) — ถูกใส่ใน request extension ให้ WebSocket ถือต่อหลัง upgrade
#[derive(Clone)]
pub struct ConnPermit(#[allow(dead_code)] Arc<OwnedSemaphorePermit>);

/// รัน server บน listener ที่ bind แล้ว (ใช้ทั้งในโปรแกรมจริงและ integration test)
///
/// - TCP connection พร้อมกันไม่เกิน [`HTTP_MAX_CONNECTIONS`] (รวม WebSocket) — เกิน → ปิดทันที
/// - header ต้องมาครบภายใน [`HTTP_HEADER_TIMEOUT`], request ต้องเสร็จภายใน [`HTTP_REQUEST_TIMEOUT`]
/// - ไม่ใช้ keep-alive (หน้าเว็บโหลดไม่กี่ไฟล์ — ไม่คุ้มกับ connection ที่ค้างเปล่าๆ)
pub async fn serve(listener: TcpListener, mut ctx: ServerCtx) -> std::io::Result<()> {
    ctx.port = listener.local_addr()?.port();
    tokio::spawn(release_on_pause(Arc::clone(&ctx.state), ctx.input.clone()));
    let app = router(ctx);
    let slots = Arc::new(Semaphore::new(HTTP_MAX_CONNECTIONS));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                // เช่น handle เต็มชั่วคราว — พักแล้วรับต่อ (ไม่ปิด server)
                eprintln!("[server] accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let _ = stream.set_nodelay(true);
        let permit = ConnPermit(Arc::new(permit));
        let app = app.clone();
        let conn_permit = permit.clone();
        let service =
            hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
                req.extensions_mut().insert(ConnectInfo(peer));
                req.extensions_mut().insert(permit.clone());
                let app = app.clone();
                async move {
                    let res =
                        match tokio::time::timeout(HTTP_REQUEST_TIMEOUT, app.oneshot(req)).await {
                            Ok(Ok(res)) => res,
                            Ok(Err(never)) => match never {},
                            Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
                        };
                    Ok::<_, std::convert::Infallible>(res)
                }
            });
        tokio::spawn(async move {
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HTTP_HEADER_TIMEOUT)
                .keep_alive(false)
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades();
            let _ = conn.await;
            drop(conn_permit);
        });
    }
}

/// bind พอร์ตแบบ exclusive (S24: โปรแกรมอื่นแย่ง bind พอร์ตเดียวกันซ้อนไม่ได้)
fn bind_exclusive(port: u16) -> std::io::Result<TcpListener> {
    let socket = tokio::net::TcpSocket::new_v4()?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt,
        };
        let on: i32 = 1;
        // SAFETY: socket ที่ยังเปิดอยู่ + ตัวชี้ไปค่า i32 ขนาดตามที่บอก
        let rc = unsafe {
            setsockopt(
                socket.as_raw_socket() as usize,
                SOL_SOCKET,
                SO_EXCLUSIVEADDRUSE,
                (&on as *const i32).cast(),
                std::mem::size_of::<i32>() as i32,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    socket.bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
    socket.listen(128)
}

/// bind พอร์ต — ถ้าพอร์ตถูกใช้อยู่ ลองใหม่เรื่อยๆ จนครบ `retry_for`
/// (ใช้ตอน relaunch แบบผู้ดูแลระบบ: โปรเซสเดิมอาจยังปล่อยพอร์ตไม่ทัน)
async fn bind_with_retry(port: u16, retry_for: Duration) -> std::io::Result<TcpListener> {
    let started = Instant::now();
    loop {
        match bind_exclusive(port) {
            Err(e) if is_addr_in_use(&e) && started.elapsed() + BIND_RETRY_INTERVAL < retry_for => {
                tokio::time::sleep(BIND_RETRY_INTERVAL).await;
            }
            other => return other,
        }
    }
}

/// พอร์ตถูกใช้อยู่ (exclusive bind อาจได้ WSAEACCES แทน WSAEADDRINUSE)
fn is_addr_in_use(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AddrInUse || (cfg!(windows) && e.raw_os_error() == Some(10013))
}

async fn bind_and_serve(ctx: ServerCtx, retry_for: Duration) {
    let state = Arc::clone(&ctx.state);
    let port = state.port();
    let listener = match bind_with_retry(port, retry_for).await {
        Ok(l) => l,
        Err(e) if is_addr_in_use(&e) => {
            state.set_status(ServerStatus::PortInUse { port });
            return;
        }
        Err(e) => {
            state.set_status(ServerStatus::Failed(e.to_string()));
            return;
        }
    };
    state.set_status(ServerStatus::Running { port });
    if let Err(e) = serve(listener, ctx).await {
        state.set_status(ServerStatus::Failed(e.to_string()));
    }
}

/// เริ่ม server ใน background thread (tokio `current_thread`) — ไม่ panic ออกมาถึงผู้เรียก
///
/// - `bind_retry`: พอร์ตถูกใช้อยู่ → ลองใหม่ภายในเวลานี้ (`Duration::ZERO` = ไม่ลองใหม่)
///
/// คืน `None` ถ้าสร้าง thread ไม่ได้ (สถานะถูกตั้งเป็น `Failed` แล้ว)
pub fn spawn(ctx: ServerCtx, bind_retry: Duration) -> Option<std::thread::JoinHandle<()>> {
    let state = Arc::clone(&ctx.state);
    let thread_state = Arc::clone(&state);
    let result = std::thread::Builder::new()
        .name("qt-server".into())
        .spawn(move || {
            let state = thread_state;
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    state.set_status(ServerStatus::Failed(e.to_string()));
                    return;
                }
            };
            let run = std::panic::AssertUnwindSafe(|| {
                rt.block_on(async {
                    tokio::spawn(refresh_net_while_window_open(Arc::clone(&state)));
                    bind_and_serve(ctx, bind_retry).await
                })
            });
            if std::panic::catch_unwind(run).is_err() {
                state.set_status(ServerStatus::Failed("server panicked".into()));
            }
        });
    match result {
        Ok(handle) => Some(handle),
        Err(e) => {
            state.set_status(ServerStatus::Failed(e.to_string()));
            None
        }
    }
}
