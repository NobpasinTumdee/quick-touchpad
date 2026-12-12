//! ค่าคงที่ทั้งหมดของฝั่ง Rust รวมไว้ที่นี่ที่เดียว
//! (ฝั่งเว็บมีค่าคงที่ของตัวเองอยู่บนสุดของ `web/app.js`)

use std::time::Duration;

/// ชื่อแอปที่แสดงใน GUI / title bar
pub const APP_NAME: &str = "Quick Touchpad";
/// เวอร์ชันแอป (มาจาก Cargo.toml)
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// ชื่อไฟล์ exe ที่ตัวติดตั้งวางไว้
pub const EXE_NAME: &str = "quick-touchpad.exe";
/// key ใน HKLM ที่ตัวติดตั้งเขียน (admin เท่านั้นที่เขียนได้)
pub const INSTALL_REG_KEY: &str = r"Software\QuickTouchpad";
/// ค่า = โฟลเดอร์ติดตั้ง
pub const INSTALL_REG_VALUE: &str = "InstallDir";
/// หน้าโปรเจกต์ (ลิงก์ "เกี่ยวกับ" และหน้า release)
pub const GITHUB_URL: &str = "https://github.com/NobpasinTumdee/quick-touchpad";
/// ส่วนของ README ที่อธิบาย DHCP reservation
pub const DHCP_HELP_URL: &str =
    "https://github.com/NobpasinTumdee/quick-touchpad#ip-เปลี่ยน--dhcp-reservation";
/// เวอร์ชันของ protocol (ส่งใน `hello` และ `/api/info`)
pub const PROTOCOL_VERSION: u32 = 3;

/// ไอคอนแอป 180×180 — ใช้ทั้งเป็น window icon ของ GUI และ apple-touch-icon ของหน้าเว็บ
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

// ---------- Network ----------
/// พอร์ตเริ่มต้น
pub const DEFAULT_PORT: u16 = 47888;
/// ขนาด body สูงสุดของ `POST /api/pair`
pub const MAX_PAIR_BODY_BYTES: usize = 1024;
/// ขนาดข้อความ / frame สูงสุดของ WebSocket
pub const WS_MAX_MESSAGE_BYTES: usize = 1024;
/// จำนวน WebSocket ที่เปิดพร้อมกันได้สูงสุด
pub const WS_MAX_CONNECTIONS: usize = 8;
/// ไม่มีข้อความเข้ามาเลยนานเท่านี้ → ปิด connection (client ping ทุก 3 วินาที)
pub const WS_IDLE_TIMEOUT: Duration = Duration::from_secs(20);
/// เวลารอส่ง close frame ก่อนเลิกสนใจ
pub const WS_CLOSE_SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// close code: token ไม่ถูกต้อง / อุปกรณ์ถูกลบ
pub const WS_CLOSE_UNPAIRED: u16 = 4001;
/// close code: ออกจากโปรแกรม (มาตรฐาน "going away")
pub const WS_CLOSE_GOING_AWAY: u16 = 1001;
/// close reason ที่คู่กับ [`WS_CLOSE_GOING_AWAY`]
pub const WS_CLOSE_GOING_AWAY_REASON: &str = "shutdown";
/// close code: PC ปิดการส่งเสียงไว้ (`allow_audio = false`)
pub const WS_CLOSE_AUDIO_DISABLED: u16 = 4003;
/// close reason ที่คู่กับ [`WS_CLOSE_AUDIO_DISABLED`]
pub const WS_CLOSE_AUDIO_DISABLED_REASON: &str = "audio_disabled";
/// close reason ที่คู่กับ [`WS_CLOSE_UNPAIRED`]
pub const WS_CLOSE_UNPAIRED_REASON: &str = "unpaired";
/// close code: ถอดรหัสข้อความไม่ผ่าน (ถูกแก้ / ส่งซ้ำ / ข้าม) → client ต่อใหม่
pub const WS_CLOSE_DECRYPT: u16 = 4002;
/// close reason ที่คู่กับ [`WS_CLOSE_DECRYPT`]
pub const WS_CLOSE_DECRYPT_REASON: &str = "decrypt_failed";
/// ต้องตอบ challenge ภายในเวลานี้ ไม่งั้นปิด (กันถือช่องไว้เฉยๆ — S15)
pub const WS_AUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// ส่งข้อความให้ client ไม่ออกภายในเวลานี้ → ปิด (S31)
pub const WS_SEND_TIMEOUT: Duration = Duration::from_secs(3);
/// connection ที่ยังไม่ยืนยันตัวตน (ws + audio รวมกัน) ได้สูงสุด — แยกจากช่องของ session ที่ยืนยันแล้ว (S30)
pub const WS_MAX_UNAUTHENTICATED: usize = 4;
/// ... ต่อ IP ต้นทาง
pub const WS_MAX_UNAUTHENTICATED_PER_IP: usize = 2;

// ---------- HTTP (S9) ----------
/// TCP connection ที่เปิดพร้อมกันได้สูงสุด (รวม WebSocket) — เกินแล้วปิดทันทีโดยไม่อ่าน
pub const HTTP_MAX_CONNECTIONS: usize = 64;
/// ต้องส่ง header ของ request ครบภายในเวลานี้ (slowloris)
pub const HTTP_HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// request หนึ่ง (ไม่รวม WebSocket หลัง upgrade) ต้องเสร็จภายในเวลานี้ — long-poll ของ /local/state ใช้ 25 s
pub const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(35);

// ---------- Audio ----------
/// จำนวนมือถือที่ฟังเสียงพร้อมกันได้สูงสุด (~1.5 Mbps ต่อเครื่อง)
pub const AUDIO_MAX_LISTENERS: usize = 4;
/// ความยาวเสียงต่อ frame (ms)
pub const AUDIO_FRAME_MS: u32 = 20;
/// ความจุของ broadcast (frame) — ~200 ms; client ตามไม่ทันจะข้าม frame เก่าแทนการสะสม
pub const AUDIO_BROADCAST_FRAMES: usize = 10;
/// หยุด capture หลังผู้ฟังคนสุดท้ายออกไปนานเท่านี้
pub const AUDIO_IDLE_GRACE: Duration = Duration::from_secs(2);
/// backoff เมื่อ capture error (เริ่ม → สูงสุด)
pub const AUDIO_BACKOFF_MIN: Duration = Duration::from_millis(500);
pub const AUDIO_BACKOFF_MAX: Duration = Duration::from_secs(5);
/// ส่ง frame ให้ client ไม่ได้ภายในเวลานี้ (client ไม่อ่านข้อมูล) → ปิด connection
pub const AUDIO_SEND_TIMEOUT: Duration = Duration::from_secs(3);
/// เช็กว่าอุปกรณ์เสียงหลักเปลี่ยนไหม ทุกๆ
pub const AUDIO_DEVICE_POLL: Duration = Duration::from_millis(500);

// ---------- Pairing ----------
/// จำนวนหลักของ PIN
pub const PIN_LENGTH: usize = 4;
/// ใส่ PIN ผิดครบเท่านี้ → Locked
pub const PIN_MAX_ATTEMPTS: u32 = 5;
/// หน่วงเวลาก่อนตอบเมื่อ PIN ผิด
pub const PIN_WRONG_DELAY: Duration = Duration::from_millis(800);
/// ความยาว secret ของ local API เป็นไบต์ (เก็บเป็น hex = 2 เท่า)
pub const TOKEN_BYTES: usize = 32;
/// ความยาว pairing secret ของ QR (`#p=<base64url>`)
pub const QR_SECRET_BYTES: usize = 16;
/// session การจับคู่ (หลัง `pair/start`) มีอายุเท่านี้
pub const PAIR_SESSION_TTL: Duration = Duration::from_secs(60);
/// session การจับคู่ที่ค้างพร้อมกันได้สูงสุด (เกิน → ทิ้งตัวเก่าสุด — S17)
pub const MAX_PAIR_SESSIONS: usize = 8;
/// ความยาว device id เป็นไบต์ (hex = 2 เท่า)
pub const DEVICE_ID_BYTES: usize = 4;
/// จำนวนอุปกรณ์ที่จับคู่ได้สูงสุด (กันไฟล์โตไม่จำกัด) — เกินแล้วลบตัวที่ใช้ล่าสุดเก่าสุดทิ้ง
pub const MAX_DEVICES: usize = 32;

// ---------- Input ----------
/// ค่าสูงสุด (สัมบูรณ์) ของ dx/dy สำหรับการขยับเมาส์
pub const MAX_MOVE_DELTA: i32 = 2000;

// ---------- Keyboard / input worker ----------
/// ความยาวสูงสุดของข้อความ `0x10` (ไบต์ UTF-8) — ยาวกว่านี้ client แบ่งส่งเอง
pub const TEXT_MAX_BYTES: usize = 512;
/// ส่งข้อความเป็นชุดละประมาณนี้ (UTF-16 code unit) ต่อการเรียก SendInput ครั้งหนึ่ง
pub const TEXT_BATCH_UNITS: usize = 32;
/// พักระหว่างชุด กันโปรแกรมที่รับ input ช้าทำตัวอักษรหล่น
pub const TEXT_BATCH_PAUSE: Duration = Duration::from_millis(2);
/// ความจุคิวของ input worker (คำสั่ง) — เต็มแล้ว connection ต้องรอ (backpressure)
pub const INPUT_QUEUE_CAPACITY: usize = 64;
/// ค่าสูงสุด (สัมบูรณ์) ของ dx/dy สำหรับ scroll (หน่วย wheel, 120 = 1 notch)
pub const MAX_SCROLL_DELTA: i32 = 2000;

// ---------- Storage ----------
/// schema version ปัจจุบันของ data.json
pub const SCHEMA_VERSION: u32 = 3;
/// ชื่อโฟลเดอร์ใต้ %APPDATA%
pub const DATA_DIR_NAME: &str = "QuickTouchpad";
/// ชื่อไฟล์ข้อมูล
pub const DATA_FILE_NAME: &str = "data.json";
/// อัปเดต last_seen ลงไฟล์เฉพาะเมื่อค่าเดิมเก่ากว่านี้ (กันเขียนไฟล์ถี่)
pub const LAST_SEEN_WRITE_INTERVAL_SECS: u64 = 60;

// ---------- GUI ----------
/// ขนาดหน้าต่างเริ่มต้น
pub const WINDOW_SIZE: [f32; 2] = [440.0, 680.0];
/// ขนาดหน้าต่างต่ำสุด
pub const WINDOW_MIN_SIZE: [f32; 2] = [360.0, 480.0];
/// ขนาด QR (px)
pub const QR_SIZE: f32 = 220.0;
/// ขนาดตัวอักษร PIN
pub const PIN_FONT_SIZE: f32 = 48.0;
/// อัปเดตรายการ IP ทุกๆ
pub const NET_REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// ฟอนต์ไทยที่ลองโหลด (ตามลำดับ)
pub const THAI_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\LeelawUI.ttf",
    r"C:\Windows\Fonts\tahoma.ttf",
];

/// ตรวจหาอัปเดตอัตโนมัติครั้งแรกหลังเปิดโปรแกรม
pub const UPDATE_FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
/// ตรวจหาอัปเดตอัตโนมัติทุกเท่านี้
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// balloon "กำลังฟังเสียง" ต่อเครื่องไม่เกินหนึ่งครั้งต่อเท่านี้
pub const BALLOON_LISTEN_DEBOUNCE: Duration = Duration::from_secs(60);
