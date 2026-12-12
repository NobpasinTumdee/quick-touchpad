//! HTTP client ของ local control API (`ureq` แบบไม่มี TLS) — ใช้ในโปรเซส Window และตอนเปิด exe ซ้ำ
//!
//! คุยกับ `127.0.0.1` เท่านั้น ไม่ผ่าน proxy และไม่ส่ง header `Origin`

use crate::control::{
    LONG_POLL_TIMEOUT, PreferredIp, RemoveDevice, SECRET_HEADER, SHOW_HEADER, SettingsPatch,
    Snapshot,
};
use std::time::Duration;
use ureq::Agent;

/// timeout ของคำสั่งทั่วไป (ไม่ใช่ long-poll)
const ACTION_TIMEOUT: Duration = Duration::from_secs(3);
/// long-poll: server รอสูงสุด 25 วินาที + เผื่อ
const POLL_TIMEOUT: Duration = Duration::from_secs(LONG_POLL_TIMEOUT.as_secs() + 5);

fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        // loopback ต่อได้ทันทีถ้ามีคนฟัง (Windows ใช้ ~2 วินาทีกว่าจะบอกว่าพอร์ตปิด)
        .timeout_connect(Some(Duration::from_secs(1)))
        .proxy(None)
        .http_status_as_error(false)
        .max_idle_connections_per_host(2)
        .build()
        .into()
}

/// error ของ local API
#[derive(Debug)]
pub enum ClientError {
    /// ติดต่อ Main ไม่ได้ (connect / timeout / อ่าน body ไม่ได้)
    Unreachable(String),
    /// Main ตอบ status ที่ไม่ใช่ 2xx
    Status(u16),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Unreachable(e) => write!(f, "unreachable: {e}"),
            ClientError::Status(s) => write!(f, "HTTP {s}"),
        }
    }
}

fn check(
    resp: ureq::http::Response<ureq::Body>,
) -> Result<ureq::http::Response<ureq::Body>, ClientError> {
    let status = resp.status().as_u16();
    if (200..300).contains(&status) {
        Ok(resp)
    } else {
        Err(ClientError::Status(status))
    }
}

/// client ของ `/local/*` (secret อยู่ในหน่วยความจำเท่านั้น)
#[derive(Clone)]
pub struct LocalClient {
    base: String,
    secret: String,
    poll: Agent,
    action: Agent,
}

impl LocalClient {
    pub fn new(port: u16, secret: String) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}"),
            secret,
            poll: agent(POLL_TIMEOUT),
            action: agent(ACTION_TIMEOUT),
        }
    }

    /// long-poll `GET /local/state?since=` (block สูงสุด ~25 วินาที)
    pub fn state(&self, since: u64) -> Result<Snapshot, ClientError> {
        let resp = self
            .poll
            .get(format!("{}/local/state?since={since}", self.base))
            .header(SECRET_HEADER, &self.secret)
            .call()
            .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        check(resp)?
            .body_mut()
            .read_json::<Snapshot>()
            .map_err(|e| ClientError::Unreachable(e.to_string()))
    }

    fn post(&self, path: &str, body: Option<serde_json::Value>) -> Result<(), ClientError> {
        let req = self
            .action
            .post(format!("{}{path}", self.base))
            .header(SECRET_HEADER, &self.secret);
        let resp = match body {
            Some(v) => req.send_json(v),
            None => req.send_empty(),
        }
        .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        check(resp).map(|_| ())
    }

    pub fn new_pin(&self) -> Result<(), ClientError> {
        self.post("/local/new-pin", None)
    }

    pub fn remove_device(&self, id: &str) -> Result<(), ClientError> {
        let body = serde_json::to_value(RemoveDevice { id: id.into() }).ok();
        self.post("/local/remove-device", body)
    }

    pub fn set_preferred_ip(&self, ip: &str) -> Result<(), ClientError> {
        let body = serde_json::to_value(PreferredIp { ip: ip.into() }).ok();
        self.post("/local/preferred-ip", body)
    }

    pub fn set_settings(&self, patch: SettingsPatch) -> Result<(), ClientError> {
        self.post("/local/settings", serde_json::to_value(patch).ok())
    }

    pub fn dismiss_notice(&self) -> Result<(), ClientError> {
        self.post("/local/dismiss-notice", None)
    }

    pub fn restart_elevated(&self) -> Result<(), ClientError> {
        self.post("/local/restart-elevated", None)
    }

    pub fn quit(&self) -> Result<(), ClientError> {
        self.post("/local/quit", None)
    }

    pub fn action(&self, a: crate::control::LocalAction) -> Result<(), ClientError> {
        self.post("/local/action", serde_json::to_value(a).ok())
    }
}

/// เปิด exe ซ้ำแล้วพอร์ตไม่ว่าง: ขอให้ตัวที่รันอยู่เปิดหน้าต่าง
///
/// คืน `true` ถ้าเจ้าของพอร์ตคือ Quick Touchpad (ตอบ header `X-Quick-Touchpad: 1`)
pub fn request_show(port: u16) -> bool {
    let resp = agent(ACTION_TIMEOUT)
        .post(format!("http://127.0.0.1:{port}/local/show"))
        .send_empty();
    match resp {
        Ok(r) => r
            .headers()
            .get(SHOW_HEADER)
            .is_some_and(|v| v.as_bytes() == b"1"),
        Err(_) => false,
    }
}
