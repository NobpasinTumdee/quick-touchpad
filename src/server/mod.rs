//! HTTP + WebSocket server (axum บน tokio `current_thread` ใน background thread)
//!
//! - server ไม่รู้จัก egui: อัปเดตสถานะผ่าน [`AppState`] เท่านั้น
//! - bind ไม่ได้ → ตั้ง [`ServerStatus::PortInUse`] / [`ServerStatus::Failed`] ห้าม crash
//! - task ที่ panic (handler / session) ไม่พาทั้งโปรแกรมล้ม (`panic = "unwind"`)

pub mod audio;
pub mod http;
pub mod local;
pub mod ws;

use crate::audio::{AudioHub, default_source};
use crate::control::AppCommand;
use crate::input::InputBackend;
use crate::input::worker::InputQueue;
use crate::state::{AppState, ServerStatus};
use crate::{netinfo, pairing};
use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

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
        }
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

/// สร้าง router พร้อม middleware กรอง IP
pub fn router(ctx: ServerCtx) -> Router {
    Router::new()
        .route("/", get(http::index))
        .route("/index.html", get(http::index))
        .route("/app.js", get(http::app_js))
        .route("/style.css", get(http::style_css))
        .route("/icon.png", get(http::icon_png))
        .route("/manifest.webmanifest", get(http::manifest))
        .route("/api/info", get(http::info))
        .route(
            "/api/pair",
            post(http::pair).layer(DefaultBodyLimit::max(crate::config::MAX_PAIR_BODY_BYTES)),
        )
        .route("/ws", get(ws::handler))
        .route("/audio", get(self::audio::handler))
        .route("/audio.js", get(http::audio_js))
        .route("/kbd-core.js", get(http::kbd_core_js))
        .merge(local_router(&ctx))
        .layer(middleware::from_fn_with_state(ctx.clone(), ip_filter))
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
        .route_layer(middleware::from_fn_with_state(
            ctx.clone(),
            local::guard_secret,
        ));
    open.merge(secured).layer(limit)
}

/// อัปเดตรายการ IP ทุก 5 วินาที — เฉพาะตอนมีหน้าต่างเปิดอยู่ (ตอนอยู่ใน tray ไม่ตื่นเลย)
async fn refresh_net_while_window_open(state: Arc<AppState>) {
    let mut open = state.subscribe_window_open();
    loop {
        if !*open.borrow_and_update() {
            if open.changed().await.is_err() {
                return;
            }
            continue;
        }
        state.set_net(netinfo::list_ipv4());
        tokio::select! {
            _ = tokio::time::sleep(crate::config::NET_REFRESH_INTERVAL) => {}
            changed = open.changed() => if changed.is_err() { return },
        }
    }
}

/// อนุญาตเฉพาะ IP private / loopback / VPN (เว้นแต่ `allow_public_ips`)
async fn ip_filter(
    State(ctx): State<ServerCtx>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if netinfo::is_allowed_source(addr.ip(), ctx.state.allow_public_ips()) {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, "forbidden").into_response()
    }
}

/// รัน server บน listener ที่ bind แล้ว (ใช้ทั้งในโปรแกรมจริงและ integration test)
pub async fn serve(listener: TcpListener, ctx: ServerCtx) -> std::io::Result<()> {
    let app = router(ctx).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app).await
}

/// bind พอร์ต — ถ้าพอร์ตถูกใช้อยู่ ลองใหม่เรื่อยๆ จนครบ `retry_for`
/// (ใช้ตอน relaunch แบบผู้ดูแลระบบ: โปรเซสเดิมอาจยังปล่อยพอร์ตไม่ทัน)
async fn bind_with_retry(port: u16, retry_for: Duration) -> std::io::Result<TcpListener> {
    let started = Instant::now();
    loop {
        match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrInUse
                    && started.elapsed() + BIND_RETRY_INTERVAL < retry_for =>
            {
                tokio::time::sleep(BIND_RETRY_INTERVAL).await;
            }
            other => return other,
        }
    }
}

async fn bind_and_serve(ctx: ServerCtx, retry_for: Duration) {
    let state = Arc::clone(&ctx.state);
    let port = state.port();
    let listener = match bind_with_retry(port, retry_for).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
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
