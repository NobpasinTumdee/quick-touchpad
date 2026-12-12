//! ตัวช่วยของ integration test: มือถือจำลองที่พูด protocol v3 (จับคู่ + challenge + secretbox)
#![allow(dead_code)]

use futures_util::{SinkExt, StreamExt};
use quick_touchpad::crypto::{self, Channel, KeyPair, SessionCipher};
use quick_touchpad::input::InputBackend;
use quick_touchpad::protocol::{self, ClientMsg};
use quick_touchpad::server::{self, ServerCtx};
use quick_touchpad::state::AppState;
use quick_touchpad::store::{Data, Loaded};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

pub const UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)";

pub fn new_state() -> Arc<AppState> {
    let state = AppState::new(
        Loaded {
            data: Data::default(),
            backup: None,
        },
        None,
        "TEST-PC".into(),
    );
    // หน้าต่างเปิดอยู่ = รับการจับคู่ได้
    state.set_window_open(true);
    state
}

/// เปิด server บน 127.0.0.1:พอร์ตว่าง (`allow_local` เพราะเทสต์ต่อจากเครื่องเดียวกัน)
pub async fn serve_ctx(ctx: ServerCtx) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(listener, ctx));
    addr
}

pub async fn serve(state: &Arc<AppState>, backend: Arc<dyn InputBackend>) -> SocketAddr {
    serve_ctx(ServerCtx::new(Arc::clone(state), backend).with_allow_local(true)).await
}

/// HTTP/1.1 แบบง่าย → (status, headers+body ทั้งหมด, body)
pub async fn http_raw(addr: SocketAddr, req: &str) -> (u16, String, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, text, body)
}

/// request แบบที่เบราว์เซอร์บนมือถือส่ง (Host = addr, POST มี Origin ตรงกัน)
pub async fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let origin = if method == "POST" {
        format!("Origin: http://{addr}\r\n")
    } else {
        String::new()
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: {UA}\r\n{origin}\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (status, _, body) = http_raw(addr, &req).await;
    (status, body)
}

pub fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {body}"))
}

/// มือถือที่จับคู่แล้ว
#[derive(Clone)]
pub struct Phone {
    pub device_id: String,
    pub key: [u8; 32],
}

pub enum Secret<'a> {
    Qr(&'a [u8]),
    Pin(&'a str),
}

/// pair/start → (keypair, pair_id, spk, sn)
pub async fn pair_start(
    addr: SocketAddr,
) -> Result<(KeyPair, String, [u8; 32], [u8; 16]), (u16, String)> {
    let kp = KeyPair::random().unwrap();
    let (status, body) = http(
        addr,
        "POST",
        "/api/pair/start",
        &format!(r#"{{"cpk":"{}"}}"#, crypto::b64(&kp.public)),
    )
    .await;
    if status != 200 {
        return Err((status, body));
    }
    let v = json(&body);
    let spk = crypto::b64_fixed::<32>(v["spk"].as_str().unwrap()).unwrap();
    let sn = crypto::b64_fixed::<16>(v["sn"].as_str().unwrap()).unwrap();
    Ok((kp, v["pair_id"].as_str().unwrap().to_string(), spk, sn))
}

/// จับคู่ครบสองขั้น — Err = (status, body) ของขั้นที่ล้มเหลว
pub async fn try_pair(addr: SocketAddr, secret: Secret<'_>) -> Result<Phone, (u16, String)> {
    let (kp, pair_id, spk, sn) = pair_start(addr).await?;
    let t = crypto::transcript(&kp.public, &spk, &sn);
    let (mode, s): (&str, &[u8]) = match secret {
        Secret::Qr(b) => ("qr", b),
        Secret::Pin(p) => ("pin", p.as_bytes()),
    };
    let proof_c = crypto::proof_client(s, &t);
    let (status, body) = http(
        addr,
        "POST",
        "/api/pair/finish",
        &format!(
            r#"{{"pair_id":"{pair_id}","mode":"{mode}","proof_c":"{}"}}"#,
            crypto::b64(&proof_c)
        ),
    )
    .await;
    if status != 200 {
        return Err((status, body));
    }
    let v = json(&body);
    assert_eq!(v["pc_name"], "TEST-PC");
    // มือถือต้องตรวจ proof_s ก่อนเก็บอะไร
    let proof_s = crypto::b64_fixed::<64>(v["proof_s"].as_str().unwrap()).unwrap();
    assert_eq!(proof_s, crypto::proof_server(s, &t), "proof_s ผิด");
    let shared = kp.shared(&spk).unwrap();
    Ok(Phone {
        device_id: v["device_id"].as_str().unwrap().to_string(),
        key: crypto::device_key(&shared, &t),
    })
}

/// จับคู่ด้วย QR secret ปัจจุบันของ PC
pub async fn pair(addr: SocketAddr, state: &AppState) -> Phone {
    let qr = crypto::b64_fixed::<16>(&state.snapshot().qr_secret).unwrap();
    try_pair(addr, Secret::Qr(&qr))
        .await
        .expect("pairing failed")
}

pub type RawWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// เปิด WebSocket พร้อม Origin ที่ถูกต้อง (ยังไม่ยืนยันตัวตน)
pub async fn connect_raw(addr: SocketAddr, path: &str) -> Result<RawWs, String> {
    let mut req = format!("ws://{addr}{path}").into_client_request().unwrap();
    req.headers_mut()
        .insert("origin", format!("http://{addr}").parse().unwrap());
    tokio_tungstenite::connect_async(req)
        .await
        .map(|(ws, _)| ws)
        .map_err(|e| e.to_string())
}

pub async fn next_raw(ws: &mut RawWs) -> Option<Message> {
    tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timeout waiting for message")
        .and_then(Result::ok)
}

/// รอ close frame แล้วคืน code (`None` = ปิดโดยไม่มี code / หลุด)
pub async fn close_code(ws: &mut RawWs) -> Option<u16> {
    loop {
        match tokio::time::timeout(Duration::from_secs(8), ws.next()).await {
            Err(_) => panic!("timeout waiting for close"),
            Ok(Some(Ok(Message::Close(Some(f))))) => return Some(u16::from(f.code)),
            Ok(Some(Ok(Message::Close(None)))) | Ok(None) | Ok(Some(Err(_))) => return None,
            Ok(Some(Ok(_))) => continue,
        }
    }
}

/// อ่าน challenge → sn
pub async fn read_challenge(ws: &mut RawWs) -> [u8; 16] {
    let Some(Message::Text(t)) = next_raw(ws).await else {
        panic!("expected challenge")
    };
    let v = json(t.as_str());
    assert_eq!(v["type"], "challenge");
    crypto::b64_fixed::<16>(v["sn"].as_str().unwrap()).unwrap()
}

pub fn auth_msg(key: &[u8; 32], channel: Channel, sn: &[u8; 16], cn: &[u8; 16]) -> Message {
    let mac = crypto::auth_mac(key, channel, sn, cn);
    Message::Text(
        format!(
            r#"{{"type":"auth","cn":"{}","mac":"{}"}}"#,
            crypto::b64(cn),
            crypto::b64(&mac)
        )
        .into(),
    )
}

/// ข้อความที่ถอดแล้ว
#[derive(Debug, PartialEq)]
pub enum Plain {
    Json(serde_json::Value),
    Bin(Vec<u8>),
    Close(Option<u16>),
}

/// WebSocket ที่ยืนยันตัวตนแล้ว
pub struct Ws {
    pub raw: RawWs,
    pub cipher: SessionCipher,
}

pub async fn connect_channel(addr: SocketAddr, phone: &Phone, channel: Channel) -> Ws {
    let path = match channel {
        Channel::Ws => "/ws",
        Channel::Audio => "/audio",
    };
    let mut raw = connect_raw(addr, &format!("{path}?d={}", phone.device_id))
        .await
        .unwrap();
    let sn = read_challenge(&mut raw).await;
    let cn = [7u8; 16];
    raw.send(auth_msg(&phone.key, channel, &sn, &cn))
        .await
        .unwrap();
    let ks = crypto::session_key(&phone.key, channel, &sn, &cn);
    Ws {
        raw,
        cipher: SessionCipher::client(&ks),
    }
}

/// เชื่อม `/ws` แล้วรับ hello
pub async fn connect(addr: SocketAddr, phone: &Phone) -> Ws {
    let mut ws = connect_channel(addr, phone, Channel::Ws).await;
    let Plain::Json(v) = ws.recv().await else {
        panic!("expected hello")
    };
    assert_eq!(v["type"], "hello");
    assert_eq!(v["protocol"], 3);
    assert_eq!(v["pc_name"], "TEST-PC");
    ws
}

impl Ws {
    pub async fn send_plain(&mut self, plain: &[u8]) {
        let boxed = self.cipher.seal(plain).unwrap();
        self.raw.send(Message::Binary(boxed.into())).await.unwrap();
    }

    pub async fn send(&mut self, msg: ClientMsg) {
        let mut p = vec![0x00];
        p.extend_from_slice(&protocol::encode(&msg));
        self.send_plain(&p).await;
    }

    pub async fn send_bytes(&mut self, msg: &[u8]) {
        let mut p = vec![0x00];
        p.extend_from_slice(msg);
        self.send_plain(&p).await;
    }

    pub async fn recv(&mut self) -> Plain {
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(5), self.raw.next())
                .await
                .expect("timeout waiting for message");
            match msg {
                None | Some(Err(_)) => return Plain::Close(None),
                Some(Ok(Message::Close(f))) => return Plain::Close(f.map(|f| u16::from(f.code))),
                Some(Ok(Message::Binary(b))) => {
                    let p = self.cipher.open(&b).expect("server message must decrypt");
                    return match p.split_first() {
                        Some((0x01, rest)) => Plain::Json(serde_json::from_slice(rest).unwrap()),
                        Some((0x00, rest)) => Plain::Bin(rest.to_vec()),
                        _ => panic!("unknown tag"),
                    };
                }
                Some(Ok(Message::Text(t))) => panic!("plaintext after auth: {t}"),
                Some(Ok(_)) => continue,
            }
        }
    }

    /// รอ close code (ข้ามข้อความอื่น)
    pub async fn close_code(&mut self) -> Option<u16> {
        loop {
            if let Plain::Close(c) = self.recv().await {
                return c;
            }
        }
    }

    pub async fn ping_pong(&mut self) -> Duration {
        let t = std::time::Instant::now();
        self.send(ClientMsg::Ping).await;
        loop {
            match self.recv().await {
                Plain::Bin(b) if b == [0x0A] => return t.elapsed(),
                Plain::Close(c) => panic!("closed {c:?}"),
                _ => {}
            }
        }
    }
}

pub fn code(c: u16) -> CloseCode {
    CloseCode::from(c)
}
