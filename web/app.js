// Quick Touchpad — mobile web client (vanilla JS, ไม่มี build step, ไม่โหลดอะไรจากภายนอก)
// protocol: ดู docs/PROTOCOL.md (v3: ทุกข้อความเข้ารหัสด้วย web/qt-crypto.js)
'use strict';

// ===================== ค่าคงที่ที่ปรับจูนได้ =====================
const CFG = {
  PROTOCOL: 3,
  // ท่าทาง
  TAP_MAX_MOVE_PX: 10,        // ขยับรวมน้อยกว่านี้ = แตะ
  TAP_MAX_MS: 250,            // นิ้วแตะจอไม่เกินนี้ = แตะ
  TAP_DRAG_WAIT_MS: 200,      // หลังแตะ รอเท่านี้ก่อนส่งคลิก (เผื่อแตะแล้วลาก / ดับเบิลคลิก)
  // การขยับเมาส์: gain = sensitivity × (1 + ACCEL × clamp(speed − OFFSET, 0, MAX))
  ACCEL: 0.8,
  ACCEL_SPEED_OFFSET: 0.25,   // px/ms
  ACCEL_SPEED_MAX: 2.5,       // px/ms
  // scroll: wheel units ต่อ 1 px ของนิ้ว (× ความเร็วเลื่อนหน้า) — 120 = 1 notch
  SCROLL_UNITS_PER_PX: 2.0,
  // การเชื่อมต่อ
  PING_INTERVAL_MS: 3000,
  PONG_TIMEOUT_MS: 8000,      // ไม่ได้ยินอะไรจาก server นานเท่านี้ → ต่อใหม่
  RECONNECT_MIN_MS: 300,
  RECONNECT_MAX_MS: 3000,
  RECONNECT_JITTER: 0.3,      // ±30%
  VIBRATE_MS: 8,
  // คีย์บอร์ด
  KEY_REPEAT_DELAY_MS: 400,   // กดปุ่ม toolbar ค้าง (ลูกศร/Backspace/Del) → เริ่ม repeat หลังเท่านี้
  KEY_REPEAT_INTERVAL_MS: 50,
  MOD_DOUBLE_TAP_MS: 350,     // แตะ modifier ซ้ำภายในเวลานี้ = ล็อก
  MOD_LONG_PRESS_MS: 500,     // กด modifier ค้างนานเท่านี้ = ล็อก
  LIVE_IDLE_RESET_MS: 3000,   // โหมดพิมพ์สด: ว่างนานเท่านี้ → ล้างช่องพิมพ์ (เมื่อไม่ได้ composing)
  I16_MAX: 32767,
  DEFAULT_SETTINGS: { sensitivity: 1.6, scrollSpeed: 1.5, naturalScroll: true, tapToDrag: true, audioLatency: 'normal', kbdMode: 'live', kbdEnterAfter: false },
  // qt.token = v0.3 (ไม่เข้ารหัส) — เจอแล้วลบทิ้งและขอให้จับคู่ใหม่
  STORAGE: { device: 'qt.device', key: 'qt.key', legacyToken: 'qt.token', legacyDeviceId: 'qt.deviceId', pcName: 'qt.pcName', settings: 'qt.settings', hintSeen: 'qt.hintSeen', bookmarkSeen: 'qt.bookmarkSeen' },
};

// ข้อความ protocol (ต้องตรงกับ src/protocol.rs)
const MSG = { MOVE: 0x01, BUTTON: 0x02, CLICK: 0x03, SCROLL: 0x04, PING: 0x09, PONG: 0x0A };
const BTN = { LEFT: 0, RIGHT: 1, MIDDLE: 2 };
const CLOSE_UNPAIRED = 4001;
const CLOSE_DECRYPT = 4002; // ข้อความเสีย/ถูกแก้ → ต่อใหม่ (ไม่ใช่ยกเลิกการจับคู่)
const QC = window.QtCrypto;

// ===================== ข้อความ UI =====================
const STRINGS = {
  th: {
    pairTitle: 'เชื่อมต่อ PC',
    pinLabel: 'ใส่ PIN 4 หลักที่แสดงบน PC',
    pairHint: 'ดู PIN ได้ที่หน้าต่าง Quick Touchpad บน PC',
    iosHelp: 'iPhone/iPad: ถ้าเพิ่มไอคอนลงหน้าจอหลัก ต้องจับคู่ซ้ำอีก 1 ครั้งจากไอคอนนั้น เพราะ iOS แยกข้อมูลของไอคอนออกจาก Safari',
    pairing: 'กำลังจับคู่…',
    wrongPin: 'PIN ไม่ถูกต้อง — เหลืออีก {n} ครั้ง',
    locked: 'ใส่ PIN ผิดหลายครั้ง — ไปกด "สร้าง PIN ใหม่" ที่ PC',
    badRequest: 'PIN ต้องเป็นตัวเลข 4 หลัก',
    cannotConnect: 'เชื่อมต่อ PC ไม่ได้ — ตรวจว่ามือถืออยู่ Wi-Fi/VPN เดียวกับ PC และโปรแกรมเปิดอยู่',
    unpairedByPc: 'PC ยกเลิกการจับคู่แล้ว กรุณาใส่ PIN ใหม่',
    securityUpdate: 'อัปเดตความปลอดภัย — กรุณาจับคู่ใหม่ 1 ครั้ง',
    pairingClosed: 'เปิดหน้าต่าง Quick Touchpad บน PC ก่อน',
    qrUsed: 'QR นี้ใช้ไปแล้ว — สแกน QR ใหม่บนหน้าต่างของ PC หรือใส่ PIN',
    pcNotVerified: 'ยืนยันตัวตนของ PC ไม่ผ่าน — ไม่ได้บันทึกการจับคู่ (อาจมีคนดักกลางทาง) ลองใหม่อีกครั้ง',
    pausedByPc: 'PC หยุดรับคำสั่งชั่วคราว',
    bookmarkTip: 'บันทึก bookmark หรือเพิ่มลงหน้าจอหลัก แล้วเปิดได้ทันทีทุกครั้งที่ PC เปิดอยู่',
    gotIt: 'เข้าใจแล้ว',
    serverError: 'PC ตอบกลับผิดปกติ ลองใหม่อีกครั้ง',
    connected: 'เชื่อมต่อแล้ว · {pc}',
    reconnecting: 'กำลังเชื่อมต่อใหม่…',
    connecting: 'กำลังเชื่อมต่อ…',
    padHint: 'ลาก 1 นิ้ว = ขยับเมาส์\nแตะ = คลิก · แตะ 2 นิ้ว = คลิกขวา\nลาก 2 นิ้ว = เลื่อนหน้า\nแตะแล้วแตะค้างลาก = ลาก',
    leftClick: 'คลิกซ้าย',
    rightClick: 'คลิกขวา',
    settingsTitle: 'ตั้งค่า',
    sensitivity: 'ความไวเมาส์',
    scrollSpeed: 'ความเร็วเลื่อนหน้า',
    naturalScroll: 'เลื่อนแบบธรรมชาติ',
    tapToDrag: 'แตะแล้วลาก',
    unpair: 'ยกเลิกการจับคู่',
    close: 'ปิด',
    soundOn: 'เปิดเสียงจาก PC',
    soundOff: 'ปิดเสียงจาก PC',
    audioLoading: 'กำลังโหลดเสียง…',
    audioDisabled: 'PC ปิดการส่งเสียงไว้',
    audioNeedTap: 'แตะเพื่อเปิดเสียงต่อ',
    audioUnsupported: 'เบราว์เซอร์นี้เล่นเสียงไม่ได้',
    audioLatency: 'ความหน่วงเสียง',
    latency_low: 'ต่ำ ({ms} ms)',
    latency_normal: 'ปกติ ({ms} ms)',
    latency_stable: 'เสถียร ({ms} ms)',
    audioIosHint: 'iPhone: ถ้าไม่มีเสียง ให้ปิดสวิตช์ปิดเสียง (silent) ด้านข้างเครื่อง และเพิ่มระดับเสียง',
    kbdOpen: 'เปิดคีย์บอร์ด',
    kbdClose: 'ปิดคีย์บอร์ด',
    modeLive: 'พิมพ์สด',
    modeSend: 'พิมพ์แล้วส่ง',
    send: 'ส่ง',
    enterAfter: 'กด Enter หลังส่ง',
    composePlaceholder: 'พิมพ์ข้อความ แล้วกด "ส่ง"',
    previewEmpty: 'ตัวอักษรที่พิมพ์จะขึ้นบน PC ทันที',
    kbdOffline: 'ไม่ได้เชื่อมต่อ — ตัวอักษรที่พิมพ์ถูกทิ้ง',
    composeOffline: 'ยังไม่ได้เชื่อมต่อ — ข้อความยังอยู่ในช่อง',
    composeSent: 'ส่งแล้ว',
    keyCopy: 'คัดลอก',
    keyPaste: 'วาง',
    keyCut: 'ตัด',
    keyUndo: 'ย้อนกลับ',
    keySelectAll: 'เลือกทั้งหมด',
  },
  en: {
    pairTitle: 'Connect to PC',
    pinLabel: 'Enter the 4-digit PIN shown on the PC',
    pairHint: 'The PIN is shown in the Quick Touchpad window on the PC',
    iosHelp: 'iPhone/iPad: if you add this page to the Home Screen, pair once more from that icon — iOS keeps its storage separate from Safari',
    pairing: 'Pairing…',
    wrongPin: 'Wrong PIN — {n} attempts left',
    locked: 'Too many wrong PINs — press "New PIN" on the PC',
    badRequest: 'The PIN must be 4 digits',
    cannotConnect: 'Cannot reach the PC — make sure the phone is on the same Wi-Fi/VPN and the app is running',
    unpairedByPc: 'The PC removed this device. Please enter a new PIN',
    securityUpdate: 'Security update — please pair once more',
    pairingClosed: 'Open the Quick Touchpad window on the PC first',
    qrUsed: 'This QR code was already used — scan the new one on the PC or enter the PIN',
    pcNotVerified: 'Could not verify the PC — pairing was not saved (someone may be intercepting). Try again',
    pausedByPc: 'The PC paused input',
    bookmarkTip: 'Bookmark this page or add it to your home screen to open it any time the PC is on',
    gotIt: 'Got it',
    serverError: 'Unexpected reply from the PC, please try again',
    connected: 'Connected · {pc}',
    reconnecting: 'Reconnecting…',
    connecting: 'Connecting…',
    padHint: 'Drag 1 finger = move\nTap = click · 2-finger tap = right click\n2-finger drag = scroll\nTap then hold & drag = drag',
    leftClick: 'Left click',
    rightClick: 'Right click',
    settingsTitle: 'Settings',
    sensitivity: 'Pointer speed',
    scrollSpeed: 'Scroll speed',
    naturalScroll: 'Natural scrolling',
    tapToDrag: 'Tap to drag',
    unpair: 'Unpair',
    close: 'Close',
    soundOn: 'Play PC sound',
    soundOff: 'Stop PC sound',
    audioLoading: 'Loading sound…',
    audioDisabled: 'Sound is turned off on the PC',
    audioNeedTap: 'Tap to resume sound',
    audioUnsupported: 'This browser cannot play sound',
    audioLatency: 'Sound delay',
    latency_low: 'Low ({ms} ms)',
    latency_normal: 'Normal ({ms} ms)',
    latency_stable: 'Stable ({ms} ms)',
    audioIosHint: 'iPhone: if there is no sound, turn off the silent switch on the side and raise the volume',
    kbdOpen: 'Open keyboard',
    kbdClose: 'Close keyboard',
    modeLive: 'Live typing',
    modeSend: 'Type & send',
    send: 'Send',
    enterAfter: 'Press Enter after sending',
    composePlaceholder: 'Type, then press "Send"',
    previewEmpty: 'What you type appears on the PC right away',
    kbdOffline: 'Not connected — typed characters were dropped',
    composeOffline: 'Not connected — your text is kept in the box',
    composeSent: 'Sent',
    keyCopy: 'Copy',
    keyPaste: 'Paste',
    keyCut: 'Cut',
    keyUndo: 'Undo',
    keySelectAll: 'Select all',
  },
};
const LANG = 'th';
function t(key, vars) {
  let s = (STRINGS[LANG] && STRINGS[LANG][key]) || STRINGS.th[key] || key;
  if (vars) for (const k of Object.keys(vars)) s = s.replace('{' + k + '}', vars[k]);
  return s;
}

// ===================== storage (ปลอดภัยแม้ localStorage ใช้ไม่ได้) =====================
const store = {
  get(k) { try { return localStorage.getItem(k); } catch (_) { return null; } },
  set(k, v) { try { localStorage.setItem(k, v); } catch (_) { /* private mode */ } },
  del(k) { try { localStorage.removeItem(k); } catch (_) { /* ignore */ } },
};

function loadSettings() {
  const s = Object.assign({}, CFG.DEFAULT_SETTINGS);
  try {
    const saved = JSON.parse(store.get(CFG.STORAGE.settings) || '{}');
    for (const k of Object.keys(s)) if (typeof saved[k] === typeof s[k]) s[k] = saved[k];
  } catch (_) { /* ใช้ค่าเริ่มต้น */ }
  s.sensitivity = clamp(s.sensitivity, 0.5, 5);
  s.scrollSpeed = clamp(s.scrollSpeed, 0.5, 5);
  if (!['low', 'normal', 'stable'].includes(s.audioLatency)) s.audioLatency = CFG.DEFAULT_SETTINGS.audioLatency;
  if (!['live', 'send'].includes(s.kbdMode)) s.kbdMode = CFG.DEFAULT_SETTINGS.kbdMode;
  return s;
}

// ===================== utils =====================
const $ = (id) => document.getElementById(id);
const now = () => performance.now();
function clamp(v, lo, hi) { return Math.min(hi, Math.max(lo, v)); }
function clampI16(v) { return clamp(Math.trunc(v), -CFG.I16_MAX, CFG.I16_MAX); }
function vibrate() { try { if (navigator.vibrate) navigator.vibrate(CFG.VIBRATE_MS); } catch (_) { /* ignore */ } }

// ===================== state =====================
/// อ่านการจับคู่ที่บันทึกไว้ — {deviceId, key} หรือ null
function loadPairing() {
  const id = store.get(CFG.STORAGE.device);
  const key = QC.unb64(store.get(CFG.STORAGE.key) || '', 32);
  return id && /^[0-9a-f]{1,32}$/.test(id) && key ? { deviceId: id, key } : null;
}
/// v0.3 เก็บ token แบบไม่เข้ารหัส — ลบทิ้ง คืน true ถ้าเคยมี
function dropLegacyToken() {
  const had = store.get(CFG.STORAGE.legacyToken) !== null;
  store.del(CFG.STORAGE.legacyToken);
  store.del(CFG.STORAGE.legacyDeviceId);
  return had;
}

const app = {
  pairing: loadPairing(),   // {deviceId, key: Uint8Array(32)} — key คือ K (ความลับ, อยู่ใน localStorage ของหน้านี้เท่านั้น)
  pcName: store.get(CFG.STORAGE.pcName) || '',
  settings: loadSettings(),
  keyboardAllowed: true,    // จาก hello/state ของ PC
  paused: false,
};

// ===================== การเชื่อมต่อ =====================
const conn = {
  ws: null,
  connected: false,       // ได้รับ hello (เข้ารหัส) แล้ว
  cipher: null,           // QtCrypto.SessionCipher หลังตอบ challenge
  unpairedConfirmed: false, // PC ยืนยันการยกเลิกจับคู่ด้วยข้อความที่เข้ารหัส (close 4001 อย่างเดียวปลอมได้)
  everConnected: false,
  startedAt: 0,
  lastRx: 0,
  backoff: CFG.RECONNECT_MIN_MS,
  reconnectTimer: 0,
  pingTimer: 0,
  stopped: true,          // true = ไม่ต้องต่อใหม่ (อยู่หน้าจับคู่)
};

function wsUrl() {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  return proto + '://' + location.host + '/ws?d=' + encodeURIComponent(app.pairing ? app.pairing.deviceId : '');
}

/// ข้อความ JSON (เข้ารหัส) จาก PC: hello / state
function onServerJson(msg) {
  if (!msg || typeof msg !== 'object') return;
  if (msg.type === 'unpaired') { conn.unpairedConfirmed = true; return; }
  if (msg.type === 'hello' || msg.type === 'state') {
    if (msg.type === 'hello') {
      conn.connected = true;
      conn.everConnected = true;
      conn.backoff = CFG.RECONNECT_MIN_MS;
      if (msg.pc_name) { app.pcName = String(msg.pc_name); store.set(CFG.STORAGE.pcName, app.pcName); }
    }
    app.keyboardAllowed = msg.keyboard !== false;
    app.paused = msg.paused === true;
    applyPcState();
    updateStatus();
  }
}

/// ซ่อน ⌨ เมื่อ PC ปิดคีย์บอร์ด, ปล่อยปุ่มที่ค้างเมื่อ PC หยุดรับคำสั่ง
function applyPcState() {
  const kb = $('kbd-btn');
  kb.hidden = !app.keyboardAllowed;
  if (!app.keyboardAllowed) kbd.close();
  if (app.paused) { gestures.resetAll(false); buttons.resetAll(false); kbd.releaseMods(false); }
}

function connect() {
  clearTimeout(conn.reconnectTimer);
  conn.reconnectTimer = 0;
  if (conn.stopped || !app.pairing) return;
  if (conn.ws) return; // กำลังต่อ / ต่ออยู่แล้ว
  let sock;
  try {
    sock = new WebSocket(wsUrl());
  } catch (_) {
    scheduleReconnect();
    return;
  }
  sock.binaryType = 'arraybuffer';
  conn.ws = sock;
  conn.startedAt = now();
  conn.lastRx = now();
  updateStatus();

  const pairingAtStart = app.pairing;
  sock.onmessage = (e) => {
    if (conn.ws !== sock) return;
    conn.lastRx = now();
    if (typeof e.data === 'string') {
      // ข้อความเดียวที่ไม่เข้ารหัสคือ challenge (ก่อนยืนยันตัวตน)
      if (conn.cipher) return;
      let msg = null;
      try { msg = JSON.parse(e.data); } catch (_) { return; }
      const sn = msg && msg.type === 'challenge' ? QC.unb64(msg.sn, QC.NONCE_BYTES) : null;
      if (!sn) return;
      const a = QC.answerChallenge(pairingAtStart.key, 'ws', sn);
      conn.cipher = a.cipher;
      try { sock.send(a.msg); } catch (_) { /* onclose จะตามมา */ }
      return;
    }
    if (!conn.cipher) return;
    const m = conn.cipher.openMsg(e.data);
    if (m === null) {
      // ถอดไม่ผ่าน (ถูกแก้กลางทาง) → ทิ้ง connection แล้วต่อใหม่
      dropConnection();
      scheduleReconnect();
      return;
    }
    if (m.json) onServerJson(m.json);
    // m.bin: pong (0x0A) — แค่อัปเดต lastRx ก็พอ
  };
  sock.onclose = (e) => {
    if (conn.ws !== sock) return;
    const confirmed = conn.unpairedConfirmed;
    dropConnection();
    if (e.code === CLOSE_UNPAIRED) {
      if (confirmed) unpair(t('unpairedByPc'));
      // 4001 ที่ไม่มีข้อความยืนยัน (PC ไม่รู้จักมือถือนี้ — หรือมีคนปลอม close code):
      // ไปหน้าจับคู่แต่**ไม่ลบกุญแจ** — เปิดหน้าใหม่จะลองเชื่อมต่อด้วยกุญแจเดิมอีกครั้ง
      else { PcAudio.stop(); kbd.close(); showPair(t('unpairedByPc')); }
      return;
    }
    scheduleReconnect(); // รวม 4002 (ข้อความเสีย) → ต่อใหม่
  };
  sock.onerror = () => { /* onclose จะตามมาเสมอ */ };
}

/// ทิ้ง connection ปัจจุบัน (ไม่สนใจ event ของมันอีก) + ล้างสถานะปุ่ม
function dropConnection() {
  const sock = conn.ws;
  conn.ws = null;
  conn.connected = false;
  conn.cipher = null;
  conn.unpairedConfirmed = false;
  if (sock) {
    sock.onmessage = sock.onclose = sock.onerror = null;
    try { sock.close(); } catch (_) { /* ignore */ }
  }
  gestures.resetAll(false);
  buttons.resetAll(false);
  kbd.releaseMods(false); // server ปล่อยปุ่มที่ค้างให้เองเมื่อ connection ปิด
  updateStatus();
}

function scheduleReconnect() {
  if (conn.stopped || conn.reconnectTimer) return;
  const jitter = 1 + (Math.random() * 2 - 1) * CFG.RECONNECT_JITTER;
  const delay = Math.round(conn.backoff * jitter);
  conn.backoff = Math.min(conn.backoff * 2, CFG.RECONNECT_MAX_MS);
  conn.reconnectTimer = setTimeout(() => { conn.reconnectTimer = 0; connect(); }, delay);
}

/// ต่อใหม่ทันที (กลับมาที่หน้า / เน็ตกลับมา)
function reconnectNow() {
  if (conn.stopped) return;
  conn.backoff = CFG.RECONNECT_MIN_MS;
  if (conn.ws && conn.connected && now() - conn.lastRx < CFG.PONG_TIMEOUT_MS) return; // ยังดีอยู่
  dropConnection();
  connect();
}

function heartbeat() {
  if (conn.stopped) return;
  const sock = conn.ws;
  if (!sock) { if (!conn.reconnectTimer) connect(); return; }
  if (now() - conn.lastRx > CFG.PONG_TIMEOUT_MS) {
    // เงียบนานเกิน (รวมถึงค้างที่ CONNECTING) → ต่อใหม่
    dropConnection();
    scheduleReconnect();
    return;
  }
  if (conn.connected) sendRaw(new Uint8Array([MSG.PING]));
}

function startConnection() {
  conn.stopped = false;
  conn.backoff = CFG.RECONNECT_MIN_MS;
  clearInterval(conn.pingTimer);
  conn.pingTimer = setInterval(heartbeat, CFG.PING_INTERVAL_MS);
  connect();
}

function stopConnection() {
  conn.stopped = true;
  clearInterval(conn.pingTimer);
  clearTimeout(conn.reconnectTimer);
  conn.pingTimer = conn.reconnectTimer = 0;
  dropConnection();
}

// ===================== ส่งข้อความ =====================
/// ส่งเฉพาะตอนเชื่อมต่ออยู่ — ไม่เชื่อมต่อ = ทิ้ง (ห้ามเก็บเข้าคิว)
function sendRaw(bytes) {
  const sock = conn.ws;
  if (!sock || !conn.connected || !conn.cipher || sock.readyState !== WebSocket.OPEN) return false;
  const boxed = conn.cipher.sealBin(bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : bytes);
  if (!boxed) return false;
  try { sock.send(boxed); return true; } catch (_) { return false; }
}
function sendXY(type, dx, dy) {
  const b = new DataView(new ArrayBuffer(5));
  b.setUint8(0, type);
  b.setInt16(1, clampI16(dx), true);
  b.setInt16(3, clampI16(dy), true);
  return sendRaw(b.buffer);
}
// ปุ่ม/คลิก: ส่ง movement ที่ค้างอยู่ก่อนเสมอ (ไม่งั้นการลากจะจบก่อนตำแหน่งสุดท้าย)
const send = {
  move: (dx, dy) => sendXY(MSG.MOVE, dx, dy),
  scroll: (dx, dy) => sendXY(MSG.SCROLL, dx, dy),
  button: (btn, down) => { motion.flushNow(); return sendRaw(new Uint8Array([MSG.BUTTON, btn, down ? 1 : 0])); },
  click: (btn) => { motion.flushNow(); return sendRaw(new Uint8Array([MSG.CLICK, btn])); },
};
function click(btn, times) {
  if (!conn.connected) return;
  for (let i = 0; i < (times || 1); i++) send.click(btn);
  vibrate();
}

// ===================== รวม movement ต่อเฟรม =====================
const motion = {
  mx: 0, my: 0, sx: 0, sy: 0, raf: 0,
  addMove(dx, dy) { if (!conn.connected) return; this.mx += dx; this.my += dy; this.schedule(); },
  addScroll(dx, dy) { if (!conn.connected) return; this.sx += dx; this.sy += dy; this.schedule(); },
  schedule() { if (!this.raf) this.raf = requestAnimationFrame(() => this.flush()); },
  flushNow() { if (this.raf) { cancelAnimationFrame(this.raf); this.flush(); } },
  flush() {
    this.raf = 0;
    // ส่งเฉพาะส่วนจำนวนเต็ม เก็บเศษ sub-pixel ไว้รอบถัดไป
    const mx = Math.trunc(this.mx), my = Math.trunc(this.my);
    if (mx || my) { send.move(mx, my); this.mx -= mx; this.my -= my; }
    const sx = Math.trunc(this.sx), sy = Math.trunc(this.sy);
    if (sx || sy) { send.scroll(sx, sy); this.sx -= sx; this.sy -= sy; }
  },
  reset() {
    if (this.raf) { cancelAnimationFrame(this.raf); this.raf = 0; }
    this.mx = this.my = this.sx = this.sy = 0;
  },
};

// ===================== ท่าทางบน pad =====================
const gestures = {
  pad: null,
  touches: new Map(),     // identifier → {x, y, t}
  g: null,                // gesture ปัจจุบัน
  pendingClick: 0,        // timer ของคลิกที่รอ (แตะแล้วลาก)
  dragging: false,        // กดซ้ายค้างจากท่าแตะแล้วลาก

  init(pad) {
    this.pad = pad;
    const opts = { passive: false };
    pad.addEventListener('touchstart', (e) => this.onStart(e), opts);
    pad.addEventListener('touchmove', (e) => this.onMove(e), opts);
    pad.addEventListener('touchend', (e) => this.onEnd(e), opts);
    pad.addEventListener('touchcancel', (e) => this.onCancel(e), opts);
    pad.addEventListener('contextmenu', (e) => e.preventDefault());
  },

  /// touch นี้เริ่มบน pad ไหม (ปุ่มกับ pad ใช้พร้อมกันได้)
  ours(touch) { return this.pad.contains(touch.target); },

  centroid() {
    let x = 0, y = 0, n = 0;
    for (const p of this.touches.values()) { x += p.x; y += p.y; n++; }
    return n ? { x: x / n, y: y / n } : null;
  },

  onStart(e) {
    e.preventDefault();
    hideHint();
    for (const tch of e.changedTouches) {
      if (!this.ours(tch)) continue;
      if (this.touches.size === 0) this.begin(e.timeStamp);
      this.touches.set(tch.identifier, { x: tch.clientX, y: tch.clientY, t: e.timeStamp });
    }
    if (!this.g) return;
    this.g.maxFingers = Math.max(this.g.maxFingers, this.touches.size);
    this.g.center = this.centroid();
    if (this.touches.size >= 2 && this.g.mode === 'move') {
      this.g.mode = 'scroll';  // นิ้วที่สองลงมาระหว่างขยับ → เปลี่ยนเป็น scroll
      motion.sx = motion.sy = 0;
    }
    this.pad.classList.add('active');
  },

  begin(ts) {
    const afterTap = !!this.pendingClick;
    if (afterTap) { clearTimeout(this.pendingClick); this.pendingClick = 0; }
    this.g = { start: ts, maxFingers: 0, travel: 0, mode: 'pending', afterTap, center: null, lastTs: ts };
  },

  onMove(e) {
    e.preventDefault();
    const g = this.g;
    if (!g) return;
    const prevCenter = g.center;
    let single = null;
    for (const tch of e.changedTouches) {
      const p = this.touches.get(tch.identifier);
      if (!p) continue;
      if (this.touches.size === 1) single = { dx: tch.clientX - p.x, dy: tch.clientY - p.y };
      p.x = tch.clientX; p.y = tch.clientY;
    }
    const center = this.centroid();
    g.center = center;
    if (!center || !prevCenter) return;
    const dt = Math.max(1, e.timeStamp - g.lastTs);
    g.lastTs = e.timeStamp;

    if (this.touches.size === 1 && g.maxFingers === 1 && single) {
      const dist = Math.hypot(single.dx, single.dy);
      g.travel += dist;
      if (g.mode === 'pending' && g.travel >= CFG.TAP_MAX_MOVE_PX) {
        if (g.afterTap && app.settings.tapToDrag && conn.connected) {
          g.mode = 'drag';
          this.dragging = true;
          send.button(BTN.LEFT, true);
          vibrate();
        } else {
          g.mode = 'move';
        }
      }
      if (g.mode === 'move' || g.mode === 'drag') {
        const speed = dist / dt; // px/ms
        const gain = app.settings.sensitivity *
          (1 + CFG.ACCEL * clamp(speed - CFG.ACCEL_SPEED_OFFSET, 0, CFG.ACCEL_SPEED_MAX));
        motion.addMove(single.dx * gain, single.dy * gain);
      }
    } else if (this.touches.size >= 2) {
      const dx = center.x - prevCenter.x, dy = center.y - prevCenter.y;
      g.travel += Math.hypot(dx, dy);
      if (g.mode === 'pending' && g.travel >= CFG.TAP_MAX_MOVE_PX) g.mode = 'scroll';
      if (g.mode === 'scroll') {
        const k = app.settings.scrollSpeed * CFG.SCROLL_UNITS_PER_PX;
        // Windows: wheel บวก = เลื่อนขึ้น, hwheel บวก = เลื่อนขวา
        // ธรรมชาติ: เนื้อหาเคลื่อนตามนิ้ว (นิ้วขึ้น → เลื่อนลง)
        const nat = app.settings.naturalScroll ? 1 : -1;
        motion.addScroll(-dx * k * nat, dy * k * nat);
      }
    }
  },

  onEnd(e) {
    e.preventDefault();
    for (const tch of e.changedTouches) this.touches.delete(tch.identifier);
    const g = this.g;
    if (!g) return;
    g.center = this.centroid(); // กันกระโดดเมื่อจำนวนนิ้วเปลี่ยน
    if (this.touches.size > 0) return;
    this.pad.classList.remove('active');
    this.g = null;

    if (g.mode === 'drag') { this.endDrag(); return; }
    const isTap = g.mode === 'pending' && g.travel < CFG.TAP_MAX_MOVE_PX &&
      e.timeStamp - g.start <= CFG.TAP_MAX_MS;
    if (!isTap) {
      if (g.afterTap && g.mode === 'pending') click(BTN.LEFT); // แตะค้างนิ่งๆ หลังแตะ → คลิกของการแตะครั้งแรก
      return;
    }
    if (g.maxFingers >= 3) { click(BTN.MIDDLE); return; }
    if (g.maxFingers === 2) { click(BTN.RIGHT); return; }
    if (g.afterTap) { click(BTN.LEFT, 2); return; } // แตะ 2 ครั้งเร็วๆ = ดับเบิลคลิก
    if (app.settings.tapToDrag) {
      this.pendingClick = setTimeout(() => { this.pendingClick = 0; click(BTN.LEFT); }, CFG.TAP_DRAG_WAIT_MS);
    } else {
      click(BTN.LEFT);
    }
  },

  onCancel(e) {
    e.preventDefault();
    this.resetAll(true);
  },

  endDrag() {
    if (this.dragging) { this.dragging = false; send.button(BTN.LEFT, false); }
  },

  /// ล้างสถานะทั้งหมด (`notify` = ส่งปล่อยปุ่มไป server ด้วย ถ้ายังเชื่อมต่ออยู่)
  resetAll(notify) {
    if (notify) this.endDrag(); else this.dragging = false;
    this.touches.clear();
    this.g = null;
    clearTimeout(this.pendingClick);
    this.pendingClick = 0;
    motion.reset();
    if (this.pad) this.pad.classList.remove('active');
  },
};

// ===================== ปุ่มล่าง (กดค้าง = ปุ่มค้าง) =====================
const buttons = {
  held: new Map(), // pointerId → btn

  init(elems) {
    for (const el of elems) {
      const btn = Number(el.dataset.btn);
      // touchstart preventDefault: แตะปุ่มตอนคีย์บอร์ดเปิดอยู่ต้องไม่ทำให้ช่องพิมพ์ blur (pointer event ยังมาตามปกติ)
      el.addEventListener('touchstart', (e) => e.preventDefault(), { passive: false });
      el.addEventListener('pointerdown', (e) => {
        e.preventDefault();
        try { el.setPointerCapture(e.pointerId); } catch (_) { /* ignore */ }
        if (!conn.connected) return;
        this.held.set(e.pointerId, { btn, el });
        el.classList.add('down');
        send.button(btn, true);
        vibrate();
      });
      const up = (e) => this.release(e.pointerId, true);
      el.addEventListener('pointerup', up);
      el.addEventListener('pointercancel', up);
      el.addEventListener('lostpointercapture', up);
      el.addEventListener('contextmenu', (e) => e.preventDefault());
    }
  },

  release(pointerId, notify) {
    const h = this.held.get(pointerId);
    if (!h) return;
    this.held.delete(pointerId);
    // ถ้ายังมีนิ้วอื่นกดปุ่มเดียวกันอยู่ ไม่ต้องปล่อย
    for (const o of this.held.values()) if (o.btn === h.btn) return;
    h.el.classList.remove('down');
    if (notify) send.button(h.btn, false);
  },

  resetAll(notify) {
    for (const id of Array.from(this.held.keys())) this.release(id, notify);
    this.held.clear();
    document.querySelectorAll('.mouse-btn.down').forEach((el) => el.classList.remove('down'));
  },
};

// ===================== UI: หน้าจอ =====================
function applyI18n() {
  document.documentElement.lang = LANG;
  for (const el of document.querySelectorAll('[data-i18n]')) el.textContent = t(el.dataset.i18n);
}

function showView(name) {
  $('pair-view').hidden = name !== 'pair';
  $('pad-view').hidden = name !== 'pad';
  if (name !== 'pad') $('settings').hidden = true;
}

function updateStatus() {
  const dot = $('status-dot'), text = $('status-text');
  if (conn.connected && app.paused) {
    dot.className = 'dot paused';
    text.textContent = t('pausedByPc');
  } else if (conn.connected) {
    dot.className = 'dot ok';
    text.textContent = t('connected', { pc: app.pcName || 'PC' });
  } else {
    dot.className = 'dot';
    text.textContent = t(conn.everConnected ? 'reconnecting' : 'connecting');
  }
}

function hideHint() {
  const h = $('pad-hint');
  if (!h.hidden) { h.hidden = true; store.set(CFG.STORAGE.hintSeen, '1'); }
}

function showPad() {
  showView('pad');
  $('pad-hint').hidden = store.get(CFG.STORAGE.hintSeen) === '1';
  $('bookmark-tip').hidden = store.get(CFG.STORAGE.bookmarkSeen) === '1';
  updateStatus();
  startConnection();
}

function showPair(message, isInfo) {
  stopConnection();
  showView('pair');
  const msg = $('pair-message');
  msg.textContent = message || '';
  msg.classList.toggle('info', !!isInfo);
  const input = $('pin-input');
  input.value = '';
  input.disabled = false;
  fetchInfo();
}

function unpair(message) {
  PcAudio.stop();
  kbd.close();
  app.pairing = null;
  store.del(CFG.STORAGE.device);
  store.del(CFG.STORAGE.key);
  dropLegacyToken();
  showPair(message);
}

// ===================== จับคู่ =====================
function fetchInfo() {
  fetch('/api/info', { cache: 'no-store' })
    .then((r) => (r.ok ? r.json() : null))
    .then((info) => {
      if (info && info.name) {
        app.pcName = String(info.name);
        $('pair-pc-name').textContent = app.pcName;
      }
    })
    .catch(() => { /* แสดงข้อความตอนกดจับคู่แทน */ });
}

async function postJson(path, obj) {
  const res = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(obj),
    cache: 'no-store',
  });
  let body = null;
  try { body = await res.json(); } catch (_) { body = null; }
  return { res, body };
}

/// ข้อความเมื่อจับคู่ไม่สำเร็จ (`mode` = 'qr' | 'pin')
function pairErrorText(res, body, mode) {
  const err = body && body.error;
  if (!res) return t('cannotConnect');
  if (err === 'pairing_closed') return t('pairingClosed');
  if (err === 'locked') return t('locked');
  if (res.status === 401) {
    if (mode === 'qr') return t('qrUsed');
    return t('wrongPin', { n: body && body.attempts_left != null ? body.attempts_left : '?' });
  }
  if (res.status === 400 && mode === 'pin') return t('badRequest');
  return t('serverError');
}

let pairing = false;
/// จับคู่ (protocol v3) — secret: Uint8Array 16 ไบต์จาก QR หรือ PIN (string)
/// บันทึกการจับคู่ก็ต่อเมื่อ PC พิสูจน์ได้ว่ารู้ secret เดียวกัน (proof_s ถูกต้อง)
async function pair(secret, mode) {
  if (pairing) return;
  pairing = true;
  const input = $('pin-input'), msg = $('pair-message');
  input.disabled = true;
  msg.classList.add('info');
  msg.textContent = t('pairing');
  let text = null;
  try {
    const kp = QC.keyPair();
    const r1 = await postJson('/api/pair/start', { cpk: QC.b64(kp.publicKey) });
    const spk = r1.res.ok && r1.body ? QC.unb64(r1.body.spk, 32) : null;
    const sn = r1.res.ok && r1.body ? QC.unb64(r1.body.sn, QC.NONCE_BYTES) : null;
    const step = spk && sn ? QC.pairStep(kp, spk, sn, secret) : null;
    if (!r1.res.ok || !step || typeof r1.body.pair_id !== 'string') {
      text = pairErrorText(r1.res, r1.body, mode);
    } else {
      const r2 = await postJson('/api/pair/finish', { pair_id: r1.body.pair_id, mode, proof_c: QC.b64(step.proofC) });
      const proofS = r2.res.ok && r2.body ? QC.unb64(r2.body.proof_s, 64) : null;
      const deviceId = r2.body && typeof r2.body.device_id === 'string' ? r2.body.device_id : '';
      if (!r2.res.ok) {
        text = pairErrorText(r2.res, r2.body, mode);
      } else {
        const key = proofS ? step.verify(proofS) : null;
        if (!key || !/^[0-9a-f]{1,32}$/.test(deviceId)) {
          text = t('pcNotVerified'); // ไม่บันทึกอะไรเลย
        } else {
          dropLegacyToken();
          app.pairing = { deviceId, key };
          store.set(CFG.STORAGE.device, deviceId);
          store.set(CFG.STORAGE.key, QC.b64(key));
          store.del(CFG.STORAGE.bookmarkSeen); // แสดงคำแนะนำ bookmark อีกครั้งหลังจับคู่
          if (r2.body.pc_name) { app.pcName = String(r2.body.pc_name); store.set(CFG.STORAGE.pcName, app.pcName); }
        }
      }
    }
  } catch (_) {
    text = t('cannotConnect');
  }
  pairing = false;
  input.disabled = false;
  msg.classList.remove('info');
  input.value = '';
  if (text === null) {
    msg.textContent = '';
    input.blur();
    showPad();
    return;
  }
  msg.textContent = text;
  input.focus();
}

function initPairView() {
  const input = $('pin-input');
  input.addEventListener('input', () => {
    const digits = input.value.replace(/\D/g, '').slice(0, 4);
    if (input.value !== digits) input.value = digits;
    if (digits.length === 4) pair(digits, 'pin'); // ส่งอัตโนมัติเมื่อครบ 4 หลัก
  });
  const ua = navigator.userAgent || '';
  const isIOS = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  const standalone = window.navigator.standalone === true ||
    (window.matchMedia && window.matchMedia('(display-mode: standalone)').matches);
  $('ios-help').hidden = !(isIOS && !standalone);
  $('bookmark-ok').addEventListener('click', () => {
    $('bookmark-tip').hidden = true;
    store.set(CFG.STORAGE.bookmarkSeen, '1');
  });
}

// ===================== ตั้งค่า =====================
function initSettings() {
  const s = app.settings;
  const sens = $('sensitivity'), scroll = $('scroll-speed');
  const sensOut = $('sensitivity-out'), scrollOut = $('scroll-speed-out');
  const natural = $('natural-scroll'), drag = $('tap-to-drag');
  const render = () => {
    sens.value = s.sensitivity; sensOut.textContent = s.sensitivity.toFixed(1);
    scroll.value = s.scrollSpeed; scrollOut.textContent = s.scrollSpeed.toFixed(1);
    natural.checked = s.naturalScroll; drag.checked = s.tapToDrag;
  };
  const save = () => { store.set(CFG.STORAGE.settings, JSON.stringify(s)); render(); };
  sens.addEventListener('input', () => { s.sensitivity = clamp(Number(sens.value) || 1.6, 0.5, 5); save(); });
  scroll.addEventListener('input', () => { s.scrollSpeed = clamp(Number(scroll.value) || 1.5, 0.5, 5); save(); });
  natural.addEventListener('change', () => { s.naturalScroll = natural.checked; save(); });
  drag.addEventListener('change', () => { s.tapToDrag = drag.checked; save(); });
  render();

  const lat = $('audio-latency');
  for (const key of PcAudio.latencies()) {
    const opt = document.createElement('option');
    opt.value = key;
    opt.textContent = t('latency_' + key, { ms: PcAudio.latencyMs(key) });
    lat.appendChild(opt);
  }
  lat.value = s.audioLatency;
  lat.addEventListener('change', () => {
    if (PcAudio.latencies().includes(lat.value)) s.audioLatency = lat.value;
    PcAudio.setLatency(s.audioLatency);
    save();
  });

  const sheet = $('settings');
  $('settings-btn').addEventListener('click', () => {
    gestures.resetAll(true);
    buttons.resetAll(true);
    sheet.hidden = false;
  });
  $('settings-close').addEventListener('click', () => { sheet.hidden = true; });
  sheet.addEventListener('click', (e) => { if (e.target === sheet) sheet.hidden = true; });
  $('unpair-btn').addEventListener('click', () => unpair(''));
}

// ===================== เสียงจาก PC (web/audio.js) =====================
const AUDIO_TEXT = { loading: 'audioLoading', disabled: 'audioDisabled', needTap: 'audioNeedTap', unsupported: 'audioUnsupported' };
function initAudio() {
  const btn = $('audio-btn'), status = $('audio-status');
  const render = (st) => {
    const on = st === 'playing' || st === 'loading';
    btn.classList.toggle('on', on);
    btn.classList.toggle('busy', st === 'loading' || st === 'needTap');
    btn.setAttribute('aria-pressed', on ? 'true' : 'false');
    btn.setAttribute('aria-label', t(on ? 'soundOff' : 'soundOn'));
    const key = AUDIO_TEXT[st];
    status.hidden = !key;
    status.textContent = key ? t(key) : '';
    status.classList.toggle('warn', st === 'disabled' || st === 'unsupported' || st === 'needTap');
  };
  PcAudio.init({ getPairing: () => app.pairing, onState: render, latency: app.settings.audioLatency });
  render('off');
  // เปิดเสียงได้เฉพาะจากการแตะ (นโยบาย autoplay) — โหลดหน้าใหม่ = ปิดเสมอ
  btn.addEventListener('click', () => PcAudio.toggle());
  const ua = navigator.userAgent || '';
  const isIOS = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  $('audio-ios-hint').hidden = !isIOS;
}

// ===================== คีย์บอร์ด (logic ที่ไม่แตะ DOM อยู่ใน web/kbd-core.js) =====================
const KC = KbdCore;
const kbd = {
  open: false,
  switching: false,           // กำลังย้าย focus ระหว่างช่องพิมพ์ (ไม่ใช่การปิด)
  typer: new KC.LiveTyper(),
  composing: false,
  idleTimer: 0,
  preview: '',
  mods: { ctrl: 'off', shift: 'off', alt: 'off', win: 'off' }, // off | once | locked
  modTapAt: {},
  modEls: {},
  els: {},

  init() {
    const e = this.els = {
      btn: $('kbd-btn'), panel: $('kbd-panel'), live: $('kbd-live'), compose: $('kbd-compose'),
      composeRow: $('kbd-compose-row'), preview: $('kbd-preview'), mode: $('kbd-mode'),
      toolbar: $('kbd-toolbar'), send: $('kbd-send'), enterAfter: $('kbd-enter-after'),
    };
    e.live.value = this.typer.value;
    e.compose.placeholder = t('composePlaceholder');
    e.enterAfter.checked = app.settings.kbdEnterAfter;
    e.enterAfter.addEventListener('change', () => {
      app.settings.kbdEnterAfter = e.enterAfter.checked;
      saveSettings();
    });
    this.buildToolbar();
    this.renderMode();
    this.renderPreview();

    // ⌨: focus() ต้องเกิดใน handler ของการแตะแบบ synchronous (iOS) — ใช้ touchend
    // และ preventDefault ไม่ให้การแตะไปทำให้ช่องพิมพ์ blur ก่อน
    tapHandler(e.btn, () => (this.open ? this.close() : this.show()));
    tapHandler(e.mode, () => this.toggleMode());
    tapHandler(e.send, () => this.sendCompose());

    for (const el of [e.live, e.compose]) {
      el.addEventListener('blur', () => {
        // ผู้ใช้ปิดคีย์บอร์ดเอง (ปุ่ม Back / ปัดลง) → สถานะในหน้าเว็บต้องตรงกัน
        if (this.open && !this.switching) this.close();
      });
    }

    // ---- โหมดพิมพ์สด ----
    e.live.addEventListener('compositionstart', () => { this.composing = true; });
    e.live.addEventListener('compositionend', () => {
      this.composing = false;
      const r = this.typer.afterComposition();
      if (r !== null) this.setLive(r);
    });
    e.live.addEventListener('beforeinput', (ev) => {
      if (ev.inputType === 'insertLineBreak' || ev.inputType === 'insertParagraph') {
        ev.preventDefault();
        this.tapKey(KC.HID.ENTER);
        if (!this.composing) this.setLive(this.typer.reset());
      }
    });
    e.live.addEventListener('input', (ev) => this.onLiveInput(ev));
    e.live.addEventListener('keydown', (ev) => this.onHardwareKey(ev));
    // caret อยู่ท้ายเสมอ (ไม่งั้นการเทียบข้อความผิด)
    const toEnd = () => {
      const n = e.live.value.length;
      if (e.live.selectionStart !== n || e.live.selectionEnd !== n) {
        try { e.live.setSelectionRange(n, n); } catch (_) { /* ignore */ }
      }
    };
    e.live.addEventListener('select', toEnd);
    e.live.addEventListener('click', toEnd);
    document.addEventListener('selectionchange', () => { if (document.activeElement === e.live && !this.composing) toEnd(); });

    // visualViewport: iOS ไม่ resize หน้าเมื่อคีย์บอร์ดขึ้น → จัดความสูง/ตำแหน่งเอง
    const vv = window.visualViewport;
    if (vv) {
      const fit = () => {
        document.documentElement.style.setProperty('--app-h', vv.height + 'px');
        document.documentElement.style.setProperty('--app-top', vv.offsetTop + 'px');
      };
      vv.addEventListener('resize', fit);
      vv.addEventListener('scroll', fit);
      fit();
    }
    window.addEventListener('scroll', () => { if (window.scrollY) window.scrollTo(0, 0); });
  },

  field() { return app.settings.kbdMode === 'send' ? this.els.compose : this.els.live; },

  show() {
    this.open = true;
    document.body.classList.add('kbd-open');
    this.els.panel.hidden = false;
    this.els.btn.classList.add('on');
    this.els.btn.setAttribute('aria-pressed', 'true');
    this.els.btn.setAttribute('aria-label', t('kbdClose'));
    hideHint();
    const f = this.field();
    try { f.focus({ preventScroll: true }); } catch (_) { f.focus(); }
    if (f === this.els.live) this.setLive(this.typer.reset());
  },

  close() {
    if (!this.open) return;
    this.open = false;
    this.flushIdle();
    document.body.classList.remove('kbd-open');
    this.els.panel.hidden = true;
    this.els.btn.classList.remove('on');
    this.els.btn.setAttribute('aria-pressed', 'false');
    this.els.btn.setAttribute('aria-label', t('kbdOpen'));
    const a = document.activeElement;
    if (a === this.els.live || a === this.els.compose) a.blur();
    this.releaseMods(true);
  },

  toggleMode() {
    app.settings.kbdMode = app.settings.kbdMode === 'send' ? 'live' : 'send';
    saveSettings();
    this.renderMode();
    if (this.open) {
      // ย้าย focus ในการแตะเดียวกัน คีย์บอร์ดมือถือจึงไม่ปิด
      this.switching = true;
      const f = this.field();
      try { f.focus({ preventScroll: true }); } catch (_) { f.focus(); }
      this.switching = false;
      if (f === this.els.live) this.setLive(this.typer.reset());
    }
  },

  renderMode() {
    const send = app.settings.kbdMode === 'send';
    this.els.mode.textContent = t(send ? 'modeSend' : 'modeLive');
    this.els.composeRow.hidden = !send;
    this.els.preview.hidden = send;
    this.els.live.disabled = send; // กัน focus หลงไปช่องที่ไม่ได้ใช้
  },

  setLive(value) {
    const el = this.els.live;
    if (el.value !== value) el.value = value;
    const n = value.length;
    try { el.setSelectionRange(n, n); } catch (_) { /* ignore */ }
  },

  renderPreview(warnKey) {
    const p = this.els.preview;
    if (warnKey) {
      p.textContent = t(warnKey);
      p.classList.add('warn');
    } else {
      p.textContent = this.preview || t('previewEmpty');
      p.classList.remove('warn');
    }
  },

  flushIdle() {
    clearTimeout(this.idleTimer);
    this.idleTimer = 0;
  },

  onLiveInput(ev) {
    const composing = this.composing || !!ev.isComposing;
    const r = this.typer.onInput(this.els.live.value, composing);
    this.applyDiff(r.backspaces, r.insert);
    if (r.reset !== null) this.setLive(r.reset);
    // ว่าง 3 วินาที → ล้างช่อง (ไม่ระหว่าง composing)
    this.flushIdle();
    this.idleTimer = setTimeout(() => {
      this.idleTimer = 0;
      if (!this.composing && this.typer.typed()) this.setLive(this.typer.reset());
    }, CFG.LIVE_IDLE_RESET_MS);
  },

  /// ส่งผลต่างของช่องพิมพ์ไป PC: Backspace × n แล้วข้อความใหม่
  applyDiff(backspaces, insert) {
    if (!backspaces && !insert) return;
    if (!conn.connected) { this.renderPreview('kbdOffline'); return; } // พิมพ์สด: ทิ้ง ไม่เข้าคิว
    for (let i = 0; i < backspaces; i++) sendRaw(KC.encodeKeyTap(0, KC.HID.BACKSPACE));
    if (insert) {
      if (this.anyMod()) {
        // มี modifier → ส่งเป็นปุ่มจริง (Ctrl+C) ไม่ใช่ข้อความ — ไม่สนตัวพิมพ์ใหญ่ และแปลงอักษรไทยตามผังเกษมณี
        // modifier แบบครั้งเดียวใช้กับตัวแรกตัวเดียว ที่เหลือ (ถ้าไม่มีตัวล็อก) ส่งเป็นข้อความตามปกติ
        const chars = Array.from(insert);
        while (chars.length && this.anyMod()) {
          const ch = chars.shift();
          const hid = KC.charToHid(ch);
          if (hid !== null) sendRaw(KC.encodeKeyTap(this.onceBits(), hid));
          else sendRaw(KC.encodeText(ch));
          this.consumeOnce();
        }
        for (const part of KC.splitUtf8(chars.join(''))) sendRaw(KC.encodeText(part));
        this.preview = KC.applyPreview(this.preview, backspaces, '');
        this.renderPreview();
        return;
      }
      for (const part of KC.splitUtf8(insert)) sendRaw(KC.encodeText(part));
    }
    this.preview = KC.applyPreview(this.preview, backspaces, insert);
    this.renderPreview();
  },

  /// คีย์บอร์ดจริง (Bluetooth): ปุ่มพิเศษที่มีค่า key จริง และปุ่มลัดที่กดพร้อม Ctrl/Alt/Meta
  onHardwareKey(ev) {
    if (ev.isComposing || ev.key === 'Unidentified' || ev.keyCode === 229) return;
    const evMods = KC.modsByte({ ctrl: ev.ctrlKey, shift: ev.shiftKey, alt: ev.altKey, win: ev.metaKey });
    let hid = KC.keyNameToHid(ev.key);
    if (hid === null && (ev.ctrlKey || ev.altKey || ev.metaKey) && ev.key.length === 1) hid = KC.charToHid(ev.key);
    if (hid === null) return;
    ev.preventDefault();
    if (!conn.connected) { this.renderPreview('kbdOffline'); return; }
    sendRaw(KC.encodeKeyTap(evMods | this.onceBits(), hid));
    this.consumeOnce();
  },

  /// กดปุ่มหนึ่งครั้ง (พร้อม modifier แบบครั้งเดียวที่เลือกไว้)
  tapKey(hid, extraMods) {
    if (!conn.connected) { this.renderPreview('kbdOffline'); return; }
    sendRaw(KC.encodeKeyTap((extraMods || 0) | this.onceBits(), hid));
    this.consumeOnce();
  },

  // ---------- โหมดพิมพ์แล้วส่ง ----------
  sendCompose() {
    const el = this.els.compose;
    const text = el.value.replace(/\r\n?/g, '\n');
    if (!text) return;
    if (!conn.connected) { this.composeNote('composeOffline'); return; } // เก็บข้อความไว้
    let ok = true;
    for (const part of KC.splitUtf8(text)) ok = sendRaw(KC.encodeText(part)) && ok;
    if (ok && app.settings.kbdEnterAfter) ok = sendRaw(KC.encodeKeyTap(0, KC.HID.ENTER)) && ok;
    if (ok && conn.connected) {
      el.value = ''; // ล้างเฉพาะเมื่อส่งสำเร็จ
      this.composeNote('composeSent');
    } else {
      this.composeNote('composeOffline');
    }
    vibrate();
  },

  composeNote(key) {
    const el = this.els.compose;
    el.placeholder = t(key);
    clearTimeout(this.noteTimer);
    this.noteTimer = setTimeout(() => { el.placeholder = t('composePlaceholder'); }, 2500);
    if (key === 'composeOffline') { el.classList.add('warn'); setTimeout(() => el.classList.remove('warn'), 2500); }
  },

  // ---------- modifier แบบ sticky ----------
  anyMod() { return Object.values(this.mods).some((m) => m !== 'off'); },
  onceBits() {
    const m = this.mods;
    return KC.modsByte({ ctrl: m.ctrl === 'once', shift: m.shift === 'once', alt: m.alt === 'once', win: m.win === 'once' });
  },
  consumeOnce() {
    let changed = false;
    for (const k of Object.keys(this.mods)) if (this.mods[k] === 'once') { this.mods[k] = 'off'; changed = true; }
    if (changed) this.renderMods();
  },
  setMod(name, state) {
    const bit = KC.MOD[name.toUpperCase()];
    const prev = this.mods[name];
    if (prev === state) return;
    if (prev === 'locked' && conn.connected) sendRaw(KC.encodeKey(KC.MOD_HID[bit], false));
    if (state === 'locked') {
      if (!conn.connected) state = 'off';
      else sendRaw(KC.encodeKey(KC.MOD_HID[bit], true));
    }
    this.mods[name] = state;
    this.renderMods();
  },
  /// แตะ: ปิด → ครั้งเดียว; ครั้งเดียว + แตะซ้ำเร็ว → ล็อก; ครั้งเดียว (ช้า) / ล็อก → ปิด
  tapMod(name) {
    const now = performance.now();
    const st = this.mods[name];
    if (st === 'off') this.setMod(name, 'once');
    else if (st === 'once' && now - (this.modTapAt[name] || 0) < CFG.MOD_DOUBLE_TAP_MS) this.setMod(name, 'locked');
    else this.setMod(name, 'off');
    this.modTapAt[name] = now;
  },
  /// ปล่อย modifier ทั้งหมด (`notify` = ส่งปล่อยปุ่มที่ล็อกไป server)
  releaseMods(notify) {
    for (const k of Object.keys(this.mods)) {
      if (this.mods[k] === 'locked' && notify && conn.connected) sendRaw(KC.encodeKey(KC.MOD_HID[KC.MOD[k.toUpperCase()]], false));
      this.mods[k] = 'off';
    }
    if (this.modEls.ctrl) this.renderMods();
  },
  renderMods() {
    for (const [k, el] of Object.entries(this.modEls)) {
      el.classList.toggle('once', this.mods[k] === 'once');
      el.classList.toggle('locked', this.mods[k] === 'locked');
      el.setAttribute('aria-pressed', this.mods[k] === 'off' ? 'false' : 'true');
    }
  },

  // ---------- toolbar ----------
  buildToolbar() {
    const H = KC.HID, CTRL = KC.MOD.CTRL;
    const groups = [
      [{ label: 'Esc', hid: H.ESCAPE }, { label: 'Tab', hid: H.TAB },
        { label: 'Ctrl', mod: 'ctrl' }, { label: 'Alt', mod: 'alt' }, { label: 'Shift', mod: 'shift' }, { label: 'Win', mod: 'win' }],
      [{ label: '←', hid: H.LEFT, repeat: true }, { label: '↑', hid: H.UP, repeat: true },
        { label: '↓', hid: H.DOWN, repeat: true }, { label: '→', hid: H.RIGHT, repeat: true }],
      [{ label: '⌫', hid: H.BACKSPACE, repeat: true }, { label: 'Del', hid: H.DELETE, repeat: true },
        { label: 'Home', hid: H.HOME }, { label: 'End', hid: H.END },
        { label: 'PgUp', hid: H.PAGEUP }, { label: 'PgDn', hid: H.PAGEDOWN }],
      [{ i18n: 'keyCopy', hid: 0x06, mods: CTRL }, { i18n: 'keyPaste', hid: 0x19, mods: CTRL },
        { i18n: 'keyCut', hid: 0x1B, mods: CTRL }, { i18n: 'keyUndo', hid: 0x1D, mods: CTRL },
        { i18n: 'keySelectAll', hid: 0x04, mods: CTRL }],
      Array.from({ length: 12 }, (_, i) => ({ label: 'F' + (i + 1), hid: H.F1 + i })),
    ];
    const bar = this.els.toolbar;
    groups.forEach((keys, gi) => {
      if (gi) { const sep = document.createElement('span'); sep.className = 'kbd-sep'; bar.appendChild(sep); }
      for (const k of keys) bar.appendChild(this.makeKey(k));
    });
  },

  makeKey(k) {
    const el = document.createElement('button');
    el.type = 'button';
    el.className = 'kbd-key';
    el.textContent = k.i18n ? t(k.i18n) : k.label;
    if (k.mod) { this.modEls[k.mod] = el; el.setAttribute('aria-pressed', 'false'); }
    let repeatTimer = 0, longTimer = 0, startX = 0, active = false, longDone = false;
    const stop = () => {
      clearTimeout(repeatTimer); clearInterval(repeatTimer); clearTimeout(longTimer);
      repeatTimer = longTimer = 0;
      active = false;
      el.classList.remove('down');
    };
    const press = () => (k.mod ? null : this.tapKey(k.hid, k.mods));
    // touchstart: preventDefault ไม่ให้ช่องพิมพ์ blur (คีย์บอร์ดมือถือจะปิด) — แต่ toolbar ยังเลื่อนซ้ายขวาได้
    // เพราะเราเลื่อนเองจาก touchmove
    el.addEventListener('touchstart', (e) => {
      e.preventDefault();
      const tch = e.changedTouches[0];
      startX = tch.clientX;
      active = true;
      longDone = false;
      el.classList.add('down');
      vibrate();
      if (k.mod) {
        longTimer = setTimeout(() => { longTimer = 0; longDone = true; this.setMod(k.mod, 'locked'); this.modTapAt[k.mod] = 0; }, CFG.MOD_LONG_PRESS_MS);
        return;
      }
      press();
      if (k.repeat) {
        repeatTimer = setTimeout(() => {
          repeatTimer = setInterval(() => { if (active) press(); }, CFG.KEY_REPEAT_INTERVAL_MS);
        }, CFG.KEY_REPEAT_DELAY_MS);
      }
    }, { passive: false });
    el.addEventListener('touchmove', (e) => {
      e.preventDefault();
      const tch = e.changedTouches[0];
      const dx = tch.clientX - startX;
      if (Math.abs(dx) > 8) { // กลายเป็นการเลื่อน toolbar → ยกเลิกการกด/repeat
        this.els.toolbar.scrollLeft -= dx;
        startX = tch.clientX;
        if (active && !k.mod) stop(); else if (k.mod) { clearTimeout(longTimer); longTimer = 0; active = false; el.classList.remove('down'); }
      }
    }, { passive: false });
    el.addEventListener('touchend', (e) => {
      e.preventDefault();
      if (k.mod && active && !longDone) this.tapMod(k.mod);
      stop();
    }, { passive: false });
    el.addEventListener('touchcancel', stop);
    // เมาส์ (ทดสอบบน PC)
    el.addEventListener('mousedown', (e) => { e.preventDefault(); });
    el.addEventListener('click', (e) => {
      if (e.detail === 0 || e.sourceCapabilities?.firesTouchEvents) return;
      if (k.mod) this.tapMod(k.mod); else press();
    });
    el.addEventListener('contextmenu', (e) => e.preventDefault());
    return el;
  },
};

/// ปุ่มที่ต้องไม่ทำให้ช่องพิมพ์ blur: ทำงานตอน touchend (ยังนับเป็น user gesture สำหรับ focus() บน iOS)
function tapHandler(el, fn) {
  let touched = false;
  el.addEventListener('touchstart', (e) => { e.preventDefault(); touched = true; }, { passive: false });
  el.addEventListener('touchend', (e) => {
    e.preventDefault();
    if (!touched) return;
    touched = false;
    vibrate();
    fn();
  }, { passive: false });
  el.addEventListener('touchcancel', () => { touched = false; });
  el.addEventListener('mousedown', (e) => e.preventDefault());
  el.addEventListener('click', (e) => { if (!e.sourceCapabilities?.firesTouchEvents) fn(); });
}

function saveSettings() { store.set(CFG.STORAGE.settings, JSON.stringify(app.settings)); }

// ===================== lifecycle =====================
function initLifecycle() {
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') {
      reconnectNow();
    } else {
      // ไปเบื้องหลัง: ปล่อยปุ่มที่ค้างก่อน (server จะปล่อยให้อีกชั้นเมื่อหลุด)
      gestures.resetAll(true);
      buttons.resetAll(true);
      kbd.releaseMods(true);
    }
  });
  window.addEventListener('online', reconnectNow);
  window.addEventListener('pageshow', (e) => { if (e.persisted) reconnectNow(); });
  window.addEventListener('blur', () => { gestures.resetAll(true); buttons.resetAll(true); kbd.releaseMods(true); });
  // กัน gesture ของ iOS (pinch zoom) ที่หลุดมาจาก touch-action
  document.addEventListener('gesturestart', (e) => e.preventDefault());
}

/// สแกน QR: http://ip:port/#p=<secret 16 ไบต์ base64url> → จับคู่อัตโนมัติ แล้วลบ hash — คืน true ถ้าเจอ
/// (`#pin=1234` แบบเดิมยังใช้ได้ — จับคู่แบบ PIN)
function pairFromHash() {
  const qr = /(?:^#|&)p=([A-Za-z0-9_-]{22})(?:&|$)/.exec(location.hash);
  const pin = /(?:^#|&)pin=(\d{4})(?:&|$)/.exec(location.hash);
  if (location.hash) {
    try { history.replaceState(null, '', location.pathname + location.search); } catch (_) { /* ignore */ }
  }
  const secret = qr ? QC.unb64(qr[1], 16) : null;
  if (secret) {
    showPair('');
    pair(secret, 'qr');
    return true;
  }
  if (!pin) return false;
  showPair('');
  $('pin-input').value = pin[1];
  pair(pin[1], 'pin');
  return true;
}

function main() {
  applyI18n();
  initPairView();
  initSettings();
  initAudio();
  kbd.init();
  gestures.init($('pad'));
  buttons.init([$('btn-left'), $('btn-right')]);
  initLifecycle();
  // สแกน QR ซ้ำขณะหน้าเปิดอยู่ (เบราว์เซอร์ไม่โหลดหน้าใหม่ถ้าต่างกันแค่ hash)
  window.addEventListener('hashchange', pairFromHash);

  if (pairFromHash()) return;
  if (app.pairing) showPad();
  else if (dropLegacyToken()) showPair(t('securityUpdate'), true);
  else showPair('');
}

main();
