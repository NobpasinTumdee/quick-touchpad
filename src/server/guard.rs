//! ด่านตรวจของทุก request (pure functions มีเทสต์ + middleware)
//!
//! - S3 `Host` ต้องเป็น IP ของเครื่องนี้ / `localhost` / `127.0.0.1` / `<COMPUTERNAME>.local` และพอร์ตตรง → ไม่งั้น 403
//!   (กัน DNS rebinding: เว็บร้ายที่ชี้ชื่อโดเมนของตัวเองมาที่ IP ของ PC)
//! - S4 WebSocket upgrade และ `POST /api/*` ต้องมี `Origin` = `http://<Host>` → ไม่งั้น 403
//! - S6/S27 `/ws`, `/audio`, `/api/pair/*` จากเครื่องนี้เอง (หรือ VM บนเครื่องนี้) → 403 (เว้นแต่ `--allow-local`)
//! - S8 header ความปลอดภัยในทุกคำตอบ (CSP, nosniff, no-referrer, ห้าม frame)

use super::ServerCtx;
use crate::netinfo::{self, Iface};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// อายุของรายการ interface ที่ใช้ตรวจ `Host` / IP ต้นทาง
const IFACE_CACHE_AGE: Duration = Duration::from_secs(5);

/// แยก `host[:port]` (รองรับ `[v6]:port`) — `None` ถ้ารูปแบบผิด
pub fn split_host(value: &str) -> Option<(&str, Option<u16>)> {
    if value.is_empty() || value.len() > 255 {
        return None;
    }
    if let Some(rest) = value.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':')?.parse().ok()?),
        };
        return Some((h, port));
    }
    match value.rsplit_once(':') {
        Some((h, p)) => Some((h, Some(p.parse().ok()?))),
        None => Some((value, None)),
    }
}

/// `Host` นี้ชี้มาที่เครื่องนี้ไหม (S3)
pub fn is_allowed_host(value: &str, port: u16, ifaces: &[Iface], pc_name: &str) -> bool {
    let Some((host, given_port)) = split_host(value) else {
        return false;
    };
    // พอร์ตต้องตรง (ไม่มีพอร์ต = 80 ซึ่งไม่ใช่พอร์ตของเรา)
    if given_port != Some(port) {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || ifaces.iter().any(|i| i.ip == v4),
            IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    // <COMPUTERNAME>.local (ไม่สนตัวพิมพ์)
    host.len() == pc_name.len() + 6
        && host
            .get(..pc_name.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(pc_name))
        && host
            .get(pc_name.len()..)
            .is_some_and(|s| s.eq_ignore_ascii_case(".local"))
        && !pc_name.is_empty()
}

/// `Origin` ต้องเท่ากับ `http://<Host>` พอดี (S4) — ไม่มี Origin = ไม่ผ่าน
pub fn origin_matches(headers: &HeaderMap) -> bool {
    let (Some(origin), Some(host)) = (
        headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()),
        headers.get(header::HOST).and_then(|v| v.to_str().ok()),
    ) else {
        return false;
    };
    origin
        .strip_prefix("http://")
        .is_some_and(|rest| rest.eq_ignore_ascii_case(host))
}

/// path ที่มือถือใช้ — ห้ามมาจากเครื่องนี้เอง (S6)
pub fn is_phone_only_path(path: &str) -> bool {
    path == "/ws" || path == "/audio" || path.starts_with("/api/pair")
}

/// ต้องตรวจ Origin ไหม: WebSocket upgrade หรือ POST ไปที่ `/api/*`
fn needs_origin(req: &Request) -> bool {
    let upgrade = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    upgrade || (req.method() == Method::POST && req.uri().path().starts_with("/api/"))
}

fn forbidden() -> Response {
    (StatusCode::FORBIDDEN, "forbidden").into_response()
}

/// middleware ด่านแรกของทุก request: IP ต้นทาง → Host → (Origin) → (local source)
pub async fn check_request(
    State(ctx): State<ServerCtx>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let ifaces = ctx.ifaces.get(IFACE_CACHE_AGE);
    if !netinfo::is_allowed_source(addr.ip(), &ifaces, ctx.state.allow_public_ips()) {
        return forbidden();
    }
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_allowed_host(host, ctx.port, &ifaces, ctx.state.pc_name()) {
        return forbidden();
    }
    let path = req.uri().path();
    if !path.starts_with("/local/") {
        if needs_origin(&req) && !origin_matches(req.headers()) {
            return forbidden();
        }
        if is_phone_only_path(path)
            && !ctx.allow_local
            && netinfo::is_local_source(addr.ip(), &ifaces)
        {
            return forbidden();
        }
    }
    let ws_host = format!("ws://{host}");
    let mut res = next.run(req).await;
    add_security_headers(res.headers_mut(), &ws_host);
    res
}

/// header ความปลอดภัย (S8) — `ws_host` ผ่านการตรวจ Host มาแล้ว
pub fn add_security_headers(h: &mut HeaderMap, ws_host: &str) {
    let csp = format!(
        "default-src 'self'; connect-src 'self' {ws_host}; img-src 'self'; style-src 'self'; \
         script-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'"
    );
    if let Ok(v) = HeaderValue::from_str(&csp) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ifaces() -> Vec<Iface> {
        vec![Iface {
            ip: "192.168.1.10".parse().unwrap(),
            prefix: 24,
            is_virtual: false,
        }]
    }

    #[test]
    fn host_allowlist() {
        let f = ifaces();
        for ok in [
            "192.168.1.10:47888",
            "127.0.0.1:47888",
            "127.0.0.2:47888",
            "localhost:47888",
            "LocalHost:47888",
            "[::1]:47888",
            "PC.local:47888",
            "pc.LOCAL:47888",
        ] {
            assert!(is_allowed_host(ok, 47888, &f, "PC"), "{ok}");
        }
        for bad in [
            "192.168.1.10",       // ไม่มีพอร์ต
            "192.168.1.10:80",    // พอร์ตไม่ตรง
            "192.168.1.11:47888", // ไม่ใช่ IP ของเรา
            "evil.example:47888", // DNS rebinding
            "pc.local.evil:47888",
            "xpc.local:47888",
            ".local:47888",
            "localhost.evil:47888",
            "[::2]:47888",
            "[::1]x:47888",
            "",
            ":47888",
            "192.168.1.10:47888:1",
        ] {
            assert!(!is_allowed_host(bad, 47888, &f, "PC"), "{bad}");
        }
        assert!(!is_allowed_host(".local:47888", 47888, &f, ""));
    }

    #[test]
    fn origin_must_match_host_exactly() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "192.168.1.10:47888".parse().unwrap());
        assert!(!origin_matches(&h), "ไม่มี Origin");
        for (origin, ok) in [
            ("http://192.168.1.10:47888", true),
            ("https://192.168.1.10:47888", false),
            ("http://192.168.1.10", false),
            ("http://evil.example", false),
            ("null", false),
            ("http://192.168.1.10:47888.evil", false),
        ] {
            h.insert(header::ORIGIN, origin.parse().unwrap());
            assert_eq!(origin_matches(&h), ok, "{origin}");
        }
    }

    #[test]
    fn phone_only_paths() {
        assert!(is_phone_only_path("/ws"));
        assert!(is_phone_only_path("/audio"));
        assert!(is_phone_only_path("/api/pair/start"));
        assert!(!is_phone_only_path("/api/info"));
        assert!(!is_phone_only_path("/local/state"));
        assert!(!is_phone_only_path("/"));
    }
}
