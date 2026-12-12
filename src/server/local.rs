//! Local control API (`/local/*`) — ใช้ระหว่างโปรเซส Window กับโปรเซส Main เท่านั้น
//!
//! กติกา (ตรวจใน middleware ก่อนถึง handler):
//! - รับเฉพาะ IP ต้นทาง loopback
//! - มี header `Origin` → ปฏิเสธ (กันเว็บในเบราว์เซอร์บน PC ยิงเข้ามาแบบ CSRF)
//! - ต้องมี `X-QT-Secret` ตรงกับ secret ของรอบนี้ (เทียบแบบ constant-time) ยกเว้น `/local/show`
//! - ไม่ส่ง CORS header ใดๆ

use super::ServerCtx;
use crate::control::{
    AppCommand, LONG_POLL_TIMEOUT, LocalAction, PreferredIp, RemoveDevice, SECRET_HEADER,
    SHOW_HEADER, SettingsPatch,
};
use crate::pairing;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::net::{IpAddr, SocketAddr};

/// ตรวจ request ของ `/local/*` (pure — มีเทสต์)
pub fn check(
    source: IpAddr,
    headers: &HeaderMap,
    secret: &str,
    require_secret: bool,
) -> Result<(), StatusCode> {
    let loopback = match source {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v| v.is_loopback()),
    };
    if !loopback || headers.contains_key(header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    if require_secret {
        let given = headers
            .get(SECRET_HEADER)
            .map(HeaderValue::as_bytes)
            .unwrap_or_default();
        if secret.is_empty() || !pairing::ct_eq(given, secret.as_bytes()) {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    Ok(())
}

/// middleware: loopback + ห้ามมี Origin (ใช้กับ `/local/show`)
pub async fn guard_open(
    State(ctx): State<ServerCtx>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    match check(addr.ip(), req.headers(), &ctx.control_secret, false) {
        Ok(()) => next.run(req).await,
        Err(code) => code.into_response(),
    }
}

/// middleware: loopback + ห้ามมี Origin + ต้องมี secret
pub async fn guard_secret(
    State(ctx): State<ServerCtx>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    match check(addr.ip(), req.headers(), &ctx.control_secret, true) {
        Ok(()) => next.run(req).await,
        Err(code) => code.into_response(),
    }
}

fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST.into_response())
}

#[derive(Deserialize)]
pub struct StateQuery {
    #[serde(default)]
    since: u64,
}

/// `GET /local/state?since=<version>` — long-poll สูงสุด 25 วินาที
pub async fn state(State(ctx): State<ServerCtx>, Query(q): Query<StateQuery>) -> Response {
    let mut rx = ctx.state.subscribe_version();
    let current = *rx.borrow_and_update();
    if current <= q.since {
        // รอจนกว่าจะเปลี่ยน หรือหมดเวลา (แล้วตอบ snapshot เดิม — client ถามใหม่ทันที)
        let _ = tokio::time::timeout(LONG_POLL_TIMEOUT, async {
            while *rx.borrow_and_update() <= q.since {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }
    Json(ctx.state.snapshot()).into_response()
}

pub async fn new_pin(State(ctx): State<ServerCtx>) -> StatusCode {
    ctx.state.regenerate_pin();
    StatusCode::NO_CONTENT
}

pub async fn remove_device(State(ctx): State<ServerCtx>, body: Bytes) -> Response {
    match parse::<RemoveDevice>(&body) {
        Ok(req) => {
            ctx.state.remove_device(&req.id);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(r) => r,
    }
}

pub async fn preferred_ip(State(ctx): State<ServerCtx>, body: Bytes) -> Response {
    match parse::<PreferredIp>(&body) {
        Ok(req) => {
            ctx.state.set_preferred_ip(Some(req.ip));
            StatusCode::NO_CONTENT.into_response()
        }
        Err(r) => r,
    }
}

pub async fn settings(State(ctx): State<ServerCtx>, body: Bytes) -> Response {
    match parse::<SettingsPatch>(&body) {
        Ok(patch) => {
            ctx.state.update_settings(|s| patch.apply(s));
            StatusCode::NO_CONTENT.into_response()
        }
        Err(r) => r,
    }
}

/// `POST /local/action`
pub async fn action(State(ctx): State<ServerCtx>, body: Bytes) -> Response {
    match parse::<LocalAction>(&body) {
        Ok(LocalAction::SetPaused(p)) => ctx.state.set_paused(p),
        Ok(LocalAction::SkipUpdate) => ctx.state.skip_update(),
        Ok(LocalAction::Command(c)) => (ctx.commands)(c),
        Err(r) => return r,
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn dismiss_notice(State(ctx): State<ServerCtx>) -> StatusCode {
    ctx.state.dismiss_notice();
    StatusCode::NO_CONTENT
}

pub async fn restart_elevated(State(ctx): State<ServerCtx>) -> StatusCode {
    (ctx.commands)(AppCommand::RestartElevated);
    StatusCode::ACCEPTED
}

pub async fn quit(State(ctx): State<ServerCtx>) -> StatusCode {
    (ctx.commands)(AppCommand::Quit);
    StatusCode::ACCEPTED
}

/// `POST /local/show` (ไม่ต้องมี secret) — เปิด/ดึงหน้าต่างขึ้นมา
pub async fn show(State(ctx): State<ServerCtx>) -> Response {
    (ctx.commands)(AppCommand::ShowWindow);
    (
        [(SHOW_HEADER, HeaderValue::from_static("1"))],
        StatusCode::OK,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    const LO: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    #[test]
    fn requires_loopback() {
        let h = headers(&[("x-qt-secret", "s3")]);
        assert_eq!(check(LO, &h, "s3", true), Ok(()));
        assert_eq!(check("::1".parse().unwrap(), &h, "s3", true), Ok(()));
        assert_eq!(
            check("::ffff:127.0.0.1".parse().unwrap(), &h, "s3", true),
            Ok(())
        );
        for ip in [
            "192.168.1.5",
            "10.0.0.1",
            "100.64.0.1",
            "::ffff:192.168.1.5",
        ] {
            assert_eq!(
                check(ip.parse().unwrap(), &h, "s3", true),
                Err(StatusCode::FORBIDDEN),
                "{ip}"
            );
            assert_eq!(
                check(ip.parse().unwrap(), &HeaderMap::new(), "s3", false),
                Err(StatusCode::FORBIDDEN)
            );
        }
    }

    #[test]
    fn rejects_origin_header() {
        let h = headers(&[("x-qt-secret", "s3"), ("origin", "http://evil.example")]);
        assert_eq!(check(LO, &h, "s3", true), Err(StatusCode::FORBIDDEN));
        let h = headers(&[("origin", "null")]);
        assert_eq!(check(LO, &h, "s3", false), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn requires_matching_secret() {
        assert_eq!(
            check(LO, &HeaderMap::new(), "s3", true),
            Err(StatusCode::UNAUTHORIZED)
        );
        let h = headers(&[("x-qt-secret", "nope")]);
        assert_eq!(check(LO, &h, "s3", true), Err(StatusCode::UNAUTHORIZED));
        // secret ว่างฝั่ง server = ไม่มีใครผ่าน
        let h = headers(&[("x-qt-secret", "")]);
        assert_eq!(check(LO, &h, "", true), Err(StatusCode::UNAUTHORIZED));
        // /local/show ไม่ต้องมี secret
        assert_eq!(check(LO, &HeaderMap::new(), "s3", false), Ok(()));
    }
}
