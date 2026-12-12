# Quick Touchpad — Security

เอกสารนี้อธิบายว่าใครโจมตีโปรแกรมได้จากตรงไหน, ช่องโหว่ที่รู้แล้วและสถานะ, และความเสี่ยงที่ยังเหลืออยู่
แก้ฟีเจอร์ที่เกี่ยวกับเครือข่าย/การจับคู่/การอัปเดต ต้องอัปเดตเอกสารนี้เสมอ

หลักการตัดสินใจ: **ปลอดภัย > เสถียร > เบา > ใช้ง่าย**

## สิ่งที่ต้องปกป้อง

| ทรัพย์สิน | ทำไมสำคัญ |
|---|---|
| การควบคุมเมาส์/คีย์บอร์ดของ PC | ใครส่ง input ได้ = ควบคุม PC ได้ทั้งเครื่อง (ในโหมด Admin รวมถึงหน้าต่าง admin) |
| ข้อความที่พิมพ์จากมือถือ | อาจเป็นรหัสผ่าน |
| เสียงจาก PC | แอบฟังการประชุม/วิดีโอคอล |
| กุญแจของอุปกรณ์ (`K`) | ใครได้ไป = ปลอมเป็นมือถือที่จับคู่แล้ว |
| ไฟล์ติดตั้ง/อัปเดต | ปลอมได้ = รันโค้ดด้วยสิทธิ์ admin |

## Threat model

| ผู้โจมตี | ทำอะไรได้ (ก่อนแก้) | สิ่งที่กันไว้ (v0.4) |
|---|---|---|
| **คนในวง Wi-Fi เดียวกัน — ดักฟังเฉยๆ** (หอพัก, ออฟฟิศ, ร้านกาแฟ) | อ่าน PIN/token/ตัวอักษรที่พิมพ์/เสียงได้ทั้งหมด (http ธรรมดา) แล้วใช้ token ควบคุม PC | ทุกข้อความหลังจับคู่เข้ารหัส XSalsa20-Poly1305 ด้วย key ต่อ session; การจับคู่ใช้ X25519 (ดักฟังแล้วไม่ได้ key) |
| **คนในวง Wi-Fi — active MITM** (ARP spoofing, AP ปลอม) | ทุกอย่างข้างบน + แก้ข้อมูลระหว่างทาง | ข้อความถูกแก้/ส่งซ้ำ/ข้าม → ถอดไม่ผ่าน → ตัด connection; การจับคู่แบบ QR มี secret 128 บิตที่ส่งนอกช่องทาง (สแกนจากจอ) ผู้โจมตีปลอมเป็น PC ไม่ได้ (`proof_s`) — **แต่ยังแก้โค้ดหน้าเว็บที่ส่งผ่าน http ได้** (ดู "ความเสี่ยงที่ยังเหลือ") |
| **เว็บไซต์อันตรายที่เปิดบนมือถือหรือบน PC** | DNS rebinding ยิงเข้า server ผ่านโดเมนตัวเอง, cross-site WebSocket, ยิง `/api/pair` จนล็อก, ฝังหน้าใน iframe | Host allowlist, ตรวจ `Origin`, CSP `frame-ancestors 'none'`, `/local/*` ปฏิเสธทุก request ที่มี `Origin` |
| **โปรแกรมอื่นบน PC (สิทธิ์ user ปกติ)** | ต่อ `/ws` จากเครื่องตัวเอง (ถ้ามี token) → ถ้า Quick Touchpad รันแบบ admin = ส่ง input เข้าหน้าต่าง admin ได้ (ยกระดับสิทธิ์); วาง DLL ข้าง exe | ปฏิเสธ `/ws`, `/audio`, `/api/pair/*` จาก loopback และ IP ของเครื่องตัวเอง; `SetDefaultDllDirectories`; ติดตั้งใน Program Files; secret ของ local API ไม่อยู่ใน command line และถูกลบจาก env ทันที |
| **คนที่ได้ไฟล์ `data.json` ไป** (backup, ขโมยไฟล์) | ได้ token เป็นข้อความธรรมดา → ปลอมเป็นมือถือได้ | กุญแจทุกตัวเข้ารหัสด้วย DPAPI (CurrentUser) — ย้ายไฟล์ไปเครื่อง/บัญชีอื่นแล้วใช้ไม่ได้ |
| **คนที่ปลอมไฟล์อัปเดต** (MITM ช่วงดาวน์โหลด, บัญชี GitHub ถูกเจาะแต่ไม่ได้ signing key) | ให้ผู้ใช้ติดตั้ง installer ปลอมด้วยสิทธิ์ admin | TLS (Schannel) + `SHA256SUMS` ที่ sign ด้วย Ed25519 (minisign) — public key ฝังใน exe; ตรวจซ้ำในฝั่ง elevated หลัง copy ไปโฟลเดอร์ที่มีแต่ admin เขียนได้; ไม่ติดตั้งเองโดยไม่มีคนกด; ไม่ยอมรับเวอร์ชันเก่ากว่า |

นอกขอบเขต: ผู้ที่มีสิทธิ์ admin บน PC อยู่แล้ว, ผู้ที่เข้าถึงมือถือที่ปลดล็อกอยู่, malware ในเบราว์เซอร์ของมือถือ

## ตารางช่องโหว่

ความรุนแรง: **Critical** ควบคุม PC ได้จากระยะไกลโดยไม่ต้องมีอะไร / **High** ควบคุมหรืออ่านข้อมูลสำคัญได้เมื่อมีเงื่อนไข /
**Medium** DoS หรือต้องมีหลายเงื่อนไขพร้อมกัน / **Low** ข้อมูลรั่วเล็กน้อยหรือต้องมีสิทธิ์สูงอยู่แล้ว

สถานะ: ✅ แก้แล้ว (v0.4.0) · ⚠️ ลดความเสี่ยงแล้ว เหลือส่วนที่ยอมรับ · 📄 ยอมรับความเสี่ยง (เขียนไว้ด้านล่าง)

| # | ช่องโหว่ | ความรุนแรง | ไฟล์ | วิธีแก้ | สถานะ |
|---|---|---|---|---|---|
| S1 | ทุกอย่างวิ่งบน http ธรรมดา: token, PIN, ตัวอักษรที่พิมพ์, เสียง | Critical | `server/ws.rs`, `server/audio.rs`, `web/app.js`, `web/audio.js` | Protocol v3: X25519 + HMAC-SHA512 + XSalsa20-Poly1305 (`src/crypto.rs`, `server/secure.rs`, `web/qt-crypto.js`) | ✅ |
| S2 | token อยู่ใน query string `/ws?t=` | High | `server/ws.rs`, `web/app.js` | URL มีแค่ `device_id` (ไม่ลับ) + challenge/response; key ไม่เคยถูกส่ง | ✅ |
| S3 | ไม่ตรวจ `Host` → DNS rebinding | High | `server/mod.rs` | `server/guard.rs`: Host ต้องเป็น IP ของเครื่องนี้ / `localhost` / `127.0.0.1` / `<ชื่อเครื่อง>.local` และพอร์ตตรง | ✅ |
| S4 | ไม่ตรวจ `Origin` ของ `/api/pair` และ WebSocket → CSWSH, ยิงเดา PIN จนล็อก | High | `server/mod.rs`, `server/http.rs` | WebSocket upgrade และ `POST /api/*` ต้องมี `Origin` = `http://<Host>` | ✅ |
| S5 | PIN ใช้ได้ตลอดแม้อยู่ใน tray | Medium | `state.rs`, `pairing.rs` | จับคู่ได้เฉพาะตอนหน้าต่างเปิด (`423 pairing_closed`), QR ใช้ secret สุ่ม 16 ไบต์ | ✅ |
| S6 | โปรแกรมบน PC ต่อ `/ws` จากเครื่องตัวเองได้ (ยกระดับสิทธิ์เมื่อรันแบบ admin) | High | `server/mod.rs`, `netinfo.rs` | ปฏิเสธ loopback + IP ของเครื่องตัวเอง (`--allow-local` สำหรับนักพัฒนา, เปิดเองเมื่อ `--dry-run`) | ✅ |
| S7 | `data.json` เก็บ token เป็นข้อความธรรมดา | High | `store.rs` | schema v3: กุญแจเข้ารหัส DPAPI (`src/dpapi.rs`); unprotect ไม่ได้ → ข้ามอุปกรณ์นั้น ไม่ crash | ✅ |
| S8 | ไม่มี security header → ฝัง iframe, XSS รุนแรง | Medium | `server/http.rs`, `web/*.js` | CSP, `X-Content-Type-Options`, `Referrer-Policy`, `X-Frame-Options`; ไม่ใช้ `innerHTML` | ✅ |
| S9 | ไม่จำกัด TCP connection รวม / ไม่มี header timeout → slowloris | Medium | `server/mod.rs` | accept loop เอง: cap 64 connection, header read timeout 10 s, request timeout 35 s | ✅ |
| S10 | firewall อาจอนุญาต Public network | Medium | installer, `gui/mod.rs` | installer สร้าง rule เฉพาะ `profile=private`; GUI เตือนเมื่อ adapter ที่เลือกอยู่บน Public network | ✅ |
| S11 | โหลด DLL ตามลำดับค้นหาปกติ (DLL planting ใน Downloads) | Medium | `main.rs` | `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` เป็นอย่างแรกใน `main()` | ⚠️ (static import ดูด้านล่าง) |
| S12 | ผู้ใช้ไม่รู้ว่ามือถือเครื่องไหนฟังเสียง/จับคู่ใหม่ | Medium | `main.rs`, `tray.rs` | balloon เมื่อจับคู่ใหม่/เริ่มฟังเสียง, "หยุดรับคำสั่งชั่วคราว", สวิตช์เสียง/คีย์บอร์ด | ✅ |
| S13 | ไม่มีการตรวจ dependency | Low | CI | `cargo audit` ใน CI (`.github/workflows/ci.yml`), `cargo … --locked`, `Cargo.lock` อยู่ใน git, SHA-256 ของไฟล์ JS ที่ vendor (ด้านล่าง) | ✅ |
| S14 | secret ของ local API อยู่ใน env ของโปรเซส Window → ไหลไปถึงโปรแกรมที่หน้าต่างเปิด (เช่นเบราว์เซอร์ตอนกดลิงก์ GitHub) | Medium | `main.rs`, `winproc.rs` | โปรเซส Window อ่านแล้วลบ env ทันทีก่อนทำอย่างอื่น | ✅ |
| S15 | connection ที่ยังไม่ยืนยันตัวตนถือช่อง WebSocket ได้นาน (8 ช่อง) → คนใน LAN กันมือถือจริงไม่ให้ต่อ | Medium | `server/ws.rs`, `server/audio.rs` | ต้องยืนยันตัวตน (auth) ภายใน 5 วินาที ไม่งั้นปิด; device_id ที่ไม่รู้จักปิดทันที | ✅ |
| S16 | คนใน LAN ยิง `/api/pair/finish` ผิด 5 ครั้งให้ล็อก (DoS การจับคู่) | Low | `state.rs` | จับคู่ได้เฉพาะตอนหน้าต่างเปิด + Origin; ผู้ใช้กด "สร้าง PIN ใหม่" ได้ | 📄 |
| S17 | `pair/start` สร้าง state ฝั่ง server โดยไม่ต้องยืนยันตัวตน | Low | `state.rs` | เก็บได้สูงสุด 8 รายการ อายุ 60 s (เกิน → ทิ้งตัวเก่าสุด) | ✅ |
| S18 | โหมด Admin เชื่อไฟล์ `data.json` ใน `%APPDATA%` ที่โปรแกรมสิทธิ์ user แก้ได้ (ใส่กุญแจของตัวเอง / เปิด `allow_public_ips`) แล้วส่ง input เข้าหน้าต่าง admin ผ่านเครื่องอื่นใน LAN | Medium | `store.rs` | DPAPI ไม่กันกรณีนี้ (user เดียวกัน) — ต้องมี malware บนเครื่อง + เครื่องที่สองใน LAN | 📄 |
| S19 | `/api/info` บอกชื่อเครื่องและเวอร์ชันโดยไม่ต้องยืนยันตัวตน | Low | `server/http.rs` | ต้องใช้แสดงในหน้าจับคู่; ไม่มีความลับ | 📄 |
| S20 | `/local/show` ไม่ต้องใช้ secret → โปรแกรมบน PC เปิดหน้าต่าง (= เปิดรับการจับคู่) ได้ | Low | `server/local.rs` | หน้าต่างที่เปิดขึ้นมาผู้ใช้เห็นเสมอ; การจับคู่จาก loopback/IP ตัวเองถูกปฏิเสธ (S6) | 📄 |
| S21 | ตัวช่วยอัปเดต (elevated) รับ path ของไฟล์จากโฟลเดอร์ที่ user เขียนได้ (TOCTOU) | High | `update.rs` | helper อ่านไฟล์เข้าหน่วยความจำครั้งเดียวแล้วตรวจลายเซ็น/hash จากไบต์ชุดนั้น → เขียนลง `{app}\update\` (เฉพาะ admin เขียนได้, ไม่ยอมถ้าเป็น reparse point) → ขั้นที่ 2 รันจากสำเนาของตัวเองในโฟลเดอร์นั้น ตรวจซ้ำอีกรอบ แล้วจึงรันตัวติดตั้ง | ✅ |
| S22 | task "เปิดพร้อม Windows" แบบ Highest ชี้ไป exe ที่ user แก้ได้ = ได้ admin ฟรี | High | `autostart.rs`, installer | ใช้ได้เฉพาะตอนติดตั้ง (Program Files, per-machine); โหมด portable ปิดตัวเลือกนี้ | ✅ |
| S23 | เรียก `schtasks.exe` / `netsh.exe` ด้วยสิทธิ์ admin ตาม `PATH` | Medium | `autostart.rs`, `update.rs` | เรียกด้วย path เต็มใน `System32` เสมอ | ✅ |
| S24 | **แย่งพอร์ต**: socket ไม่มี `SO_EXCLUSIVEADDRUSE` → โปรแกรมอื่น bind `<IP>:47888` ซ้อนได้ / แย่งพอร์ตช่วง relaunch แล้วตอบ `/local/show` ปลอม ให้ตัวจริงออกเงียบๆ แล้วเสิร์ฟ `app.js` ของตัวเองที่ origin เดิม | High | `server/mod.rs`, `main.rs`, `winproc.rs` | bind ด้วย `SO_EXCLUSIVEADDRUSE`; ก่อนเชื่อคำตอบ `/local/show` ตรวจว่าเจ้าของพอร์ต (`GetExtendedTcpTable`) คือ exe เดียวกับเรา | ✅ |
| S25 | โปรเซสแบบ elevated เปิดโปรเซสหน้าต่างจาก path ที่ user เขียนได้ (rename exe ที่รันอยู่ใน Downloads แล้ววางไฟล์ปลอมแทน) → รันเป็น admin โดยไม่มี UAC | High | `winproc.rs`, `elevation.rs` | เปิด handle ของ exe ตัวเองค้างไว้โดยไม่แชร์ delete/write ตลอดอายุโปรเซส (rename/แทนที่ไม่ได้) | ✅ |
| S26 | โปรเซส elevated เขียน `data.json` ผ่านโฟลเดอร์ที่ user คุม (junction/symlink) → เขียนทับไฟล์ที่ไหนก็ได้ด้วยสิทธิ์ admin | Medium | `store.rs` | ไม่เขียน/ไม่ rename ถ้าโฟลเดอร์หรือไฟล์เป็น reparse point; ไฟล์ชั่วคราวสร้างด้วย `create_new` (ไม่เปิดไฟล์/ลิงก์ที่มีอยู่แล้ว) | ⚠️ (race ระหว่างตรวจกับ rename ยังเหลือ — ต้องมี malware บัญชีเดียวกันที่จับจังหวะได้) |
| S27 | S18 ไม่ต้องใช้เครื่องที่สอง: traffic จาก WSL2/Hyper-V/Docker/Sandbox มาจาก IP private ที่ไม่ใช่ IP ของ host + สั่งรัน task Highest ได้เอง | Medium | `netinfo.rs`, `server/guard.rs` | ปฏิเสธ IP ต้นทางที่อยู่ใน subnet ของ adapter เสมือน (vEthernet/WSL/Hyper-V/Docker/VirtualBox/VMware); เหลือ S18 สำหรับ malware ที่มีเครื่องอื่นใน LAN | ⚠️ |
| S28 | ตัวกรอง IP ถือว่า "private = ไว้ใจได้": `100.64/10` เป็น CGNAT ของ ISP ด้วย, router hairpin NAT | Medium | `netinfo.rs` | รับเฉพาะ IP ที่อยู่ใน subnet ของ interface ของเครื่อง (on-link) + ถ้าเครื่องมี interface ใน `100.64/10` (Tailscale) จึงรับ `100.64/10` | ⚠️ (hairpin NAT ยังผ่านได้) |
| S29 | ปิดโปรแกรม/เปิดใหม่แบบ admin ขณะคิว input ยังมีงาน → `ReleaseAll` ไม่ทันรัน ปุ่ม Ctrl/Shift/Win/เมาส์ค้างบน PC | Low | `main.rs`, `input/worker.rs` | worker จำทุกปุ่มที่กดอยู่เอง; ตอน shutdown/หยุดชั่วคราว: ทิ้งคำสั่งที่ค้างในคิว + ปล่อยทุกปุ่ม + รอ ack (≤ 500 ms) | ✅ |
| S30 | ช่องที่ยังไม่ยืนยันตัวตนถูกแย่งได้แม้มี auth timeout 5 s (เปิดใหม่ทุก 4.9 s) | Low | `server/ws.rs`, `server/audio.rs` | งบ "ยังไม่ยืนยันตัวตน" แยก: รวม 4, ต่อ IP 2 — ช่องของ session ที่ยืนยันแล้วไม่ถูกแย่ง | ✅ |
| S31 | ส่ง pong ของ `/ws` ไม่มี timeout → client ที่ไม่อ่านค้าง session ได้ตลอด | Low | `server/ws.rs` | ทุกการส่งของ `/ws` มี timeout (3 s) เหมือน `/audio` | ✅ |
| S32 | close code 4001 ไม่ได้เข้ารหัส → MITM ปลอม 4001 ให้มือถือลบกุญแจ แล้วผู้ใช้จับคู่ใหม่ด้วย PIN (จังหวะที่ MITM โจมตีได้) | Medium | `server/ws.rs`, `server/audio.rs`, `web/app.js` | PC ส่ง `{"type":"unpaired"}` แบบเข้ารหัสก่อน 4001; มือถือลบกุญแจเฉพาะเมื่อได้ข้อความนี้ | ✅ |
| S33 | หน้าต่างปิดระหว่าง `start` กับ `finish` → PIN ที่ดักจาก `proof_c` (เดา offline ได้) ยังใช้ได้ | Low | `pairing.rs`, `state.rs` | `finish` ที่ถูกปฏิเสธเพราะ `pairing_closed` ด้วย `pair_id` ที่มีจริง → สร้าง PIN/QR ใหม่ทันที | ✅ |
| S34 | DPAPI ถอดไม่ได้ชั่วคราว (roaming profile, DC ติดต่อไม่ได้) → บันทึกครั้งถัดไปลบกุญแจที่ยังดีทิ้งถาวร | Low | `store.rs` | เก็บ blob เดิมไว้ (`DeviceKey::Sealed`) และเขียนกลับตามเดิม — อุปกรณ์นั้นแค่ใช้ไม่ได้จนกว่าจะถอดได้ | ✅ |

## ความเสี่ยงที่ยังเหลือ (ยอมรับโดยตั้งใจ)

1. **หน้าเว็บส่งผ่าน http** — ผู้โจมตีแบบ **active MITM** ในวงเดียวกันแก้โค้ดหน้าเว็บ (`app.js`) ที่ส่งไปให้มือถือได้
   เช่นให้ส่งข้อความที่พิมพ์ไปที่อื่น หรือขโมยกุญแจใน localStorage ตอนเปิดหน้า
   การเข้ารหัสใน S1 กัน **การดักฟัง** ได้ทั้งหมด แต่กัน **การแก้โค้ดหน้าเว็บ** ไม่ได้
   → ใช้บนเครือข่ายที่ไว้ใจได้ (Wi-Fi บ้าน) หรือผ่าน VPN (Tailscale / ZeroTier / WireGuard)
   (ทางแก้ระยะยาว: HTTPS self-signed — อยู่ใน roadmap)
2. **การจับคู่ด้วย PIN 4 หลัก** — `proof_c = HMAC(PIN, "client"‖T)` และ `T` ส่งแบบเปิด จึงลอง PIN ครบ 10,000 แบบ offline ได้ทันที
   - **คนดักฟังเฉยๆ** ได้ PIN (ซึ่งปกติถูกใช้ไปแล้ว) แต่ไม่ได้ `K` — PIN ยังใช้ได้อยู่เฉพาะเมื่อ finish ไม่สำเร็จ:
     หน้าต่างปิดระหว่างจับคู่ → PC เปลี่ยน PIN/QR ให้ทันที (`Pairing::discard`); request หาย/หมดอายุ → PIN เดิมยังใช้ได้
     จนกว่าจะจับคู่สำเร็จ หรือกด "สร้าง PIN ใหม่"
   - **active MITM** ไม่ต้องรอ "ช่วงจับคู่พอดี" ด้วยซ้ำ: แค่ทิ้ง request `finish` ของมือถือ เดา PIN จาก `proof_c` แล้วจับคู่เองด้วย `start`
     ของตัวเอง (ไม่นับเป็นครั้งที่ผิด — การล็อกไม่ช่วย) หรือสลับ key แล้วเล่นเป็น PC ให้มือถือ
   - **โหมด QR ไม่มีปัญหานี้** (secret 128 บิต) — หน้าต่างและหน้าเว็บจึงแนะนำ QR เป็นหลัก
3. **โหมด Admin** = มือถือที่จับคู่แล้วคุมหน้าต่าง admin ได้ (ตั้งใจออกแบบไว้แบบนั้น) — และดู S18
   หน้าจอ UAC (secure desktop) คุมไม่ได้ไม่ว่าโหมดไหน
4. **exe และ installer ไม่ได้ sign ด้วย code-signing certificate** → Windows SmartScreen เตือนตอนเปิดครั้งแรก
   (ความถูกต้องของ *อัปเดต* ตรวจด้วย minisign แทน; การดาวน์โหลดครั้งแรกเชื่อ HTTPS ของ GitHub)
5. **DLL ที่ import แบบ static** ถูกโหลดก่อน `main()` จะได้เรียก `SetDefaultDllDirectories` — DLL ระบบส่วนใหญ่อยู่ใน KnownDLLs
   แต่ถ้ารัน exe portable จากโฟลเดอร์ที่มีไฟล์แปลกปลอม (เช่น Downloads) ยังมีความเสี่ยงอยู่บ้าง → แนะนำให้ใช้ installer
6. **ใครที่อยู่ใน LAN** ทำให้การจับคู่ล็อก (S16) หรือยิง connection จนเต็มได้ (DoS) — แต่ไม่ได้ควบคุม PC
7. **เปิดหน้าเว็บบนมือถือที่ติด malware / extension อันตราย** — อ่านกุญแจใน localStorage ได้ (นอกขอบเขต)
8. **DPAPI (CurrentUser) กันได้แค่ไฟล์ที่ถูกขโมยไปใช้ที่อื่น** — malware ที่รันด้วยบัญชีเดียวกันถอด/สร้างกุญแจเองได้
   (S18/S27) และโปรเซส elevated ยังอ่านสถานะจาก `%APPDATA%` ที่ user เขียนได้ — ทุกการจับคู่ใหม่จึงมี balloon แจ้งบน PC
9. **ที่อยู่ `<ชื่อเครื่อง>.local` (ทดลอง)** — ใครใน LAN ก็ตอบ mDNS แทนได้โดยไม่ต้อง ARP spoof แล้วเสิร์ฟหน้าเว็บของตัวเองที่ origin เดียวกัน
   → อ่านกุญแจใน localStorage ของ origin นั้นได้ (ความเสี่ยงข้อ 1 แต่ทำได้ง่ายกว่า) — ใช้เฉพาะเครือข่ายที่ไว้ใจได้, ค่าเริ่มต้นยังเป็น IP
10. **ยกเลิกการจับคู่บน PC** ลบกุญแจฝั่ง PC ทันที แล้วส่ง `{"type":"unpaired"}` (เข้ารหัส) ก่อนปิดด้วย 4001 — มือถือลบกุญแจ
    เฉพาะเมื่อได้ข้อความที่เข้ารหัสนี้; close 4001 อย่างเดียว (ปลอมได้โดย MITM) แค่พาไปหน้าจับคู่โดย**ไม่ลบกุญแจ**
    (กันการบังคับให้ผู้ใช้จับคู่ใหม่ด้วย PIN ซึ่งเป็นจังหวะที่ MITM โจมตีได้ — ข้อ 2) — กุญแจที่ PC ลบแล้วใช้ไม่ได้อยู่ดี
11. **ไม่มี forward secrecy ของ session** — `Ks = HMAC(K, "session"‖channel‖sn‖cn)` และ `sn`/`cn` ส่งแบบเปิด:
    ใครที่**บันทึก traffic ไว้** แล้วภายหลังได้ `K` (ขโมยมือถือแล้วอ่าน localStorage, malware บัญชีเดียวกันเรียก DPAPI, ไฟล์ backup)
    ถอดทุก session ที่บันทึกไว้ได้ รวมถึงข้อความที่พิมพ์ — ทางแก้ในอนาคต: แลก X25519 ชั่วคราวต่อ session (primitive ที่อนุญาตอยู่แล้ว)
    ผสมเข้า `Ks` และอยู่ใน MAC (ต้อง bump protocol); v0.4 ทำตาม spec ที่กำหนดสูตร `Ks` ไว้
12. **ขนาดและจังหวะของข้อความรั่ว** — โหมดพิมพ์สดส่งกล่องเล็กๆ ทุกครั้งที่พิมพ์ (Backspace/ข้อความขนาดต่างกัน):
    คนดักฟังเห็นจังหวะการกดปุ่ม ความยาวคำ/รหัสผ่าน และรูปแบบการลบ (เนื้อหายังอ่านไม่ได้); เสียงส่งเฉพาะตอน PC มีเสียง
    จึงเห็นว่า PC กำลังเล่นเสียงอยู่หรือไม่ — แนะนำโหมด "พิมพ์แล้วส่ง" สำหรับรหัสผ่านบนเครือข่ายที่ไม่ไว้ใจ
13. **`device_id` และ `pc_name` ในคำตอบของ `finish` ไม่ได้อยู่ใน `proof_s`** — MITM สลับ `device_id` ได้ (ผล: เชื่อมต่อไม่ได้
    = DoS เท่านั้น) หรือแสดงชื่อ PC ปลอมจนกว่า `hello` (เข้ารหัส) จะมาแทน
14. **`mode` ไม่อยู่ใน `T`** — ไม่เป็นช่องโหว่เพราะ secret ของสองโหมดต่างกัน (ถ้าแก้ protocol ครั้งหน้าควรใส่)

## การออกแบบการเข้ารหัส (Protocol v3) — สรุป

รายละเอียดเต็มอยู่ใน `docs/PROTOCOL.md` → "Protocol v3: การจับคู่และ session"

- **ไม่คิด primitive เอง** — ใช้เฉพาะ X25519, HMAC-SHA512 (RFC 2104) และ XSalsa20-Poly1305 (`crypto_secretbox` = `nacl.secretbox`)
  - Rust: `x25519-dalek`, `hmac` + `sha2`, `crypto_secretbox` (RustCrypto/dalek)
  - เว็บ: `tweetnacl-js` (nacl-fast) ที่ vendor ไว้ใน `web/vendor/` (ไม่โหลดจาก CDN); HMAC เขียนครอบ `nacl.hash` ตาม RFC 2104
    และเทสต์ด้วย test vector ของ RFC 4231
  - ค่าสุ่มฝั่งเว็บใช้ `crypto.getRandomValues` (ผ่าน `nacl.randomBytes`) ซึ่งใช้ได้บน http (ไม่ใช่ secure-context API) —
    ถ้าไม่มี nacl จะ throw และหน้าเว็บแสดงว่าเบราว์เซอร์ไม่รองรับ (ไม่มี fallback ที่สุ่มไม่ดี)
- จับคู่: X25519 ชั่วคราวทั้งสองฝั่ง + พิสูจน์ความรู้ secret ทั้งสองทาง (`proof_c`, `proof_s`) ผูกกับ transcript `T`
- session: challenge/response ด้วย `K` → `Ks` ใหม่ทุก connection (ผสม nonce สุ่มของ **ทั้งสองฝั่ง** `sn` และ `cn` —
  PC ปลอมที่ replay challenge เก่าก็ไม่ทำให้มือถือใช้ (key, nonce) ซ้ำ เพราะ `cn` สุ่มใหม่เสมอ); nonce = ทิศทาง + counter ที่นับเองทั้งสองฝั่ง
  (ข้อความถูกแก้, ส่งซ้ำ, สลับลำดับ หรือหาย → ถอดไม่ผ่าน → close 4002)
- กุญแจฝั่ง PC เก็บแบบ DPAPI; ฝั่งมือถือเก็บใน localStorage (ผูกกับ origin `http://ip:port`)

## ไฟล์ที่ vendor มา

| ไฟล์ | ที่มา | SHA-256 |
|---|---|---|
| `web/vendor/nacl-fast.js` | `tweetnacl` 1.0.3 (npm, ไม่ minify เพื่อให้อ่านตรวจได้) — public domain (Unlicense); tarball ตรงกับ npm integrity `sha512-6rt+RN7aOi1nGMyC4Xa5DdYiukl2UWCbcJft7YhxReBGQD7OAM8Pbxw6YMo4r2diNEA8FEmu32YOn9rhaiE5yw==` | `6bcd37a3b20dce913f82d4b23e4e2b661058b4b953df8a3f8c45d56ac4f72447` |
| `web/vendor/LICENSE-tweetnacl.txt` | `tweetnacl` 1.0.3 | `88d9b4eb60579c191ec391ca04c16130572d7eedc4a86daa58bf28c6e14c9bcd` |

server ตรวจ SHA-256 ของไฟล์เหล่านี้ในเทสต์ (`tests/vendor.rs`) — แก้ไฟล์โดยไม่อัปเดตตารางนี้ เทสต์จะล้ม

## Supply chain และการ release

- `Cargo.lock` อยู่ใน git; CI รัน `cargo audit` ทุก push/PR
- release ต้องมี `SHA256SUMS` + `SHA256SUMS.minisig` (Ed25519, minisign) — public key อยู่ใน `assets/update-signing.pub` ฝังเข้า exe (`update::SIGNING_PUBKEY`)
- เซ็นบนเครื่องผู้ดูแลเท่านั้นด้วย `scripts/release.ps1` + `tools/sign` (ใช้ crate `minisign` ทางการ, ไฟล์เข้ากันได้กับ `minisign` CLI) — CI ไม่มี private key
- `release.ps1` ไม่ยอมเซ็นถ้า public key ใน `assets/` ไม่ตรงกับ key ที่ใช้เซ็น และไม่ยอมใช้ key ที่อยู่ใน repo
- private key อยู่นอก repo (`%USERPROFILE%\.quick-touchpad-signing\`) และ `*.key` อยู่ใน `.gitignore`
  ทำ key หาย = เวอร์ชันที่ติดตั้งไปแล้วจะไม่ยอมรับอัปเดตใหม่ ผู้ใช้ต้องดาวน์โหลด installer ใหม่เอง
- กัน downgrade/สลับไฟล์: เวอร์ชันจาก tag ต้องใหม่กว่าเวอร์ชันที่รันอยู่ **และ** ต้องมีบรรทัด `QuickTouchpad-Setup-<เวอร์ชันนั้น>.exe` ใน `SHA256SUMS`
  ที่เซ็นแล้ว พร้อม hash ที่ตรงกับไฟล์ — tag ปลอมจึงชี้ไปไฟล์เก่าที่เคยเซ็นไม่ได้ (ชื่อไฟล์มีเวอร์ชันอยู่); ชื่อซ้ำในไฟล์ = ไม่เชื่อ
- URL ของ API/หน้า release/ไฟล์ถูกตรึงไว้ที่ repo นี้บน github.com; `https_only` + Schannel (root ของ Windows)
- API URL ปลอมสำหรับทดสอบการอัปเดต (`QT_UPDATE_API`) มีเฉพาะ debug build (`cfg(debug_assertions)`)

## รายงานช่องโหว่

เปิด issue แบบ private security advisory ที่ GitHub ของโปรเจกต์ (Security → Report a vulnerability)
อย่าเปิด issue สาธารณะสำหรับช่องโหว่ที่ยังไม่ได้แก้
