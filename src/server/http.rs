//! HTTP handlers: ไฟล์เว็บที่ฝังใน exe, `/api/info`, `/api/pair/start`, `/api/pair/finish`

use super::ServerCtx;
use crate::config::{APP_VERSION, PIN_WRONG_DELAY, PROTOCOL_VERSION};
use crate::crypto;
use crate::pairing::PairMode;
use crate::state::{PairFinishOutcome, PairStartOutcome};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const APP_JS: &str = include_str!("../../web/app.js");
const AUDIO_JS: &str = include_str!("../../web/audio.js");
const KBD_CORE_JS: &str = include_str!("../../web/kbd-core.js");
const QT_CRYPTO_JS: &str = include_str!("../../web/qt-crypto.js");
/// tweetnacl-js 1.0.3 (vendored — SHA-256 ใน docs/SECURITY.md, ตรวจด้วย tests/vendor.rs)
pub const NACL_JS: &str = include_str!("../../web/vendor/nacl-fast.js");
const STYLE_CSS: &str = include_str!("../../web/style.css");
const MANIFEST: &str = include_str!("../../web/manifest.webmanifest");

fn asset(body: impl IntoResponse, content_type: &'static str, cache: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        body,
    )
        .into_response()
}

pub async fn index() -> Response {
    asset(INDEX_HTML, "text/html; charset=utf-8", "no-cache")
}

pub async fn app_js() -> Response {
    asset(APP_JS, "text/javascript; charset=utf-8", "no-cache")
}

pub async fn audio_js() -> Response {
    asset(AUDIO_JS, "text/javascript; charset=utf-8", "no-cache")
}

pub async fn kbd_core_js() -> Response {
    asset(KBD_CORE_JS, "text/javascript; charset=utf-8", "no-cache")
}

pub async fn qt_crypto_js() -> Response {
    asset(QT_CRYPTO_JS, "text/javascript; charset=utf-8", "no-cache")
}

pub async fn nacl_js() -> Response {
    asset(NACL_JS, "text/javascript; charset=utf-8", "no-cache")
}

pub async fn style_css() -> Response {
    asset(STYLE_CSS, "text/css; charset=utf-8", "no-cache")
}

pub async fn manifest() -> Response {
    asset(MANIFEST, "application/manifest+json", "no-cache")
}

pub async fn icon_png() -> Response {
    asset(crate::config::ICON_PNG, "image/png", "max-age=86400")
}

/// `GET /api/info`
pub async fn info(State(ctx): State<ServerCtx>) -> Response {
    Json(json!({
        "name": ctx.state.pc_name(),
        "version": APP_VERSION,
        "protocol": PROTOCOL_VERSION,
    }))
    .into_response()
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": code }))).into_response()
}

fn bad_request() -> Response {
    error(StatusCode::BAD_REQUEST, "bad_request")
}

#[derive(Deserialize)]
struct StartRequest {
    cpk: String,
}

/// `POST /api/pair/start` body `{ "cpk": <X25519 public key ของมือถือ, base64url> }`
pub async fn pair_start(State(ctx): State<ServerCtx>, body: Bytes) -> Response {
    let Some(cpk) = serde_json::from_slice::<StartRequest>(&body)
        .ok()
        .and_then(|r| crypto::b64_fixed::<32>(&r.cpk))
    else {
        return bad_request();
    };
    match ctx.state.pair_start(&cpk) {
        PairStartOutcome::Started(st) => Json(json!({
            "pair_id": st.pair_id,
            "spk": crypto::b64(&st.spk),
            "sn": crypto::b64(&st.sn),
        }))
        .into_response(),
        PairStartOutcome::Closed => error(StatusCode::LOCKED, "pairing_closed"),
        PairStartOutcome::Locked => error(StatusCode::LOCKED, "locked"),
        PairStartOutcome::BadRequest => bad_request(),
        PairStartOutcome::Internal => error(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

#[derive(Deserialize)]
struct FinishRequest {
    pair_id: String,
    mode: String,
    proof_c: String,
}

/// `POST /api/pair/finish` body `{ "pair_id", "mode": "qr"|"pin", "proof_c": <64 ไบต์ base64url> }`
pub async fn pair_finish(
    State(ctx): State<ServerCtx>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<FinishRequest>(&body) else {
        return bad_request();
    };
    let mode = match req.mode.as_str() {
        "qr" => PairMode::Qr,
        "pin" => PairMode::Pin,
        _ => return bad_request(),
    };
    let Some(proof_c) = crypto::b64_fixed::<64>(&req.proof_c) else {
        return bad_request();
    };
    if req.pair_id.len() > 64 {
        return bad_request();
    }
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match ctx
        .state
        .pair_finish(&req.pair_id, mode, &proof_c, user_agent)
    {
        PairFinishOutcome::Paired { device_id, proof_s } => Json(json!({
            "device_id": device_id,
            "proof_s": crypto::b64(&proof_s),
            "pc_name": ctx.state.pc_name(),
        }))
        .into_response(),
        PairFinishOutcome::Wrong { attempts_left } => {
            tokio::time::sleep(PIN_WRONG_DELAY).await;
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "wrong_secret", "attempts_left": attempts_left })),
            )
                .into_response()
        }
        PairFinishOutcome::Locked => {
            tokio::time::sleep(PIN_WRONG_DELAY).await;
            error(StatusCode::LOCKED, "locked")
        }
        PairFinishOutcome::Closed => error(StatusCode::LOCKED, "pairing_closed"),
        PairFinishOutcome::Expired => error(StatusCode::GONE, "expired"),
        PairFinishOutcome::Internal => error(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}
