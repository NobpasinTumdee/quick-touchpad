# Quick Touchpad — Protocol (version 1)

เอกสารนี้คือสัญญาระหว่าง server (`src/server/`, `src/protocol.rs`) กับหน้าเว็บ (`web/app.js`)
**แก้ protocol ต้องแก้ครบชุด:** `protocol.rs` + unit test + เอกสารนี้ + `app.js` (เสียง: `server/audio.rs` + `web/audio.js`)

- protocol version ปัจจุบัน: **1** (ส่งใน `GET /api/info` และข้อความ `hello`)
- ทุก endpoint ยอมรับเฉพาะ IP ต้นทางที่เป็น loopback / private / CGNAT-VPN / link-local
  (`127/8`, `10/8`, `172.16/12`, `192.168/16`, `100.64/10`, `169.254/16`) — อื่นๆ ได้ `403`
  เว้นแต่ตั้ง `allow_public_ips: true` ใน `data.json`

## HTTP API

| Method | Path | ผลลัพธ์ |
|---|---|---|
| GET | `/` (`/index.html`) | หน้าเว็บ (`Cache-Control: no-cache`) |
| GET | `/app.js`, `/audio.js`, `/style.css`, `/manifest.webmanifest` | static (`no-cache`) |
| GET | `/icon.png` | ไอคอน 180×180 (`max-age=86400`) |
| GET | `/api/info` | `{ "name": "<COMPUTERNAME>", "version": "0.2.0", "protocol": 1 }` |
| POST | `/api/pair` | จับคู่ด้วย PIN (ดูด้านล่าง) |
| GET | `/ws?t=<token>` | WebSocket (เมาส์) |
| GET | `/audio?t=<token>` | WebSocket (เสียงจาก PC) — ดู "Audio WebSocket" |
| * | `/local/*` | API ภายในเครื่องสำหรับโปรเซสหน้าต่าง — ดู "Local control API" |

### `POST /api/pair`

Request body (JSON, สูงสุด 1 KB): `{ "pin": "1234" }`

| Status | Body | ความหมาย |
|---|---|---|
| 200 | `{ "token": "<64 hex>", "device_id": "<8 hex>", "pc_name": "..." }` | สำเร็จ — PIN เดิมใช้ไม่ได้อีก (PIN ใหม่ถูกสร้างทันที) |
| 401 | `{ "error": "wrong_pin", "attempts_left": n }` | PIN ผิด (ตอบหลังหน่วง 800 ms) |
| 423 | `{ "error": "locked" }` | ผิดครบ 5 ครั้ง (รวมครั้งที่ทำให้ล็อก) — ต้องกด "สร้าง PIN ใหม่" บน PC |
| 400 | `{ "error": "bad_request" }` | JSON ผิด หรือ PIN ไม่ใช่ตัวเลข 4 หลัก (ไม่นับเป็นครั้งที่ผิด) |
| 413 | – | body เกิน 1 KB |
| 500 | `{ "error": "internal" }` | สุ่ม token ไม่ได้ (OS RNG ใช้ไม่ได้) |

ชื่ออุปกรณ์มาจาก `User-Agent`: `iPhone` / `iPad` / `Android` / `มือถือ` (ซ้ำ → `iPhone 2`, …)

## WebSocket

- URL: `ws://<host>:<port>/ws?t=<token>`, client ตั้ง `binaryType = "arraybuffer"`
- ขนาดข้อความ/frame สูงสุด 1 KB, เปิดพร้อมกันได้สูงสุด 8 connection (เกิน → HTTP 503 ก่อน upgrade)
- หลัง upgrade server ตรวจ token:
  - ไม่ถูกต้อง → Close **4001** `"unpaired"`
  - ถูกต้อง → ส่ง text JSON `{"type":"hello","protocol":1,"pc_name":"..."}`
    (client ถือว่า "เชื่อมต่อแล้ว" เมื่อได้ hello)

### Binary messages (little-endian)

ไบต์แรก = type ตามด้วย payload

| Type | ทิศทาง | Payload | ความหมาย |
|---|---|---|---|
| `0x01` | C→S | `dx:i16, dy:i16` | ขยับเมาส์แบบ relative (pixel) — clamp ±2000 |
| `0x02` | C→S | `btn:u8, down:u8` | กด (`down≠0`) / ปล่อย (`down=0`) ปุ่ม — btn: 0=ซ้าย 1=ขวา 2=กลาง |
| `0x03` | C→S | `btn:u8` | คลิก (down+up ในการเรียก SendInput ครั้งเดียว) |
| `0x04` | C→S | `dx:i16, dy:i16` | scroll หน่วย wheel (120 = 1 notch, ไม่ต้องลงตัว 120) — clamp ±2000 |
| `0x09` | C→S | – | ping |
| `0x0A` | S→C | – | pong |

ทิศของ scroll ตรงกับ Windows: `dy > 0` = หมุนล้อขึ้น (ดูเนื้อหาด้านบน), `dx > 0` = เลื่อนไปทางขวา
(การกลับทิศ "เลื่อนแบบธรรมชาติ" ทำที่ client)

**ช่วงที่จองไว้ (ห้ามใช้ตอนนี้):** `0x10–0x1F` คีย์บอร์ด, `0x20–0x2F` media/ระบบ, `0x30+` สำรอง

### กติกา forward-compat (server)

- type ที่ไม่รู้จัก → ignore (ไม่ตัดการเชื่อมต่อ)
- payload สั้นกว่าที่กำหนด / btn ไม่รู้จัก → ignore
- payload ยาวกว่าที่กำหนด → อ่านเฉพาะส่วนที่รู้จัก (เวอร์ชันหน้าต่อท้าย field ได้)
- text message จาก client → ignore (แต่นับเป็น activity)

### Close codes

| Code | Reason | ความหมาย / สิ่งที่ client ทำ |
|---|---|---|
| 1001 | `shutdown` | ปิดโปรแกรมบน PC → reconnect แบบ backoff ตามปกติ |
| 4001 | `unpaired` | token ไม่ถูกต้อง หรืออุปกรณ์ถูกลบจาก PC (ปิดภายใน 1 วินาที) → ล้าง token กลับหน้าจับคู่ |
| 4003 | `audio_disabled` | (`/audio` เท่านั้น) PC ปิด "อนุญาตให้มือถือฟังเสียง" → หยุดเล่น ไม่ต่อใหม่เอง (รอผู้ใช้แตะปุ่มลำโพง) |
| อื่นๆ | – | หลุดชั่วคราว → reconnect แบบ backoff |

### Heartbeat และการต่อใหม่

- client ส่ง ping (`0x09`) ทุก 3 วินาที, server ตอบ pong (`0x0A`)
- server: ไม่มีข้อความเข้ามาเลย 20 วินาที → ปิด connection
- client: ไม่ได้ยินอะไรจาก server 8 วินาที (รวมถึงค้างที่ CONNECTING) → ทิ้งแล้วต่อใหม่
- reconnect: 300 ms × 2 ทุกรอบ สูงสุด 3 วินาที ±30% jitter; ต่อใหม่ทันทีเมื่อ `visibilitychange` (กลับมาที่หน้า), `online`, `pageshow`
- ระหว่างไม่ได้เชื่อมต่อ client **ทิ้ง** input (ไม่เข้าคิว)
- connection ปิดด้วยเหตุผลใดก็ตาม → server ปล่อยปุ่มทุกปุ่มที่ connection นั้นกดค้างไว้

## Audio WebSocket (`/audio`)

แยกจาก `/ws` เพื่อไม่ให้ข้อมูลเสียง (ใหญ่) หน่วงข้อความเมาส์ (head-of-line blocking)

- URL: `ws://<host>:<port>/audio?t=<token>`, `binaryType = "arraybuffer"`
- ผู้ฟังพร้อมกันสูงสุด **4** connection (เกิน → HTTP 503 ก่อน upgrade)
- หลัง upgrade: token ผิด → **4001**, PC ปิดการส่งเสียง → **4003**
- PC เริ่มจับเสียง (WASAPI loopback ของลำโพงหลัก) เมื่อมีผู้ฟังคนแรก และหยุด 2 วินาทีหลังผู้ฟังคนสุดท้ายออก

### Server → Client

1. **text** (ก่อน frame แรกเสมอ และส่งซ้ำเมื่อ format เปลี่ยน เช่นเปลี่ยนลำโพง หรือหลัง client ตามไม่ทัน):
   ```json
   {"type":"format","sample_rate":48000,"channels":2,"codec":"s16le","frame_ms":20}
   ```
   `sample_rate` = rate เดิมของอุปกรณ์ (ไม่ resample, เช่น 44100 / 48000 / 96000)
2. **binary** frame: `[seq:u32 LE][pcm]` — pcm = s16le stereo interleaved (L R L R …) ยาว `frame_ms`
   (48 kHz → 960 sample/ช่อง = 3840 ไบต์ + header 4) ≈ 1.5 Mbps
   - `seq` เพิ่มทีละ 1 ต่อ frame ที่ PC สร้าง; ช่องว่างของ seq = frame ถูกข้าม
3. **binary** `0x0A` = pong (ตอบ ping)

**PC เงียบ = ไม่ส่งอะไรเลย** (ไม่ส่ง frame เงียบ) — client ต้องรองรับช่วงที่ไม่มี frame โดยไม่ถือว่าหลุด
(heartbeat ด้วย ping/pong แทน)

client ตามไม่ทัน (อ่านช้า) → server **ข้าม** frame เก่า (buffer ~10 frame) แล้วส่ง format ซ้ำ ไม่สะสมข้อมูล;
ส่งไม่ออกภายใน 3 วินาที → ปิด connection

### Client → Server

- binary `0x09` = ping (ทุก 3 วินาที) — ไม่มีข้อความเข้ามา 20 วินาที → server ปิด connection
- ข้อความอื่น → ignore

### Close codes

`1001` ปิดโปรแกรม, `4001` ไม่ได้จับคู่/ถูกลบ, `4003` PC ปิดการส่งเสียง (ส่งให้ connection ที่เปิดอยู่ทันทีเมื่อปิด setting)

### การเล่นฝั่งเว็บ (`web/audio.js`)

- AudioContext สร้าง/resume เฉพาะใน handler ของการแตะ (นโยบาย autoplay) — โหลดหน้าใหม่ = ปิดเสียงเสมอ
- jitter buffer: นัดเวลา `AudioBufferSourceNode` ต่อกัน; เริ่ม/underrun (`nextTime < currentTime`) → preroll
  ตามค่าความหน่วง (60 / 120 / 250 ms); เสียงที่รออยู่เกิน เป้าหมาย + 150 ms → ทิ้ง frame
- หน้าไปเบื้องหลัง (`visibilitychange` hidden) → ปิด WS; กลับมา → ต่อใหม่ (ถ้า context ถูกระบบหยุด → "แตะเพื่อเปิดเสียงต่อ")

## Local control API (`/local/*`)

ใช้ระหว่างโปรเซสหลัก (tray + server) กับโปรเซสหน้าต่าง (`--window`) **บนเครื่องเดียวกันเท่านั้น**

กติกาความปลอดภัย (ตรวจก่อน handler ทุกตัว):
- IP ต้นทางต้องเป็น loopback — ไม่ใช่ → `403`
- มี header `Origin` (มาจากเบราว์เซอร์) → `403` — ไม่ส่ง CORS header ใดๆ
- ต้องมี `X-QT-Secret: <secret>` (เทียบแบบ constant-time) → ไม่ตรง `401` — ยกเว้น `/local/show`
- secret สุ่มใหม่ทุกครั้งที่เปิดโปรแกรม ส่งให้โปรเซสหน้าต่างทาง env `QT_CONTROL_SECRET` (+ `QT_CONTROL_PORT`)
  ไม่อยู่ใน command line; body สูงสุด 1 KB

| Method | Path | Body | ผลลัพธ์ |
|---|---|---|---|
| GET | `/local/state?since=<v>` | – | `200` Snapshot JSON — ถ้า `version <= since` รอ (long-poll) สูงสุด 25 วินาที แล้วตอบ snapshot ปัจจุบัน |
| POST | `/local/new-pin` | – | `204` สร้าง PIN ใหม่ (ปลดล็อก) |
| POST | `/local/remove-device` | `{"id":"<8 hex>"}` | `204` (id ไม่มีอยู่ก็ `204`) |
| POST | `/local/preferred-ip` | `{"ip":"192.168.1.10"}` | `204` |
| POST | `/local/settings` | `{"allow_audio":bool?, "run_as_admin":bool?}` (field ไหนไม่ส่ง = ไม่เปลี่ยน) | `204` |
| POST | `/local/dismiss-notice` | – | `204` ปิดข้อความแจ้งเตือน |
| POST | `/local/restart-elevated` | – | `202` โปรเซสหลักเปิดตัวเองใหม่แบบ Admin (UAC) |
| POST | `/local/quit` | – | `202` ปิดโปรแกรม |
| POST | `/local/show` | – | `200` + header `X-Quick-Touchpad: 1` — เปิด/นำหน้าต่างขึ้นมา (ไม่ต้องใช้ secret; ใช้ตอนเปิด exe ซ้ำ) |

Snapshot (field หลัก): `version`, `app_version`, `pc_name`, `elevated`, `server_status`, `port`, `pin`, `locked`,
`attempts_left`, `preferred_ip`, `ips[] {ip,label,is_vpn,preferred}`,
`devices[] {id,name,online,listening_audio,…}`, `settings {allow_audio,run_as_admin,tray_hint_shown}`, `notice`
