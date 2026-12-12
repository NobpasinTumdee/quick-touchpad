# Quick Touchpad — Protocol (version 3)

เอกสารนี้คือสัญญาระหว่าง server (`src/server/`, `src/protocol.rs`, `src/crypto.rs`) กับหน้าเว็บ
(`web/app.js`, `web/qt-crypto.js`, `web/audio.js`)
**แก้ protocol ต้องแก้ครบชุด:** `protocol.rs`/`crypto.rs` + unit test + test vector (`tests/vectors/crypto-v3.json`)
+ เอกสารนี้ + `app.js` / `qt-crypto.js` / `kbd-core.js` (เสียง: `server/audio.rs` + `web/audio.js`)

- protocol version ปัจจุบัน: **3** (ส่งใน `GET /api/info` และข้อความ `hello`)
  - v2 (0.3.0): เพิ่มคีย์บอร์ด `0x10–0x12`
  - v3 (0.4.0): จับคู่ด้วย X25519 + พิสูจน์ secret ทั้งสองฝ่าย, ยืนยันตัวตนแบบ challenge, เข้ารหัสทุกข้อความ
    (XSalsa20-Poly1305) — **ไม่เข้ากันกับ v2**: มือถือ v0.3 ได้ 4001 แล้วต้องจับคู่ใหม่ 1 ครั้ง
- primitive ที่ใช้ (ห้ามเพิ่มเอง): X25519, HMAC-SHA512 (RFC 2104), XSalsa20-Poly1305 (`crypto_secretbox` / `nacl.secretbox`)
- base64url = RFC 4648 §5 **ไม่มี padding**; `‖` = ต่อไบต์; ข้อความ ASCII ใน HMAC ไม่มีตัวปิดท้าย

## ด่านตรวจของทุก request (`src/server/guard.rs`)

1. **IP ต้นทาง**: loopback หรือ private (`10/8`, `172.16/12`, `192.168/16`, `169.254/16`) ที่อยู่ใน subnet ของ interface
   ใด interface หนึ่ง; `100.64/10` เฉพาะเมื่อเครื่องมี interface ในช่วงนั้น (Tailscale); มี interface `/32` (VPN)
   → ผ่อนเป็น "ช่วง private" — อื่นๆ `403` (เว้นแต่ `allow_public_ips: true` ใน `data.json`)
2. **`Host`** ต้องเป็น IP ของเครื่องนี้ / loopback / `localhost` / `<COMPUTERNAME>.local` (ไม่สนตัวพิมพ์)
   และพอร์ตต้องตรง → ไม่งั้น `403` (กัน DNS rebinding)
3. **`Origin`** ต้องเท่ากับ `http://<Host>` สำหรับ WebSocket upgrade และ `POST /api/*` (ไม่มี = `403`);
   `/local/*` ห้ามมี `Origin` เลย
4. `/ws`, `/audio`, `/api/pair/*` จากเครื่องนี้เอง (loopback / IP ของเครื่อง / subnet ของ adapter เสมือน
   WSL·Hyper-V·Docker·VirtualBox·VMware) → `403` เว้นแต่รันด้วย `--allow-local` (หรือ `--dry-run`)
5. ทุกคำตอบมี `Content-Security-Policy` (`default-src 'self'`, `connect-src 'self' ws://<Host>`,
   `frame-ancestors 'none'`, …), `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`

ขีดจำกัด: TCP connection พร้อมกัน ≤ 64 (เกิน → ปิดทันที), header ต้องครบใน 10 วินาที, request ต้องเสร็จใน 35 วินาที
(ไม่นับ WebSocket หลัง upgrade), ไม่มี keep-alive, body ของ `/api/*` ≤ 1 KB (`413`)

## HTTP API

| Method | Path | ผลลัพธ์ |
|---|---|---|
| GET | `/` (`/index.html`) | หน้าเว็บ (`Cache-Control: no-cache`) |
| GET | `/vendor/nacl-fast.js`, `/qt-crypto.js`, `/kbd-core.js`, `/audio.js`, `/app.js`, `/style.css`, `/manifest.webmanifest` | static (`no-cache`) — โหลดตามลำดับนี้ |
| GET | `/icon.png` | ไอคอน 180×180 (`max-age=86400`) |
| GET | `/api/info` | `{ "name": "<COMPUTERNAME>", "version": "0.4.0", "protocol": 3 }` |
| POST | `/api/pair/start`, `/api/pair/finish` | จับคู่ (ดูด้านล่าง) |
| GET | `/ws?d=<device_id>` | WebSocket (เมาส์ + คีย์บอร์ด) |
| GET | `/audio?d=<device_id>` | WebSocket (เสียงจาก PC) |
| * | `/local/*` | API ภายในเครื่องสำหรับโปรเซสหน้าต่าง — ดู "Local control API" |

## การจับคู่

**รับการจับคู่เฉพาะตอนหน้าต่าง Quick Touchpad บน PC เปิดอยู่** (หรือรันแบบ `--headless`) — ไม่งั้น `423 pairing_closed`

secret `S` ที่มือถือรู้จากทางอื่น (ไม่ผ่านเครือข่าย):
- **QR** (`mode: "qr"`): 16 ไบต์สุ่ม ใน URL ของ QR `http://<ip>:<port>/#p=<base64url 22 ตัว>` (อยู่หลัง `#` → ไม่ถูกส่งถึง server)
- **PIN** (`mode: "pin"`): PIN 4 หลัก เป็นไบต์ UTF-8 (`"1234"`)
- PIN และ QR secret ใช้ได้ครั้งเดียว และถูกสร้างใหม่**พร้อมกัน**ทุกครั้งที่จับคู่สำเร็จ / กด "สร้าง PIN ใหม่";
  ผิดรวมกัน 5 ครั้ง (ทั้งสองแบบ) → ล็อกจนกด "สร้าง PIN ใหม่"

```
มือถือ                                                   PC
cpk, csk = X25519 keypair ใหม่
POST /api/pair/start {cpk}                      ──►      spk, ssk = X25519 keypair ใหม่, sn = 16 ไบต์สุ่ม
                                                ◄──      {pair_id, spk, sn}     (เก็บ 60 วินาที, ≤ 8 รายการ)
T       = "qt-pair-v3" ‖ cpk ‖ spk ‖ sn
shared  = X25519(csk, spk)                               shared = X25519(ssk, cpk)
proof_c = HMAC(S, "client" ‖ T)
POST /api/pair/finish {pair_id, mode, proof_c}  ──►      ตรวจ proof_c (constant-time) — ผิด = ผิด 1 ครั้ง
                                                         K = HMAC(shared, "device-key" ‖ T)[0..32] → data.json (DPAPI)
                                                ◄──      {device_id, proof_s = HMAC(S, "server" ‖ T), pc_name}
ตรวจ proof_s — ผิด → ทิ้งทุกอย่าง ไม่บันทึก
K = HMAC(shared, "device-key" ‖ T)[0..32] → localStorage
```

- `pair_id` หนึ่งตัวลอง `finish` ได้ครั้งเดียว (ผิดแล้วต้อง `start` ใหม่); public key เป็นศูนย์หลัง X25519 (low-order) → `400`
- `HMAC` = HMAC-SHA512 ทั้งเอกสาร

### `POST /api/pair/start`

Request: `{ "cpk": "<base64url 32 ไบต์>" }`

| Status | Body | ความหมาย |
|---|---|---|
| 200 | `{ "pair_id": "<16 hex>", "spk": "<b64url 32>", "sn": "<b64url 16>" }` | เริ่มแล้ว (อายุ 60 วินาที) |
| 400 | `{ "error": "bad_request" }` | JSON/ความยาวผิด หรือ key low-order (ไม่นับเป็นครั้งที่ผิด) |
| 423 | `{ "error": "pairing_closed" }` | หน้าต่างบน PC ไม่ได้เปิด → มือถือแสดง "เปิดหน้าต่าง Quick Touchpad บน PC ก่อน" |
| 423 | `{ "error": "locked" }` | ผิดครบ 5 ครั้ง — ต้องกด "สร้าง PIN ใหม่" บน PC |
| 500 | `{ "error": "internal" }` | OS RNG ใช้ไม่ได้ |

### `POST /api/pair/finish`

Request: `{ "pair_id": "...", "mode": "qr" | "pin", "proof_c": "<b64url 64>" }`

| Status | Body | ความหมาย |
|---|---|---|
| 200 | `{ "device_id": "<8 hex>", "proof_s": "<b64url 64>", "pc_name": "..." }` | สำเร็จ — PIN และ QR เดิมใช้ไม่ได้อีก |
| 401 | `{ "error": "wrong_secret", "attempts_left": n }` | proof ผิด (ตอบหลังหน่วง 800 ms) |
| 423 | `{ "error": "locked" }` / `{ "error": "pairing_closed" }` | ล็อก (หน่วง 800 ms) / หน้าต่างปิดไปแล้ว |
| 410 | `{ "error": "expired" }` | `pair_id` ไม่มี / หมดอายุ / ใช้ไปแล้ว — เริ่มใหม่ (ไม่นับ) |
| 400 | `{ "error": "bad_request" }` | JSON / mode / ความยาวผิด (ไม่นับ) |

ชื่ออุปกรณ์มาจาก `User-Agent`: `iPhone` / `iPad` / `Android` / `มือถือ` (ซ้ำ → `iPhone 2`, …)

**ข้อจำกัดของโหมด PIN:** PIN มีแค่ 10 000 แบบ
- คนที่**แค่ดักฟัง**: ได้ `T` และ `proof_c` → ลองทุก PIN แบบ offline ได้ PIN (ซึ่งใช้ไปแล้ว) แต่**ไม่ได้ `K`**
  (ต้องมี secret key ของ X25519 ฝั่งใดฝั่งหนึ่ง)
- คนที่**แทรกกลางทาง (active MITM) ตอนจับคู่ด้วย PIN**: สลับ public key ของตัวเองเข้าไป แล้วลอง PIN จาก `proof_c`
  ของมือถือแบบ offline (เสี้ยววินาที) จากนั้นจับคู่กับ PC ด้วย PIN นั้นและตอบ `proof_s` ให้มือถือได้ → **ควบคุม session ได้**
- โหมด **QR** ใช้ secret 128 บิตที่เดาไม่ได้ → MITM ทำแบบนี้ไม่ได้ — **แนะนำ QR**; ใช้ PIN เมื่อสแกนไม่ได้และเครือข่ายไว้ใจได้
  (รายละเอียดใน `docs/SECURITY.md`)

## ยืนยันตัวตนและเข้ารหัสของ `/ws` และ `/audio` (`src/server/secure.rs`)

```
มือถือ                                            PC
GET /ws?d=<device_id>   (Origin ถูกต้อง)   ──►    device id ไม่รู้จัก → Close 4001 (ไม่มี challenge)
                                           ◄──    text {"type":"challenge","sn":"<b64url 16>"}
cn = 16 ไบต์สุ่ม
mac = HMAC(K, "auth" ‖ channel ‖ sn ‖ cn)
text {"type":"auth","cn":…,"mac":"<b64url 64>"}  ──►  ตรวจ mac — ผิด → Close 4001
                                                      ไม่ตอบใน 5 วินาที / รูปแบบผิด → ปิดเฉยๆ (ไม่ใช่ 4001)
Ks = HMAC(K, "session" ‖ channel ‖ sn ‖ cn)[0..32]   (ทั้งสองฝั่ง)
                                           ◄──    secretbox: {"type":"hello",…} / {"type":"format"|"ready",…}
```

- `channel` = `"ws"` หรือ `"audio"` (กุญแจของสอง channel ต่างกัน — สลับข้อความข้าม channel ไม่ได้)
- หลังจากนั้น**ทุกข้อความ** (ทั้งสองทิศ) เป็น binary = `secretbox(plaintext, nonce, Ks)` = `tag(16) ‖ ciphertext`
  - `nonce` (24 ไบต์) = `[ทิศทาง 1 ไบต์][0 × 15][counter u64 LE]` — client→server `0x01`, server→client `0x02`
  - counter ของแต่ละทิศเริ่มที่ 0 เพิ่มทีละ 1 **ไม่ส่งในข้อความ** → ข้อความหาย/ซ้ำ/สลับ = ถอดไม่ผ่าน
  - plaintext ไบต์แรก: `0x00` = ข้อความ binary ของ protocol (ตามตารางด้านล่าง), `0x01` = JSON UTF-8
- ถอดไม่ผ่าน (ถูกแก้ / ส่งซ้ำ / ข้าม / text frame หลังยืนยัน) → server ปิดด้วย **4002**, client ทิ้ง connection แล้วต่อใหม่
- ข้อความแรกที่เข้ารหัสจาก server (`hello` / `format` / `ready`) พิสูจน์ว่า server รู้ `K` — client ถือว่าเชื่อมต่อเมื่อถอดผ่าน
- อุปกรณ์ถูกลบจาก PC → server ส่ง JSON (เข้ารหัส) `{"type":"unpaired"}` แล้วปิด 4001; client **ลบกุญแจเฉพาะเมื่อได้ข้อความนี้**
  (close 4001 อย่างเดียวปลอมได้ → ไปหน้าจับคู่แต่เก็บกุญแจไว้ — ดู SECURITY.md ข้อ 10)
- connection ที่ยังไม่ยืนยันตัวตน: รวมไม่เกิน 4 / IP ละไม่เกิน 2 (เกิน → `503` ก่อน upgrade)
- test vector ข้ามภาษา: `tests/vectors/crypto-v3.json` (สร้างจาก Rust, ตรวจทั้ง `cargo test` และ `node --test`)

## WebSocket `/ws`

- `binaryType = "arraybuffer"`, ขนาดข้อความ/frame สูงสุด 1 KB, ≤ 8 connection (เกิน → `503` ก่อน upgrade)
- JSON จาก server (เข้ารหัส):
  - `{"type":"hello","protocol":3,"pc_name":"...","keyboard":true,"paused":false}` — หลังยืนยันตัวตน
  - `{"type":"state", …field เดียวกับ hello}` — เมื่อ PC เปลี่ยน "อนุญาตคีย์บอร์ด" / "หยุดรับคำสั่งชั่วคราว"
    - `keyboard: false` → มือถือซ่อน ⌨ และ server ignore `0x10–0x12`
    - `paused: true` → มือถือแสดง "PC หยุดรับคำสั่งชั่วคราว", server ทิ้ง input ทั้งหมด (ping ยังตอบ)
      และปล่อยทุกปุ่ม/คีย์ที่ค้างทันที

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
| `0x10` | C→S | `len:u16, utf8[len]` | พิมพ์ข้อความ Unicode — `len` 1–512 ไบต์ (ยาวกว่านี้ client แบ่งส่งโดยไม่ตัดกลาง code point); LF = Enter, TAB = Tab, CR ข้าม |
| `0x11` | C→S | `hid:u8, down:u8` | กด (`down≠0`) / ปล่อยปุ่มค้าง เช่นล็อก Alt แล้วกด Tab หลายครั้ง |
| `0x12` | C→S | `mods:u8, hid:u8` | กดปุ่มหนึ่งครั้งพร้อม modifier แบบ atomic — bit0=Ctrl bit1=Shift bit2=Alt bit3=Win (bit อื่นถูกตัด) |

ทิศของ scroll ตรงกับ Windows: `dy > 0` = หมุนล้อขึ้น (ดูเนื้อหาด้านบน), `dx > 0` = เลื่อนไปทางขวา
(การกลับทิศ "เลื่อนแบบธรรมชาติ" ทำที่ client)

**ช่วงที่จองไว้ (ห้ามใช้ตอนนี้):** `0x13–0x1F` คีย์บอร์ด, `0x20–0x2F` media/ระบบ, `0x30+` สำรอง

### คีย์บอร์ด

- ปุ่มใช้รหัส **USB HID Usage ID** (Keyboard page `0x07`) — ไม่ผูกกับ OS; backend แต่ละ OS แปลงเอง
  (Windows: `src/input/windows.rs::hid_to_vk`, รายการกลาง: `src/keys.rs::KEYS`, ฝั่งเว็บ: `web/kbd-core.js`)
- `0x10` ส่งเป็น Unicode ทีละ UTF-16 code unit (`KEYEVENTF_UNICODE`) → ตัวอักษรบน PC ตรงกับมือถือ
  **ไม่ว่า PC ตั้งภาษาอะไรไว้**; server พิมพ์เป็นชุดละ ~32 code unit พัก 2 ms ระหว่างชุด
- `0x12`: กด mods (Ctrl → Shift → Alt → Win) → กด/ปล่อยปุ่ม → ปล่อย mods ย้อนลำดับ ใน `SendInput` ครั้งเดียว (ไม่มี modifier ค้าง)
- UTF-8 เสีย / ยาวเกิน 512 / `len` = 0 / `len` ยาวกว่าข้อมูล / HID ไม่รู้จัก → **ignore** (ไม่ตัดการเชื่อมต่อ)
- connection ปิด → server ปล่อยทุกปุ่มที่ connection นั้นกดค้างด้วย `0x11` (เหมือนปุ่มเมาส์)
- ลำดับ: input ทั้งเมาส์และคีย์บอร์ดของทุก connection ผ่าน worker thread เดียว (คิวมีขอบเขต) → ทำตามลำดับที่ส่งมาเสมอ

ตาราง HID ที่รองรับ (ค่าอื่น ignore):

| HID | ปุ่ม | HID | ปุ่ม |
|---|---|---|---|
| `0x04`–`0x1D` | A–Z | `0x3A`–`0x45` | F1–F12 |
| `0x1E`–`0x26` | 1–9 | `0x46` | PrintScreen |
| `0x27` | 0 | `0x47` | ScrollLock |
| `0x28` | Enter | `0x48` | Pause |
| `0x29` | Escape | `0x49` | Insert |
| `0x2A` | Backspace | `0x4A` | Home |
| `0x2B` | Tab | `0x4B` | PageUp |
| `0x2C` | Space | `0x4C` | Delete |
| `0x2D` | `-` `_` | `0x4D` | End |
| `0x2E` | `=` `+` | `0x4E` | PageDown |
| `0x2F` | `[` `{` | `0x4F` | ArrowRight |
| `0x30` | `]` `}` | `0x50` | ArrowLeft |
| `0x31` | `\` `\|` | `0x51` | ArrowDown |
| `0x33` | `;` `:` | `0x52` | ArrowUp |
| `0x34` | `'` `"` | `0x65` | ContextMenu (Menu) |
| `0x35` | `` ` `` `~` | `0xE0` / `0xE4` | Ctrl ซ้าย / ขวา |
| `0x36` | `,` `<` | `0xE1` / `0xE5` | Shift ซ้าย / ขวา |
| `0x37` | `.` `>` | `0xE2` / `0xE6` | Alt ซ้าย / ขวา (AltGr) |
| `0x38` | `/` `?` | `0xE3` / `0xE7` | Win ซ้าย / ขวา |
| `0x39` | CapsLock | | |

(`0x32` Non-US `#` และปุ่ม numpad ยังไม่รองรับ) ปุ่มที่ Windows ต้องตั้ง `KEYEVENTF_EXTENDEDKEY`:
ลูกศร, Home/End, PageUp/PageDown, Insert/Delete, Ctrl/Alt ขวา, Win, Menu, PrintScreen

### กติกา forward-compat (server)

- type ที่ไม่รู้จัก → ignore (ไม่ตัดการเชื่อมต่อ)
- payload สั้นกว่าที่กำหนด / btn ไม่รู้จัก → ignore
- payload ยาวกว่าที่กำหนด → อ่านเฉพาะส่วนที่รู้จัก (เวอร์ชันหน้าต่อท้าย field ได้) — `0x10` อ่านตาม `len`
- JSON จาก client (tag `0x01`) / plaintext tag ที่ไม่รู้จัก → ignore (แต่นับเป็น activity)

### Close codes

| Code | Reason | ความหมาย / สิ่งที่ client ทำ |
|---|---|---|
| 1001 | `shutdown` | ปิดโปรแกรมบน PC → reconnect แบบ backoff ตามปกติ |
| 4001 | `unpaired` | device id ไม่รู้จัก / MAC ผิด / อุปกรณ์ถูกลบจาก PC (ปิดภายใน 1 วินาที) / มือถือ v0.3 (`?t=`) → ล้างข้อมูลจับคู่ กลับหน้าจับคู่ |
| 4002 | `decrypt_failed` | ถอดรหัสข้อความไม่ผ่าน (ถูกแก้/ส่งซ้ำ/ข้าม) → ต่อใหม่ (ไม่ลบการจับคู่) |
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

- URL: `ws://<host>:<port>/audio?d=<device_id>`, `binaryType = "arraybuffer"`
- ผู้ฟังพร้อมกันสูงสุด **4** connection (เกิน → HTTP 503 ก่อน upgrade)
- ยืนยันตัวตนแบบเดียวกับ `/ws` (channel `"audio"`): ผิด → **4001**; ผ่านแต่ PC ปิดการส่งเสียง → **4003**
- ทุกข้อความด้านล่างเข้ารหัส (JSON = tag `0x01`, frame/pong = tag `0x00`)
- PC เริ่มจับเสียง (WASAPI loopback ของลำโพงหลัก) เมื่อมีผู้ฟังคนแรก และหยุด 2 วินาทีหลังผู้ฟังคนสุดท้ายออก

### Server → Client

0. **JSON** `{"type":"ready"}` — ข้อความแรก ถ้ายังไม่มี format (PC เพิ่งเริ่มจับเสียง)
1. **JSON** (ก่อน frame แรกเสมอ และส่งซ้ำเมื่อ format เปลี่ยน เช่นเปลี่ยนลำโพง หรือหลัง client ตามไม่ทัน):
   ```json
   {"type":"format","sample_rate":48000,"channels":2,"codec":"s16le","frame_ms":20}
   ```
   `sample_rate` = rate เดิมของอุปกรณ์ (ไม่ resample, เช่น 44100 / 48000 / 96000)
2. **binary** frame (tag `0x00`): `[seq:u32 LE][pcm]` — pcm = s16le stereo interleaved (L R L R …) ยาว `frame_ms`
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

`1001` ปิดโปรแกรม, `4001` ไม่ได้จับคู่/ถูกลบ, `4002` ถอดรหัสไม่ผ่าน, `4003` PC ปิดการส่งเสียง (ส่งให้ connection ที่เปิดอยู่ทันทีเมื่อปิด setting)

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
| POST | `/local/settings` | `{"allow_audio":bool?, "allow_keyboard":bool?, "run_as_admin":bool?, "auto_update_check":bool?}` (field ไหนไม่ส่ง = ไม่เปลี่ยน) | `204` |
| POST | `/local/action` | `{"SetPaused":bool}` · `"SkipUpdate"` · `{"Command":<AppCommand>}` | `204` (รูปแบบผิด `400`) |
| POST | `/local/dismiss-notice` | – | `204` ปิดข้อความแจ้งเตือน |
| POST | `/local/restart-elevated` | – | `202` โปรเซสหลักเปิดตัวเองใหม่แบบ Admin (UAC) |
| POST | `/local/quit` | – | `202` ปิดโปรแกรม |
| POST | `/local/show` | – | `200` + header `X-Quick-Touchpad: 1` — เปิด/นำหน้าต่างขึ้นมา (ไม่ต้องใช้ secret; ใช้ตอนเปิด exe ซ้ำ) |

`AppCommand` ที่ส่งผ่าน `/local/action` ได้: `{"SetAutostart":bool}`, `"RefreshAutostart"`, `"CheckUpdate"`,
`"InstallUpdate"` (ติดตั้งเฉพาะเมื่อผู้ใช้กด — ไม่มีทางอื่นที่สั่งติดตั้ง), `"OpenReleasePage"` — ทั้งหมดถูกส่งต่อไปทำบน main thread

Snapshot (field หลัก): `version`, `app_version`, `pc_name`, `elevated`, `server_status`, `port`, `pin`, `qr_secret`,
`pairing_open`, `paused`, `locked`, `attempts_left`, `preferred_ip`, `ips[] {ip,label,is_vpn,preferred,dhcp,public_network}`,
`devices[] {id,name,online,listening_audio,…}`, `settings {allow_audio,allow_keyboard,run_as_admin,auto_update_check}`, `notice`,
`autostart {installed,enabled,disabled_by_windows,busy}`, `update {checking,working,checked,available,release_url,error,portable}`,
`mdns_ok` (`<pc_name>.local` resolve เป็น IP ของเครื่องนี้ได้ — ทดสอบตอนหน้าต่างเปิด)

`dhcp` / `public_network` / `mdns_ok` อ่านเฉพาะตอนหน้าต่างเปิด (ทุก ~1 นาที, PowerShell `Get-NetConnectionProfile` /
`Get-NetIPInterface` ด้วย path เต็มใน System32) — ตอนอยู่ใน tray ไม่มีงานเบื้องหลัง
