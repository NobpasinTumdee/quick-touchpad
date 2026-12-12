# CLAUDE.md — Quick Touchpad (คู่มือนักพัฒนา / Claude Code session ถัดไป)

## จุดประสงค์
โปรแกรม Windows (Rust, exe ไฟล์เดียว) ที่ทำให้มือถือเป็น touchpad + คีย์บอร์ด (+ ลำโพงของเสียง PC) ผ่านหน้าเว็บ
มือถือไม่ต้องลงแอป แค่อยู่ network เดียวกัน (LAN / Tailscale / ZeroTier / WireGuard)

ลำดับความสำคัญเวลาตัดสินใจ: **ปลอดภัย > เสถียร > เบา > ใช้ง่าย > พัฒนาต่อง่าย**
แก้อะไรที่เกี่ยวกับเครือข่าย / การจับคู่ / การอัปเดต / สิทธิ์ admin → อัปเดต `docs/SECURITY.md` ด้วยเสมอ
spec ไม่ครบ/ขัดกัน → เลือกทางที่เรียบง่ายและเสถียรกว่า แล้วจดไว้ในหัวข้อ "Decisions"

## สถาปัตยกรรม

### Process model (v0.2)

```
 quick-touchpad.exe            (โปรเซสหลัก "Main" — ไม่มี args)
  ├─ main thread: tray (Win32 message loop, tray.rs)   ◄── PostMessage จาก server (TrayPoster)
  ├─ thread "server": tokio current_thread + axum      /ws, /audio, /api/*, /local/*
  ├─ thread "qt-audio": WASAPI loopback (เฉพาะตอนมีผู้ฟัง)
  └─ spawn ──► quick-touchpad.exe --window             (โปรเซสหน้าต่าง — eframe)
               อยู่ใน Job Object (KILL_ON_JOB_CLOSE): Main ตาย → หน้าต่างตายตาม
               คุยกับ Main ผ่าน HTTP loopback /local/* (secret ทาง env QT_CONTROL_SECRET/QT_CONTROL_PORT)
               ย่อ/ปิดหน้าต่าง = จบโปรเซส (คืนแรม) — Main อยู่ใน tray ต่อ

 quick-touchpad.exe --headless  server + audio อย่างเดียว (ไม่มี tray / หน้าต่าง) — จับคู่ได้ตลอด (ไม่มีหน้าต่าง)

 โหมดตัวช่วย (ไม่แตะ data.json, ไม่เปิด server — `run_helper_mode` ใน main.rs):
   --quit-running                     set event `Local\QuickTouchpad.Quit` แล้วรอ mutex ของโปรเซสหลักว่าง (ตัวติดตั้งใช้)
   --uninstall-cleanup                ลบ Run key + task ของเรา (ตัวถอนการติดตั้งใช้, elevated)
   --configure-autostart <task|off> --sid <SID>   สร้าง/ลบ task แบบ Highest (elevated ผ่าน runas)
   --apply-update <dir> <ver> <normal|admin>      ตัวอัปเดตขั้นที่ 1 (elevated) — ดู `update.rs`
   --run-update <ver> <normal|admin>              ขั้นที่ 2 รันจาก {app}\update\qt-update-helper.exe
```

เหตุผลที่แยกโปรเซส: eframe/OpenGL กินแรม ~40–80 MB ตลอดเวลาแม้ซ่อนหน้าต่าง → ปิดโปรเซสทิ้งตอนไม่ใช้
และหน้าต่าง crash ไม่พา server ล้ม

```
            ┌───────────── AppState (state.rs) ─────────────┐
 tray.rs ───┤ snapshot(), regenerate_pin(), remove_device() │──── server/
 main.rs    │ set_repaint(callback)  ◄── notify ────────────│ (axum)
            │ version: watch (long-poll /local/state)       │
            │ devices_rev / shutdown / window_open: watch   │
            └───────────────────────────────────────────────┘
   server/ws.rs ──► input::worker::InputQueue (bounded, thread "qt-input" เดียว)
                     └─► input::InputBackend (trait) ─┬─ windows.rs (SendInput)
                                                      └─ log.rs (--dry-run / non-Windows)
   server/audio.rs ◄── audio::AudioHub (broadcast) ◄── audio::AudioSource (trait) ─┬─ wasapi_source.rs
                                                                                   └─ Unsupported (non-Windows)
   gui/ (โปรเซส --window) ──► gui::Controller (trait) ──► client.rs (ureq) ──► /local/*
```

### Audio pipeline

```
WASAPI loopback (shared, polling 10 ms, mix format f32 หรือ autoconvert)
  → convert.rs: downmix (5.1/7.1 → stereo, ตัด LFE, −3 dB center/surround แล้ว normalize), mono → 2 ช่อง, f32 → i16 (clamp)
  → frame.rs: Framer ตัด 20 ms [seq:u32 LE][pcm s16le]  (gap() ทิ้งเศษ — ไม่ส่ง frame เงียบ)
  → AudioHub: broadcast ความจุ 10 frame (ตามไม่ทัน = Lagged → ข้าม), format ล่าสุดเก็บไว้ส่งให้ผู้ฟังใหม่
  → server/audio.rs: session ต่อมือถือ (send timeout 3 s, write buffer ≤ 64 KB)
  → web/audio.js: AudioBufferSourceNode นัดเวลา + jitter buffer (preroll / drop)
```
- capture thread เริ่มเมื่อผู้ฟังคนแรกเข้ามา, หยุด 2 วินาทีหลังคนสุดท้ายออก (`AUDIO_IDLE_GRACE`)
- error → backoff 0.5 → 5 วินาที; panic → `catch_unwind` แล้วเริ่มใหม่แบบ backoff (supervisor ใน `audio/mod.rs`)
- default device เปลี่ยน → `capture()` คืน `Ok` → เปิดใหม่ทันที (เช็กทุก 500 ms) → format ใหม่ถูกส่งถ้า rate เปลี่ยน

### คีย์บอร์ด (v0.3)

```
มือถือ: <textarea> ซ่อน (พิมพ์สด) / textarea ที่มองเห็น (พิมพ์แล้วส่ง) + toolbar
  web/kbd-core.js (pure, มีเทสต์ node):  LiveTyper (diff ก่อน/หลังทุก `input`, sentinel), splitUtf8,
                                          charToHid (US + เกษมณี), keyNameToHid, encode 0x10/0x11/0x12
  web/app.js `kbd`: DOM — focus/blur, visualViewport, sticky modifier, auto-repeat, โหมด
        │ /ws  0x10 ข้อความ · 0x11 ปุ่มค้าง · 0x12 ปุ่ม+mods
        ▼
server/ws.rs ── HeldInputs (จำปุ่มเมาส์/คีย์ที่ค้าง → ReleaseAll ตอนปิด) ──► InputQueue ──► worker thread
  input/plan.rs (pure): ข้อความ → ชุด KeyEvent (≤32 unit/ชุด, \n→Enter), key_tap → ลำดับ mods/ปุ่ม
  input/windows.rs: KeyEvent → INPUT (KEYEVENTF_UNICODE / hid_to_vk + wScan + EXTENDEDKEY), พัก 2 ms ระหว่างชุด
```
- **โหมดพิมพ์สด:** ไม่พึ่ง `keydown` (มือถือส่ง `Unidentified`/229) — เทียบค่าในช่องก่อน/หลังทุก `input` เป็น code point
  → Backspace × (ตัวที่หาย) + ข้อความส่วนที่เพิ่ม (รองรับ autocorrect / composition ที่แก้คำย้อนหลัง)
  - ช่องมี sentinel (`KBD_CFG.SENTINEL`) เสมอ: Android ไม่ส่ง `input` เมื่อลบในช่องว่าง; sentinel ถูกลบ → ส่ง Backspace แล้วเติมกลับ
  - ห้ามแก้ค่าในช่องระหว่าง composing; รีเซ็ตเฉพาะหลัง composition / Enter / ว่าง 3 s / ยาวเกิน 200 ตัว
  - caret ล็อกไว้ท้ายสุด; Enter = `beforeinput` (`insertLineBreak`) → ส่งปุ่ม Enter + `preventDefault`
- **Input worker:** ทุก input (เมาส์+คีย์บอร์ด ทุก connection) ผ่านคิวเดียว → ลำดับถูกเสมอ; คิวเต็ม → session `await` (backpressure);
  `Move` ที่ต่อกันในคิวถูกรวม; backend panic → `catch_unwind` แล้วทำต่อ
- เพิ่มปุ่มใหม่: `src/keys.rs::KEYS` + `hid_to_vk` (มีเทสต์ว่าครบ) + `web/kbd-core.js` + ตาราง HID ใน `docs/PROTOCOL.md`

### Local control API (`/local/*`, ดูรายละเอียดใน `docs/PROTOCOL.md`)
- loopback เท่านั้น, มี `Origin` → 403, ไม่มี CORS, `X-QT-Secret` constant-time (ยกเว้น `/local/show`)
- `/local/state?since=` long-poll ผ่าน `AppState::subscribe_version()` (สูงสุด 25 s)
- คำสั่งที่ต้องทำบน main thread (restart-elevated, quit, show) → `CommandFn` → `TrayPoster` → message loop
- Main refresh รายการ IP ทุก 5 วินาที **เฉพาะตอนมีหน้าต่างเปิด** (`window_open` watch)

| โมดูล | หน้าที่ |
|---|---|
| `main.rs` | args (`--window`, `--headless`, `--minimized`, `--wait-pid`, `--dry-run`), โหลด store, เลือกโหมด, ลำดับ shutdown |
| `lib.rs` | ประกาศโมดูล (แยก lib เพื่อให้ `tests/` ใช้ได้) |
| `config.rs` | ค่าคงที่ทั้งหมด (port, PIN, limits, timeouts, audio, ขนาด GUI, ไอคอน) |
| `i18n.rs` | ข้อความ UI ฝั่ง PC (`TH` ค่าเริ่มต้น, `EN` เตรียมไว้) + `fill()` |
| `state.rs` | `AppState` ที่ server/tray ใช้ร่วมกัน, RAII guard (`WsSlot`, `OnlineGuard`, `AudioSlot`, `ListeningGuard`) |
| `control.rs` | ชนิดข้อมูลที่ข้ามโปรเซส: `Snapshot`, `SettingsPatch`, `AppCommand`, `Notice`, ชื่อ header/env |
| `store.rs` | `data.json`: atomic write, สำรองไฟล์เสีย, `migrate()` ตาม `schema_version` (v2: `settings`) |
| `pairing.rs` | PIN + QR secret (ครั้งเดียว/ล็อก/หมุนเมื่อจับคู่ค้าง), session `pair/start`→`finish`, constant-time compare, ชื่ออุปกรณ์จาก UA |
| `crypto.rs` | Protocol v3 (pure): transcript, proof, K, auth MAC, Ks, `SessionCipher` (secretbox + counter) — ตรงกับ `web/qt-crypto.js` |
| `dpapi.rs` | `CryptProtectData`/`Unprotect` (CurrentUser + entropy) สำหรับกุญแจใน `data.json` |
| `autostart.rs` | เปิดพร้อม Windows: Run key / Task Scheduler (XML, `schtasks` path เต็ม), `StartupApproved`, ตรวจว่าติดตั้งแล้ว |
| `reg.rs` | helper registry (อ่าน/เขียน/ลบค่าเดี่ยว) |
| `instance.rs` | mutex + event ของโปรเซสหลัก → `--quit-running` |
| `update.rs` | GitHub Releases (ureq + Schannel), minisign + SHA256SUMS, กัน downgrade, helper 2 ขั้นแบบ elevated |
| `protocol.rs` | binary protocol (pure, มี unit test) |
| `keys.rs` | รายการปุ่ม USB HID ที่รองรับ + bit ของ modifier (ไม่ผูก OS) |
| `netinfo.rs` | รายการ IPv4 + เรียงลำดับ + ตัวกรอง IP ต้นทาง (on-link / local / virtual), DHCP + ประเภทเครือข่าย (PowerShell), mDNS probe |
| `elevation.rs` | ตรวจ Admin (`TokenElevation`), เปิดใหม่ด้วย `runas`, `--wait-pid` |
| `winproc.rs` | spawn/kill โปรเซสหน้าต่าง + Job Object + นำหน้าต่างขึ้นหน้า, เจ้าของพอร์ต (S24), ล็อก exe ตัวเอง (S25) |
| `tray.rs` | ไอคอน tray (Win32 ล้วน): เมนู, tooltip, balloon, `TaskbarCreated`, เลือกไอคอนตาม DPI |
| `win.rs` | helper Win32 เล็กๆ (`wide()`, `OwnedHandle`) |
| `client.rs` | HTTP client (ureq) ของโปรเซสหน้าต่าง → `/local/*` |
| `audio/` | `AudioSource` trait, `AudioHub`, `convert.rs`, `frame.rs`, `wasapi_source.rs` |
| `server/mod.rs` | router, accept loop เอง (hyper: cap 64, header timeout), `SO_EXCLUSIVEADDRUSE`, bind (+ retry หลัง `--wait-pid`), `serve()` |
| `server/guard.rs` | middleware: IP ต้นทาง → Host allowlist → Origin → ปฏิเสธ local source → security headers (CSP) |
| `server/secure.rs` | handshake (challenge/auth) + `SecureSocket` (เข้ารหัส/ถอด, 4001/4002), งบ connection ที่ยังไม่ยืนยันตัวตน |
| `server/http.rs` | static files (ฝังใน exe), `/api/info`, `/api/pair` |
| `server/ws.rs` | session เมาส์: auth, hello, idle timeout, dispatch, ปล่อยปุ่มเมื่อปิด, close 1001 ตอน shutdown |
| `server/audio.rs` | session เสียง `/audio`: 4001/4003/1001, Lagged → ข้าม, send timeout |
| `server/local.rs` | `/local/*` + guard (loopback/Origin/secret) |
| `input/` | `InputBackend` trait + `WindowsBackend` + `LogBackend`, `plan.rs` (ข้อความ/ปุ่ม → KeyEvent, pure), `worker.rs` (คิว + thread เดียว) |
| `gui/` | eframe App (โปรเซส `--window`), `controller.rs` (trait `Controller` + HTTP), `fonts.rs`, `qr.rs` |
| `web/` | หน้าเว็บมือถือ (vanilla JS) — `app.js`, `kbd-core.js`, `audio.js`, `qt-crypto.js`, `vendor/nacl-fast.js` — ฝังเข้า exe ด้วย `include_str!` |
| `installer/` | สคริปต์ Inno Setup (`quick-touchpad.iss`) — ภาษาไทยถ้ามี `installer/Languages/Thai.isl` |
| `tools/sign/` | เครื่องมือผู้ดูแล (crate แยก ไม่เข้า exe): สร้างคีย์ / เซ็นไฟล์ด้วย minisign |
| `build.rs` | ฝัง `assets/icon.ico` เป็น resource ของ exe (สร้าง `.res` เอง ไม่ต้องใช้ rc/windres) |
| `tests/` | `server.rs` (guard, จับคู่, เข้ารหัส, เมาส์+คีย์บอร์ด, ลำดับ, latency), `local.rs` (local API), `audio.rs` (เสียง ด้วย sine source ปลอม), `crypto_vectors.rs` + `vectors/crypto-v3.json` (test vector ร่วมกับ JS), `vendor.rs` (SHA-256 ของไฟล์ vendor), `vectors/update/` (ลายเซ็นทดสอบ), `js/` (node --test) |

**ขอบเขต:** `gui` ห้าม import axum/tokio/`state` — คุยกับ Main ผ่าน `Controller` (HTTP) เท่านั้น;
`server` ห้าม import egui; `tray`/`main` คุยกับ server ผ่าน `AppState`
(`AppState` ใช้ `tokio::sync::watch` ซึ่งไม่ต้องมี runtime)

## Build / Test / Run

```sh
cargo run -- --headless --dry-run   # server + audio อย่างเดียว, ไม่ขยับเมาส์จริง (log event แทน)
cargo run                           # tray + หน้าต่าง (หน้าต่างเป็นโปรเซสลูก --window)
cargo run -- --minimized            # tray อย่างเดียว
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
node --test tests/js/                # เทสต์ของ web/kbd-core.js (Node 18+, ไม่ต้องใช้ npm)
cargo test --release --test server mouse_latency -- --nocapture   # วัด latency ของเมาส์ผ่าน input worker
cargo test -- --ignored sendinput   # เทสต์ SendInput จริง (ขยับ cursor จริง)
cargo test -- --ignored wasapi      # เปิด WASAPI loopback ของอุปกรณ์จริง 1 วินาที
powershell -File scripts/make-icon.ps1  # สร้าง assets/icon.ico ใหม่ (หลายขนาด) จาก assets/icon.png
cargo build --release               # target/release/quick-touchpad.exe
cargo run -- --headless --dry-run   # (+ จับคู่จากเบราว์เซอร์บน PC เครื่องเดียวกันได้ เพราะ --dry-run เปิด --allow-local)
powershell -ExecutionPolicy Bypass -File scripts/release.ps1   # ทดสอบ + build + ตัวติดตั้ง + SHA256SUMS + เซ็น + draft release
cargo run --release --manifest-path tools/sign/Cargo.toml -- sign <key> <file>   # เซ็นไฟล์ (minisign)
```

ทดสอบการอัปเดตกับ server ปลอม: debug build เท่านั้นที่อ่าน `QT_UPDATE_API=<url ของ JSON แบบ releases/latest>`
(release build ไม่มีโค้ดนี้เลย — `cfg(debug_assertions)`)

ทดสอบโดยไม่แตะข้อมูลจริง: ตั้ง `APPDATA` เป็นโฟลเดอร์ชั่วคราวก่อนรัน
(`data.json` อยู่ที่ `%APPDATA%\QuickTouchpad\`)

### Toolchain (windows-gnu)
เครื่องที่ใช้ `stable-x86_64-pc-windows-gnu` ต้องติดตั้ง llvm-dlltool ครั้งเดียว:
```powershell
powershell -ExecutionPolicy Bypass -File scripts/setup-windows-gnu.ps1
```
เหตุผล: crate รุ่นใหม่ใช้ raw-dylib ซึ่งต้องมี `dlltool`; ตัวที่ rustup แถมมาต้องใช้ `as` (ไม่มี)
และถ้าใช้ llvm-dlltool คู่กับ GNU ld จะได้ exe ที่ IAT ไม่ถูกเติม (crash ตอนเรียก Win32 API บางตัว)
→ `.cargo/config.toml` จึงสั่งลิงก์ด้วย `rust-lld` (มากับ rustup) สำหรับ target นี้เท่านั้น
toolchain MSVC ไม่ได้รับผลกระทบ

## กติกาการเขียนโค้ด
- **ห้าม `unwrap()` / `expect()` ใน runtime path** (ใช้ได้ในเทสต์) — Mutex poisoning → `unwrap_or_else(|e| e.into_inner())`
- คง `panic = "unwind"` — task ที่ panic ต้องไม่พาทั้งโปรแกรมล้ม
- ทุกอย่างต้องมีขอบเขต: ขนาดข้อความ, จำนวน connection, ขนาด body, จำนวนอุปกรณ์ — ห้ามคิว/buffer โตไม่จำกัด
- ห้าม log รัวๆ ใน hot path (move/scroll) — `LogBackend` รวม event แล้ว log วินาทีละครั้ง
- ข้อความ UI ฝั่ง PC อยู่ใน `src/i18n.rs` เท่านั้น / ฝั่งเว็บอยู่ใน `STRINGS` ของ `web/app.js`
- logic ฝั่งเว็บที่ไม่แตะ DOM ใส่ใน `web/kbd-core.js` (หรือไฟล์ pure แบบเดียวกัน) แล้วเขียนเทสต์ใน `tests/js/`
- ห้าม log เนื้อหาที่ผู้ใช้พิมพ์ (อาจเป็นรหัสผ่าน) — log ได้แค่ความยาว
- ค่าคงที่อยู่ใน `src/config.rs` และ `CFG` บนสุดของ `web/app.js`
- แก้ protocol ต้องอัปเดต `docs/PROTOCOL.md` เสมอ
- ปล่อยเวอร์ชัน: bump `version` ใน `Cargo.toml` + เขียน `CHANGELOG.md`
- callback `repaint` ถูกเรียกหลังปล่อย lock ของ `AppState` เสมอ — อย่าเรียก `notify()` ขณะถือ lock
- ไม่ repaint GUI ต่อเนื่อง: state เปลี่ยน → long-poll ตอบ → `request_repaint()`; timer เดียวคือ `request_repaint_after(5s)`
- thread ที่ทำงานยาว (audio capture) ต้องมี supervisor: `catch_unwind` + backoff — ห้าม panic แล้วเงียบหาย
- ข้อมูลที่ไหลต่อเนื่อง (เสียง) ใช้ `broadcast` ความจุคงที่ — ผู้รับช้าต้อง "ข้าม" ไม่ใช่ "สะสม"
- ไม่ส่งข้อมูลเมื่อไม่มีผู้ฟัง / ไม่มีเสียง — CPU ตอน idle ต้องใกล้ 0
- **ห้ามคิด primitive เข้ารหัสเอง** — ใช้ X25519, HMAC-SHA512, XSalsa20-Poly1305 (+ Ed25519 ของ minisign) เท่านั้น;
  แก้ `crypto.rs` ต้องแก้ `web/qt-crypto.js` คู่กันและสร้าง `tests/vectors/crypto-v3.json` ใหม่
- ห้าม log กุญแจ / proof / PIN (ยกเว้น headless ที่ตั้งใจพิมพ์ PIN) — `DeviceKey` Debug ไม่แสดงค่า
- โปรเซส elevated เรียกโปรแกรมระบบด้วย path เต็มจาก `GetSystemDirectoryW`/`GetWindowsDirectoryW` เท่านั้น (ไม่พึ่ง `PATH`)
- private key ของการเซ็นอัปเดตอยู่นอก repo เสมอ (`%USERPROFILE%\.quick-touchpad-signing\`), `*.key` อยู่ใน `.gitignore`

## ขั้นตอน: เพิ่มข้อความ protocol ใหม่
1. เลือก type จากช่วงที่จองไว้ (`0x13–0x1F` คีย์บอร์ด, `0x20–0x2F` media/ระบบ, `0x30+` อื่นๆ)
2. `src/protocol.rs`: เพิ่มค่าใน `msg_type`, variant ใน `ClientMsg`, แขนงใน `parse()` และ `encode()` (clamp ค่าตัวเลข)
3. เพิ่ม unit test: ข้อความปกติ, สั้นเกิน, clamp, roundtrip
4. ถ้าต้องการความสามารถใหม่จาก OS: เพิ่ม method ใน `InputBackend` แล้ว implement ทุก backend
   (`windows.rs`, `log.rs`, mock ใน `tests/*.rs` และ `input/worker.rs` tests)
5. `src/input/worker.rs::InputCmd` + `exec()` และ `src/server/ws.rs::dispatch` — ส่งเข้าคิวของ worker (ห้ามเรียก backend ตรงจาก session)
6. `docs/PROTOCOL.md` — ตาราง + คำอธิบาย
7. `web/app.js` — เพิ่มใน `MSG` และ `send` (คีย์บอร์ด: `web/kbd-core.js` + เทสต์ใน `tests/js/`)
8. ถ้าเปลี่ยนแบบไม่เข้ากันกับของเดิม: bump `PROTOCOL_VERSION` (`config.rs`) และ `CFG.PROTOCOL` (`app.js`)
   (เพิ่ม type ใหม่อย่างเดียวไม่ต้อง bump เพราะ server เก่า ignore type ที่ไม่รู้จัก)

## ขั้นตอน: เพิ่ม setting ใหม่
**ฝั่งมือถือ** (เก็บใน localStorage `qt.settings`):
1. `CFG.DEFAULT_SETTINGS` ใน `app.js` (ค่าเริ่มต้น — `loadSettings()` ตรวจชนิดข้อมูลให้เอง)
2. `STRINGS.th` / `STRINGS.en` — ชื่อ setting
3. `index.html` — แถวใหม่ใน `#settings` (`data-i18n`)
4. `initSettings()` — ผูก input ↔ `app.settings` (clamp ค่า) แล้วใช้งานในโค้ด

**ฝั่ง PC** (เก็บใน `data.json` → `settings`):
1. เพิ่ม field ใน `store::Settings` พร้อม `#[serde(default)]` / ค่าเริ่มต้นใน `Default` (ไฟล์เก่ายังอ่านได้ ไม่ต้อง bump schema)
2. ถ้าต้องแปลงรูปแบบข้อมูลเดิม: bump `SCHEMA_VERSION` และเพิ่มขั้นตอนใน `store::migrate()` + เทสต์
3. ถ้าหน้าต่างแก้ได้: เพิ่ม `Option<T>` ใน `control::SettingsPatch` + `apply()` (ส่งผ่าน `POST /local/settings`)
4. ใช้งานผ่าน `AppState::settings()` / `update_settings()` (persist + notify ให้เอง)
5. UI ใน `gui/mod.rs` (และเมนู tray ใน `main.rs` ถ้าต้องการ) + ข้อความใน `i18n.rs` (ทั้ง `TH` และ `EN`)

## ข้อจำกัดที่รู้แล้ว
- UIPI: ไม่ได้รันแบบ admin → คุมหน้าต่าง admin ไม่ได้ (มีปุ่มเปิดใหม่แบบ Admin); หน้าจอ UAC (secure desktop) คุมไม่ได้เลยไม่ว่าโหมดไหน
- localStorage ผูกกับ `host:port` → IP ของ PC เปลี่ยน = ต้องจับคู่ใหม่
- iOS: ไอคอนบนหน้าจอหลักมี storage แยกจาก Safari → ต้องจับคู่ซ้ำจากไอคอน
- หน้าเว็บส่งผ่าน http (ข้อความหลังจับคู่เข้ารหัสแล้ว แต่ active MITM แก้ `app.js` ได้ — ดู SECURITY.md) —
  PWA เต็มรูปแบบ / Wake Lock / Clipboard API ใช้ไม่ได้บน http
- GUI ต้องการ OpenGL 2+ (glow) — เครื่องที่ไม่มีจะได้ message box แนะนำ `--headless`
- เปิดหลาย instance ไม่ได้ (พอร์ตชน) — instance ที่สองตรวจว่าเจ้าของพอร์ตเป็น exe เดียวกัน แล้วเรียก `/local/show`
  (เปิดหน้าต่างเดิมแล้วออก) ถ้าไม่ใช่ → แสดงข้อความ "พอร์ตถูกใช้อยู่"
- `--quit-running` ใช้ชื่อใน `Local\` = เฉพาะ session ปัจจุบัน — ผู้ใช้อื่นที่เปิดโปรแกรมค้างไว้ (Fast User Switching) ตัวติดตั้งปิดให้ไม่ได้
- ถอนการติดตั้งด้วยบัญชี admin อื่น (over-the-shoulder UAC) → Run key ของผู้ใช้เดิมไม่ถูกลบ (task ถูกลบครบ)
- หลังอัปเดตแบบโหมดปกติ เปิดโปรแกรมกลับผ่าน `explorer.exe` — ถ้า shell ไม่ใช่ explorer จะไม่เปิดกลับเอง
- ตัวติดตั้งภาษาไทยต้องมี `installer/Languages/Thai.isl` (ไม่มี = หน้าตัวติดตั้งภาษาอังกฤษ ข้อความของเราเองยังมีทั้งสองภาษา)
- เสียง: PCM ไม่บีบอัด ~1.5 Mbps/เครื่อง, หน่วง 100–250 ms, ล็อกจอมือถือ = หยุด, iPhone เงียบตามสวิตช์ silent (iOS < 16.4),
  เนื้อหา DRM อาจเงียบ; เปิดหน้าเว็บบน PC เครื่องเดียวกันแล้วเปิดเสียง = เสียงวนกลับ
- tray menu/ข้อความเป็นภาษาไทยตาม `i18n::TH` (ยังไม่มีตัวเลือกภาษา)
- คีย์บอร์ด: Ctrl+Alt+Del ส่งไม่ได้ (SAS), เกมบางเกมไม่รับ `KEYEVENTF_UNICODE`, emoji แบบ ZWJ/สีผิว/ธง ลบไม่พอดีในโหมดพิมพ์สด
  (นับเป็น code point แต่ PC ลบตาม grapheme/unit ต่างกันแต่ละโปรแกรม), พิมพ์ลงหน้าต่าง admin ต้องโหมด Admin
- ไม่มี UI เปลี่ยนพอร์ต / allow_public_ips (แก้ใน `data.json` ตอนโปรแกรมปิด)
- ไม่มี forward secrecy ของ session และขนาด/จังหวะของข้อความยังรั่ว (ดู SECURITY.md ข้อ 11–12)

## Decisions
- **โครงโปรเจกต์อยู่ที่รากของโฟลเดอร์นี้** (ไม่สร้างโฟลเดอร์ย่อย `quick-touchpad/`)
- **เพิ่ม `src/lib.rs`** เพื่อให้ integration test ใน `tests/` เรียกโมดูลได้; `main.rs` เป็น binary บางๆ
- **eframe เพิ่ม feature `clipboard`** (นอกเหนือจาก `glow`, `default_fonts`) เพราะปุ่ม "คัดลอก" URL ต้องใช้
- **axum ปิด default features** เหลือ `http1, json, query, tokio, ws` (ไม่ต้องการ http2/form/tracing)
- **ไอคอนหน้าต่างใช้ `eframe::icon_data::from_png_bytes`** — eframe ดึง `image` (png) มาอยู่แล้ว จึงไม่เพิ่ม dependency
- **`ICON_PNG` อยู่ใน `config.rs`** (ไม่ใช่ `server/http.rs`) เพื่อไม่ให้ `gui` ต้องพึ่ง `server`
- **ผิดครั้งที่ 5 ตอบ 423 `locked` ทันที** (ไม่ใช่ 401 + attempts_left 0) ครั้งที่ 1–4 ตอบ 401
- **PIN รูปแบบผิด (ไม่ใช่ตัวเลข 4 หลัก) ตอบ 400 และไม่นับเป็นครั้งที่ผิด** — ไม่ทำให้ล็อกเพราะพิมพ์ไม่ครบ
- **body เกิน 1 KB ตอบ 413** (ค่ามาตรฐานของ axum `DefaultBodyLimit`) แทน 400
- **Protocol: payload ยาวเกินยอมรับ (อ่านส่วนที่รู้จัก), สั้นเกิน ignore** — forward-compat
- **dx/dy ของ scroll clamp ±2000 เช่นเดียวกับ move**
- **WS เต็ม 8 connection → 503 ก่อน upgrade** (ไม่เปลือง upgrade)
- **text message จาก client ถูก ignore แต่นับเป็น activity** (กัน idle timeout)
- **จำกัดอุปกรณ์ 32 เครื่อง** (`MAX_DEVICES`) เกินแล้วลบตัวที่ last_seen เก่าสุด — กันไฟล์โตไม่จำกัด
- **last_seen เขียนลงไฟล์เมื่อค่าเดิมเก่ากว่า 60 วินาที** — ไม่เขียนไฟล์ทุกครั้งที่มือถือ reconnect
- **data.json จากเวอร์ชันที่ใหม่กว่า**: อ่านเท่าที่รู้จัก แล้วบันทึกกลับเป็น `SCHEMA_VERSION` ปัจจุบัน
  (ข้อมูลที่เขียนมีรูปแบบของเวอร์ชันนี้จริง เวอร์ชันใหม่จะ migrate ต่อเองได้ถูก)
- **อ่าน data.json ไม่ได้เพราะ I/O error (ไม่ใช่ไฟล์เสีย)** → ใช้ค่าเริ่มต้นโดยไม่ rename ไฟล์
- **OS RNG ใช้ไม่ได้**: PIN ใช้เวลาเป็น fallback (ยังใช้งานได้), แต่ token ไม่ออกให้ (ตอบ 500) — ห้ามมี token ที่เดาได้
- **Headless mode** พิมพ์ PIN ใหม่ทุกครั้งที่เปลี่ยน และ exit code 1 ถ้า server ไม่ได้รัน;
  release build เรียก `AttachConsole(ATTACH_PARENT_PROCESS)` เพื่อให้พิมพ์ออก terminal ได้แม้เป็น GUI subsystem
- **GUI เปิดไม่ได้ (เช่นไม่มี OpenGL)** → MessageBox แสดง error + URL + PIN แล้วปิดโปรแกรม
- **Client: ขยับ/scroll รวมต่อเฟรม (rAF) แต่ flush ทันทีก่อนส่งปุ่ม/คลิก** — ไม่งั้นการลากจะปล่อยปุ่มก่อน movement สุดท้าย
- **Client: แตะครั้งแรกแล้วแตะค้างนิ่งๆ (ไม่ลาก ไม่ปล่อยเร็ว)** → ส่งคลิกของการแตะครั้งแรก (spec ไม่ได้ระบุ)
- **Client: รับ `hashchange`** เพื่อให้สแกน QR ซ้ำขณะหน้าเปิดอยู่แล้วยังจับคู่ได้
- **Client: ไปเบื้องหลัง / window blur → ปล่อยปุ่มที่ค้าง** ก่อน (server ปล่อยให้อีกชั้นเมื่อ connection หลุด)
- **windows-gnu ลิงก์ด้วย rust-lld** (ดู "Toolchain (windows-gnu)")

### v0.2
- **ไม่ใช้ `uiAccess`** (manifest) — ต้อง sign ด้วย certificate ที่เชื่อถือ + ติดตั้งใน Program Files ถึงจะทำงาน
  ขัดกับ "exe ไฟล์เดียว ไม่ต้องติดตั้ง" → ใช้ปุ่ม "เปิดใหม่แบบผู้ดูแลระบบ" แทน; หน้าจอ UAC กดไม่ได้อยู่ดี (secure desktop)
- **เปิดใหม่แบบ Admin**: `ShellExecuteExW("runas", --wait-pid <pid>)` — สำเร็จ → โปรเซสเก่า shutdown ตามปกติ (1001);
  โปรเซสใหม่รอ pid เก่าจบ ≤ 5 s แล้ว retry bind ทุก 250 ms ≤ 5 s; `ERROR_CANCELLED` → ทำงานต่อ + notice
- **`run_as_admin`** ตรวจตอนเริ่ม (ไม่ใช่ `--window`/`--headless`) — UAC ถูกยกเลิก → ทำงานโหมดปกติต่อ ไม่วนถาม
- **หน้าต่างเป็นโปรเซสแยก** (ไม่ใช่แค่ซ่อน) เพื่อคืนแรมของ OpenGL/egui; minimize ถือเป็นปิด (เช็กใน `App::logic()` เพราะ eframe ไม่เรียก `ui()` ตอนย่อ)
- **client ของหน้าต่างใช้ `ureq` (blocking) ใน thread ของตัวเอง** — ไม่ต้องมี tokio ในโปรเซสหน้าต่าง; connect timeout 1 s
  (Windows ใช้ ~2 s กว่าจะปฏิเสธ connection loopback ที่ไม่มีคนฟัง) → ต่อไม่ได้ 3 ครั้งติด → ข้อความ + ปิดใน ~3 s
- **เพิ่ม `/local/dismiss-notice`** (spec ไม่ได้ระบุ) — หน้าต่างต้องปิด notice เช่น "ยกเลิกแล้ว — ยังทำงานในโหมดปกติ" ได้
- **คำสั่งจาก server ที่ต้องทำบน main thread** ส่งผ่าน `PostMessage(WM_APP+n)` — tray เป็นเจ้าของ message loop เดียว
- **state change → tray** รวมเป็นข้อความเดียว (ไม่ post ซ้ำถ้ายังไม่ถูกประมวลผล) กันคิวโต
- **ไอคอน tray**: หน้าต่างซ่อนแบบปกติ (ไม่ใช่ message-only — ไม่งั้นไม่ได้ `TaskbarCreated`), `ChangeWindowMessageFilterEx`
  ให้ `TaskbarCreated` ผ่านได้แม้รันแบบ Admin; ได้รับแล้ว → `NIM_DELETE` ก่อน `NIM_ADD` (กันค้างครึ่งๆ)
- **ไอคอนคมทุก DPI**: เลือกขนาดใน `.ico` ที่ใกล้ `SM_CXSMICON` ที่สุดเอง + `CreateIconFromResourceEx`
  (ไม่ใช้ `LoadIconMetric` เพราะต้องมี manifest ของ comctl32 v6)
- **ฝังไอคอนใน exe ด้วย `build.rs` ที่เขียน `.res` เอง** — ไม่พึ่ง rc.exe/windres (windows-gnu ไม่มี), rust-lld อ่าน `.res` ได้
- **ใช้ crate `wasapi` แทน `cpal`** — ได้ flag `SILENT`/`DATA_DISCONTINUITY` ของ loopback ตรงๆ จึงไม่ต้องส่ง frame เงียบ
  และเลือก format/autoconvert เองได้; build ผ่านบน windows-gnu โดยไม่ต้องแก้ toolchain เพิ่ม
- **ไม่ resample ที่ PC** — ส่ง rate เดิมของอุปกรณ์ เบราว์เซอร์ resample ตอน `createBuffer(…, rate)` เอง (เบากว่า/คุณภาพดีกว่า)
- **WASAPI แบบ polling 10 ms** (ไม่ใช่ event) — loopback + event-driven ไม่ส่ง event บน Windows บางรุ่น
- **เงียบ = ไม่ส่ง**: packet `SILENT` หรือไม่มี packet ≥ 60 ms → `gap()` ทิ้งเศษ frame; client เห็น `nextTime < currentTime` → preroll ใหม่
- **format ส่งซ้ำหลัง `Lagged`** (ไม่ใช่แค่ตอนเปลี่ยน) — ถูกและกันกรณี format ที่หลุดไปพร้อม frame ที่ถูกข้าม
- **ผู้ฟังเกิน 4 → 503 ก่อน upgrade** (เหมือน `/ws`)
- **4003 → client ไม่ต่อใหม่เอง** — รอผู้ใช้แตะปุ่มลำโพง (ไม่ยิง connection วนทุกไม่กี่วินาทีขณะ PC ปิดเสียงไว้)
- **client: ได้ `format` = "เล่นอยู่"** แม้ PC ยังเงียบ (ไม่โชว์ "กำลังโหลดเสียง…" ค้าง)
- **client: หน้า hidden → ปิด WS แต่ไม่ suspend AudioContext** — กลับมาแล้ว context ยัง running ก็ต่อได้ทันทีโดยไม่ต้องแตะ;
  ถ้าระบบหยุด context เอง (iOS) → "แตะเพื่อเปิดเสียงต่อ"
- **shutdown**: หยุด audio → 1001 ให้ทุก WS (รอ ≤ 800 ms) → kill หน้าต่าง → `NIM_DELETE` → `exit(0)`

### v0.3 (คีย์บอร์ด)
- **รายการ HID กลางอยู่ใน `src/keys.rs`** (ไม่ผูก OS) — protocol ตรวจด้วย `keys::is_supported`; ตารางแปลงเป็น VK อยู่ใน backend
- **ไม่รองรับ `0x32` (Non-US #) และ numpad** — toolbar ไม่ใช้, เลี่ยงความกำกวมของ VK_OEM_5
- **`0x10` ที่ว่าง (`len` = 0) ignore** เหมือนข้อความผิดรูปแบบ; ข้อมูลยาวกว่า `len` → อ่านตาม `len` (forward-compat)
- **mods ใน `0x12` ตัด bit ที่ไม่รู้จักทิ้ง (ไม่ ignore ทั้งข้อความ)**; mod ที่เป็นปุ่มเดียวกับ hid ไม่กดซ้ำ
- **surrogate pair อยู่ในชุดเดียวกันเสมอ** (ชุดอาจเกิน 32 unit ได้ 1) — แยกชุดกลางคู่ = ตัวอักษรเสียถ้าโปรแกรมอ่านช้า
- **`\n`/`\t` แปลงที่ server** (ใน `plan::text_batches`) — client ส่งข้อความหลายบรรทัดเป็น `0x10` ตรงๆ ได้
- **Input worker = `tokio::mpsc` bounded (64) + std thread ที่ `blocking_recv`** — ไม่ต้องมี runtime ใน worker; คิวเต็ม → `send().await`
- **ปล่อยปุ่มตอนปิด connection ผ่านคิวเดียวกัน** (`ReleaseAll` ต่อท้าย) เพื่อไม่ให้ "ปล่อย" แซง "กด" ที่ยังค้างในคิว;
  `Drop` ทำ `try_send` และถ้าคิวเต็มใช้ thread ชั่วคราว `blocking_send` (ห้ามหาย)
- **รวม `Move` ที่ต่อกันในคิว** — หลังข้อความยาวเมาส์ไม่หน่วงสะสม (ลำดับเทียบกับคำสั่งอื่นยังเหมือนเดิม)
- **ping ไม่เข้าคิว** — ตอบ pong ทันทีแม้คิวมีข้อความยาว (client จึงไม่คิดว่าหลุด)
- **sentinel = 4 ช่องว่าง** (ไม่ใช่ zero-width space): พฤติกรรมของ Backspace บนช่องว่างธรรมดาคาดเดาได้ทุกคีย์บอร์ด;
  4 ตัวเผื่อคีย์บอร์ดที่ลบหลายตัวในครั้งเดียว (ลบทั้งคำ)
- **เปิด/ปิดคีย์บอร์ดทำใน `touchend`** (+ `preventDefault` ใน `touchstart`) — ยังนับเป็น user gesture ให้ `focus()` บน iOS
  และการแตะ ⌨ ตอนเปิดอยู่ไม่ทำให้ช่องพิมพ์ blur ก่อน
- **toolbar เลื่อนซ้ายขวาด้วย JS เอง** — `touchstart` ต้อง `preventDefault` (กัน blur) ซึ่งทำให้ native scroll ไม่ทำงาน
- **ปุ่ม Backspace (⌫) อยู่ใน toolbar ด้วย** (spec พูดถึง auto-repeat ของ Backspace) — ใช้ได้ทั้งสองโหมด
- **modifier ที่ "ล็อก" ไม่ถูกใส่ใน mods ของ `0x12`** (PC กดค้างอยู่แล้วผ่าน `0x11`) — ไม่งั้น `0x12` จะปล่อยมันกลางทาง
- **modifier ครั้งเดียวใช้กับตัวอักษรแรกตัวเดียว** — ถ้าคีย์บอร์ดใส่หลายตัวพร้อมกัน ที่เหลือเป็นข้อความปกติ
- **ไม่ใส่ Shift เองจากตัวพิมพ์ใหญ่/สัญลักษณ์** (`!` → ปุ่ม 1) — Shift มาจาก toolbar เท่านั้น (ตาม spec: Ctrl+C ต้องไม่เป็น Ctrl+Shift+C)
- **ตัวอักษรในผังเกษมณีที่เป็น ASCII** (`/ - _ % + " , . ( ) ?`) ใช้ตำแหน่งแป้น US — ไม่งั้นตัวเดียวกันจะมี 2 ปุ่ม
- **โหมดพิมพ์แล้วส่ง: Enter หลังส่งเป็น `0x12` แยก** และล้างช่องเมื่อ `sendRaw` สำเร็จทุกท่อนขณะเชื่อมต่ออยู่
- **คีย์บอร์ด Bluetooth รับเฉพาะในโหมดพิมพ์สด** — ในโหมดพิมพ์แล้วส่ง ลูกศรควรเลื่อน cursor ในช่องของมือถือเอง
- **หลุดการเชื่อมต่อ → modifier ที่ล็อกกลับเป็นปิด** (server ปล่อยให้เองแล้ว); หน้าไปเบื้องหลัง/ปิดคีย์บอร์ด → ส่งปล่อยก่อน

### v0.4 (ความปลอดภัย, tray, เปิดพร้อม Windows, ตัวติดตั้ง, อัปเดต)
**ความปลอดภัย / protocol**
- **protocol v3 แยก challenge ออกจาก URL**: `?d=<device_id>` (ไม่ลับ) — device_id ที่ไม่รู้จัก / `?t=` แบบเก่า → 4001 ทันที
- **auth ไม่ทันใน 5 s หรือข้อความแรกผิดรูปแบบ = ตัด connection เฉยๆ** (ไม่ส่ง 4001 — ไม่ให้มือถือคิดว่าถูกยกเลิกการจับคู่);
  MAC ผิด = 4001
- **plaintext ไบต์แรกเป็น tag**: `0x00` = ข้อความ binary เดิม, `0x01` = JSON — channel เดียวส่งได้ทั้งสองแบบ
- **`/audio` ส่ง `{"type":"ready"}` เป็นข้อความแรกเสมอ** (ถ้ายังไม่มี format) — client รู้ว่า auth ผ่านแล้ว
- **ping ไม่เข้าคิว และ pong ก็เข้ารหัส**; text frame หลัง auth = ข้อความเสีย (4002)
- **`pair_id` ใช้ได้ครั้งเดียว** (ผิด/ถูกก็ทิ้ง), หมดอายุ 60 s → `410 expired` (ไม่นับเป็นครั้งที่ผิด), เก็บค้างได้ 8 รายการ
- **ผิด 5 ครั้งนับรวมทั้ง QR และ PIN**; QR ที่ใช้แล้วตอบ 401 → มือถือแสดง "QR นี้ใช้แล้ว" แทน "PIN ผิด"
- **หน้าต่างปิดระหว่างจับคู่ → หมุน PIN/QR** (`Pairing::discard`) — proof_c ที่ถูกดักไปเดา PIN offline ได้
- **ยกเลิกการจับคู่ = ข้อความ `unpaired` แบบเข้ารหัสก่อน 4001**; 4001 เปล่าๆ มือถือไปหน้าจับคู่แต่ไม่ลบกุญแจ (close ปลอมได้)
- **v2 → v3 ทิ้งรายการอุปกรณ์** (token เก่าไม่ใช่กุญแจ — ต้องจับคู่ใหม่; มือถือเห็นข้อความ "อัปเดตความปลอดภัย")
- **กุญแจที่ DPAPI ถอดไม่ได้เก็บ blob เดิมไว้** (`DeviceKey::Sealed`) — ไม่แสดง ไม่เชื่อมต่อ แต่ไม่ถูกลบตอนบันทึก
- **headless เปิดรับการจับคู่ตลอด** (ไม่มีหน้าต่างให้เปิด) และพิมพ์ URL แบบ QR (`#p=`) ออก console
- **keep-alive ของ HTTP ปิด** — ทุก request ปิด connection (ง่าย, กัน connection ค้างถือช่องจาก 64)
- **`SO_EXCLUSIVEADDRUSE` ทำให้ bind ล้มด้วย 10013** (ไม่ใช่ 10048) เมื่อพอร์ตถูกใช้ → ถือเป็น "พอร์ตถูกใช้อยู่" ทั้งคู่
- **ไม่มี forward secrecy ใน v0.4** — spec กำหนดสูตร `Ks` ไว้; จดเป็นความเสี่ยงที่ยังเหลือ (แลก X25519 ต่อ session ได้ใน protocol ถัดไป)

**tray / หน้าต่าง**
- **เมนูสร้างใหม่ทุกครั้งที่เปิด** จาก snapshot + อ่านสถานะ autostart จากระบบ (schtasks ~50 ms) — ไม่มี state ค้าง
- **ไอคอนเทาสร้างตอนรันจาก PNG** (CreateDIBSection + CreateIconIndirect) — ไม่ต้องมีไฟล์ไอคอนเพิ่ม
- **ยกเลิกการจับคู่จาก tray ใช้ MessageBox Yes/No (ค่าเริ่มต้น No)**; ชื่ออุปกรณ์ในเมนู escape `&`
- **Win32 menu ไม่มี tooltip** → เหตุผลที่ "เปิดพร้อม Windows" ใช้ไม่ได้ ต่อท้ายข้อความในเมนูแทน
- **"อัปเดตเป็น vX" ในเมนู (รุ่นติดตั้ง) เปิดหน้าต่าง** ให้เห็นรายละเอียดก่อนกด "อัปเดตเลย" — ไม่มีทางติดตั้งด้วยคลิกเดียวจากเมนู
- **balloon "กำลังฟังเสียง" ไม่เกินหนึ่งครั้งต่อนาทีต่อเครื่อง** (ล็อกจอ/เปิดจอทำให้ต่อใหม่บ่อย); แจ้งได้ทีละอันต่อ state change
- **หยุดชั่วคราว = ทิ้ง input ทั้งหมดที่ server** (ไม่ใช่แค่บอกมือถือ) + ปล่อยปุ่มที่ค้าง; ไม่บันทึกลงไฟล์
- **`/local/action` endpoint เดียว** สำหรับ pause/skip/คำสั่ง main thread ใหม่ (ไม่เพิ่ม endpoint ทีละตัว)
- **DHCP / Public network อ่านด้วย PowerShell** (`Get-NetConnectionProfile`, `Get-NetIPInterface`, path เต็ม) เฉพาะตอนหน้าต่างเปิด
  ทุก ~1 นาที — COM `INetworkListManager` ต้องเขียน vtable เองใน windows-sys (เสี่ยงกว่า) และไม่ต้องการ realtime;
  จับคู่กับ adapter ด้วยชื่อ (`InterfaceAlias` = ชื่อที่ `if-addrs` ให้ — ตรวจแล้วบนเครื่องจริง)
- **mDNS: แสดง `<ชื่อเครื่อง>.local` เฉพาะเมื่อ resolver ของ OS ตอบเป็น IP ของเราจริง** (Windows 10+ ตอบ mDNS เอง) — ป้าย "ทดลอง"

**เปิดพร้อม Windows**
- **ใช้ได้เฉพาะรุ่นติดตั้ง** (exe = `HKLM\Software\QuickTouchpad\InstallDir`) — task แบบ Highest ที่ชี้ exe ที่ user แก้ได้ = ได้ admin ฟรี
- **ใช้ทีละกลไก**: ปกติ = Run key (HKCU), Admin = task ชื่อ `QuickTouchpad-<SID>` (InteractiveToken, HighestAvailable,
  ไม่หยุดเมื่อใช้แบต, ไม่จำกัดเวลา, IgnoreNew); สลับ `run_as_admin` ขณะเปิดอยู่ → ย้ายกลไกให้เอง
- **สร้าง/ลบ task ผ่าน `--configure-autostart` แบบ runas แล้วรอ exit code** (ถาม UAC ครั้งเดียวตอนตั้งค่า); helper ตรวจ elevated,
  SID รูปแบบถูก, exe ที่ติดตั้ง; XML เขียนในโฟลเดอร์ติดตั้ง (admin เท่านั้น) แบบ UTF-16 + BOM แล้วลบทิ้ง
- **อ่าน task ด้วย `schtasks /Query /TN`** — registry TaskCache อ่านไม่ได้ถ้าไม่ elevated
- **`StartupApproved\Run` ไบต์แรกเป็นเลขคี่ = ผู้ใช้ปิดไว้**; ผู้ใช้กดเปิดในโปรแกรม = ลบค่านั้นแล้วเขียน Run ใหม่

**ตัวติดตั้ง**
- **AppId คงที่ `{871E124E-1AD0-411F-A9AD-D64BD3EDE265}`**, per-machine, `CloseApplications=no` (ใช้ `--quit-running` ใน `PrepareToInstall`)
- **กฎ firewall ผูกกับ exe (ไม่ผูกพอร์ต)** เพราะพอร์ตแก้ได้ใน data.json; `profile=private`; ลบก่อนเพิ่ม (ติดตั้งซ้ำไม่ซ้อน)
- **ภาษาไทยของ Inno เป็นไฟล์ unofficial** → ใช้ถ้ามี `installer/Languages/Thai.isl` (ไม่ vendor ไฟล์ที่ไม่ได้ตรวจ); ข้อความของเราเองมีทั้ง TH/EN
- **ถอนการติดตั้ง: ถามก่อนลบ `%APPDATA%\QuickTouchpad` (ค่าเริ่มต้น "ไม่")**; แคชอัปเดตใน `%LOCALAPPDATA%` ลบเสมอ
- **CI build ตัวติดตั้งแบบไม่เซ็นให้ตรวจ** — การเซ็นทำบนเครื่องผู้ดูแลเท่านั้น (private key ไม่ขึ้น CI)

**อัปเดต**
- **`ureq` + `native-tls` (Schannel) เฉพาะ Windows** — ไม่ต้องมี OpenSSL/ring; root ของ Windows (`RootCerts::PlatformVerifier`), `https_only`
- **เซ็น `SHA256SUMS` (ไม่ใช่ทุกไฟล์)** ด้วย minisign; ตรวจลายเซ็นก่อนดาวน์โหลดไฟล์ใหญ่; ชื่อซ้ำใน SHA256SUMS = ไม่เชื่อ
- **เครื่องมือเซ็นเป็น crate แยก `tools/sign` ที่ใช้ crate `minisign` ทางการ** (ไม่ต้องติดตั้ง minisign CLI, รูปแบบไฟล์เข้ากันได้);
  คีย์สร้างแบบไม่มีรหัสผ่าน (สคริปต์ไม่ค้างรอพิมพ์) — ใส่รหัสผ่านทีหลังได้ด้วย `minisign -C` + `QT_SIGN_PASSWORD`
- **helper 2 ขั้น**: ขั้น 1 (runas) ตรวจไฟล์จากโฟลเดอร์ผู้ใช้ในหน่วยความจำ → เขียน `{app}\update\` → copy ตัวเองเป็น
  `qt-update-helper.exe` แล้วจบ (exe ที่ติดตั้งจะไม่ถูกล็อกตอนตัวติดตั้งเขียนทับ); ขั้น 2 ตรวจซ้ำแล้วรัน `/VERYSILENT`
- **เปิดกลับด้วยสิทธิ์เดิม**: Admin → รันตรงจากขั้น 2; ปกติ → `explorer.exe <exe>` (de-elevate โดยไม่ต้องมี token ของผู้ใช้)
- **ตรวจเองครั้งแรก 1 นาทีหลังเปิด แล้วทุก 24 ชม.** (ไม่ตรวจตอนเปิดทันที — ไม่ถ่วงการเริ่มโปรแกรม); กดตรวจเองแสดงแม้เป็นเวอร์ชันที่เคยข้าม
- **public key ฝังจาก `assets/update-signing.pub`**; ถ้ายังเป็น placeholder → ปุ่มอัปเดตแจ้งว่า build นี้ไม่มีคีย์ (ไม่ติดตั้ง)

## Roadmap (ออกแบบไว้ไม่ปิดทาง)
- โหมดเกม: ส่ง scan code (`KEYEVENTF_SCANCODE`) แทน Unicode สำหรับเกมที่ไม่รับ Unicode
- ปรับแต่ง toolbar เอง (เลือก/เรียงปุ่ม, ปุ่มลัดของผู้ใช้)
- ปุ่ม media/เสียง (`0x20–0x2F`: play/pause, next, volume)
- protocol v4: forward secrecy (X25519 ชั่วคราวต่อ session), ใส่ `mode`/`device_id` ใน transcript, padding ข้อความคีย์บอร์ด
- ปิดเสียงลำโพง PC ระหว่างส่งไปมือถือ (mute endpoint ระหว่างมีผู้ฟัง แล้วคืนค่าเดิม)
- codec บีบอัด (Opus) เพื่อลด bandwidth จาก ~1.5 Mbps — ต้องการ WebCodecs (secure context) หรือ decoder ใน JS/wasm
- slider ระดับเสียงบนมือถือ (GainNode)
- HTTPS (self-signed) เพื่อเปิดฟีเจอร์ PWA
- backend macOS (CGEvent) / Linux (uinput) — เพิ่มไฟล์ใน `input/` แล้วเลือกใน `default_backend()`
- ปรับแต่งท่าทางเอง
- UI ภาษาอังกฤษ (ข้อความ `EN` / `STRINGS.en` มีครบแล้ว เหลือแค่ตัวเลือกภาษา)
