//! HTTP handlers: ไฟล์เว็บที่ฝังใน exe, `/api/info`, `/api/pair`

use super::ServerCtx;
use crate::config::{APP_VERSION, PIN_WRONG_DELAY, PROTOCOL_VERSION};
use crate::state::PairOutcome;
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

#[derive(Deserialize)]
struct PairRequest {
    pin: String,
}

fn error(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

/// `POST /api/pair` body `{ "pin": "1234" }` (จำกัดขนาดด้วย `DefaultBodyLimit` ใน router)
pub async fn pair(State(ctx): State<ServerCtx>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(req) = serde_json::from_slice::<PairRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST, json!({ "error": "bad_request" }));
    };
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match ctx.state.try_pair(req.pin.trim(), user_agent) {
        PairOutcome::Paired { token, device_id } => Json(json!({
            "token": token,
            "device_id": device_id,
            "pc_name": ctx.state.pc_name(),
        }))
        .into_response(),
        PairOutcome::WrongPin { attempts_left } => {
            tokio::time::sleep(PIN_WRONG_DELAY).await;
            error(
                StatusCode::UNAUTHORIZED,
                json!({ "error": "wrong_pin", "attempts_left": attempts_left }),
            )
        }
        PairOutcome::Locked => {
            tokio::time::sleep(PIN_WRONG_DELAY).await;
            error(StatusCode::LOCKED, json!({ "error": "locked" }))
        }
        PairOutcome::BadRequest => {
            error(StatusCode::BAD_REQUEST, json!({ "error": "bad_request" }))
        }
        PairOutcome::Internal => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "error": "internal" }),
        ),
    }
}
