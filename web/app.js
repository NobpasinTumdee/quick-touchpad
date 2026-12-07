// Quick Touchpad — mobile web client (vanilla JS, ไม่มี build step, ไม่โหลดอะไรจากภายนอก)
// protocol: ดู docs/PROTOCOL.md
'use strict';

// ===================== ค่าคงที่ที่ปรับจูนได้ =====================
const CFG = {
  PROTOCOL: 1,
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
  I16_MAX: 32767,
  DEFAULT_SETTINGS: { sensitivity: 1.6, scrollSpeed: 1.5, naturalScroll: true, tapToDrag: true, audioLatency: 'normal' },
  STORAGE: { token: 'qt.token', deviceId: 'qt.deviceId', pcName: 'qt.pcName', settings: 'qt.settings', hintSeen: 'qt.hintSeen' },
};

// ข้อความ protocol (ต้องตรงกับ src/protocol.rs)
const MSG = { MOVE: 0x01, BUTTON: 0x02, CLICK: 0x03, SCROLL: 0x04, PING: 0x09, PONG: 0x0A };
const BTN = { LEFT: 0, RIGHT: 1, MIDDLE: 2 };
const CLOSE_UNPAIRED = 4001;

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
  return s;
}

// ===================== utils =====================
const $ = (id) => document.getElementById(id);
const now = () => performance.now();
function clamp(v, lo, hi) { return Math.min(hi, Math.max(lo, v)); }
function clampI16(v) { return clamp(Math.trunc(v), -CFG.I16_MAX, CFG.I16_MAX); }
function vibrate() { try { if (navigator.vibrate) navigator.vibrate(CFG.VIBRATE_MS); } catch (_) { /* ignore */ } }

// ===================== state =====================
const app = {
  token: store.get(CFG.STORAGE.token),
  pcName: store.get(CFG.STORAGE.pcName) || '',
  settings: loadSettings(),
};

// ===================== การเชื่อมต่อ =====================
const conn = {
  ws: null,
  connected: false,       // ได้รับ hello แล้ว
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
  return proto + '://' + location.host + '/ws?t=' + encodeURIComponent(app.token || '');
}

function connect() {
  clearTimeout(conn.reconnectTimer);
  conn.reconnectTimer = 0;
  if (conn.stopped || !app.token) return;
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

  sock.onmessage = (e) => {
    if (conn.ws !== sock) return;
    conn.lastRx = now();
    if (typeof e.data === 'string') {
      let msg = null;
      try { msg = JSON.parse(e.data); } catch (_) { return; }
      if (msg && msg.type === 'hello') {
        conn.connected = true;
        conn.everConnected = true;
        conn.backoff = CFG.RECONNECT_MIN_MS;
        if (msg.pc_name) { app.pcName = String(msg.pc_name); store.set(CFG.STORAGE.pcName, app.pcName); }
        updateStatus();
      }
    }
    // binary: pong (0x0A) — แค่อัปเดต lastRx ก็พอ
  };
  sock.onclose = (e) => {
    if (conn.ws !== sock) return;
    dropConnection();
    if (e.code === CLOSE_UNPAIRED) {
      unpair(t('unpairedByPc'));
      return;
    }
    scheduleReconnect();
  };
  sock.onerror = () => { /* onclose จะตามมาเสมอ */ };
}

/// ทิ้ง connection ปัจจุบัน (ไม่สนใจ event ของมันอีก) + ล้างสถานะปุ่ม
function dropConnection() {
  const sock = conn.ws;
  conn.ws = null;
  conn.connected = false;
  if (sock) {
    sock.onmessage = sock.onclose = sock.onerror = null;
    try { sock.close(); } catch (_) { /* ignore */ }
  }
  gestures.resetAll(false);
  buttons.resetAll(false);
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
  if (!sock || !conn.connected || sock.readyState !== WebSocket.OPEN) return false;
  try { sock.send(bytes); return true; } catch (_) { return false; }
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
  if (conn.connected) {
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
  app.token = null;
  store.del(CFG.STORAGE.token);
  store.del(CFG.STORAGE.deviceId);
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

let pairing = false;
async function pair(pin) {
  if (pairing) return;
  pairing = true;
  const input = $('pin-input'), msg = $('pair-message');
  input.disabled = true;
  msg.classList.add('info');
  msg.textContent = t('pairing');
  let res = null, body = null;
  try {
    res = await fetch('/api/pair', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ pin }),
      cache: 'no-store',
    });
    try { body = await res.json(); } catch (_) { body = null; }
  } catch (_) {
    res = null;
  }
  pairing = false;
  input.disabled = false;
  msg.classList.remove('info');

  if (res && res.ok && body && body.token) {
    app.token = String(body.token);
    store.set(CFG.STORAGE.token, app.token);
    if (body.device_id) store.set(CFG.STORAGE.deviceId, String(body.device_id));
    if (body.pc_name) { app.pcName = String(body.pc_name); store.set(CFG.STORAGE.pcName, app.pcName); }
    msg.textContent = '';
    input.value = '';
    input.blur();
    showPad();
    return;
  }
  input.value = '';
  if (!res) msg.textContent = t('cannotConnect');
  else if (res.status === 401) msg.textContent = t('wrongPin', { n: body && body.attempts_left != null ? body.attempts_left : '?' });
  else if (res.status === 423) msg.textContent = t('locked');
  else if (res.status === 400) msg.textContent = t('badRequest');
  else msg.textContent = t('serverError');
  input.focus();
}

function initPairView() {
  const input = $('pin-input');
  input.addEventListener('input', () => {
    const digits = input.value.replace(/\D/g, '').slice(0, 4);
    if (input.value !== digits) input.value = digits;
    if (digits.length === 4) pair(digits); // ส่งอัตโนมัติเมื่อครบ 4 หลัก
  });
  const ua = navigator.userAgent || '';
  const isIOS = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  const standalone = window.navigator.standalone === true ||
    (window.matchMedia && window.matchMedia('(display-mode: standalone)').matches);
  $('ios-help').hidden = !(isIOS && !standalone);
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
  PcAudio.init({ getToken: () => app.token, onState: render, latency: app.settings.audioLatency });
  render('off');
  // เปิดเสียงได้เฉพาะจากการแตะ (นโยบาย autoplay) — โหลดหน้าใหม่ = ปิดเสมอ
  btn.addEventListener('click', () => PcAudio.toggle());
  const ua = navigator.userAgent || '';
  const isIOS = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  $('audio-ios-hint').hidden = !isIOS;
}

// ===================== lifecycle =====================
function initLifecycle() {
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') {
      reconnectNow();
    } else {
      // ไปเบื้องหลัง: ปล่อยปุ่มที่ค้างก่อน (server จะปล่อยให้อีกชั้นเมื่อหลุด)
      gestures.resetAll(true);
      buttons.resetAll(true);
    }
  });
  window.addEventListener('online', reconnectNow);
  window.addEventListener('pageshow', (e) => { if (e.persisted) reconnectNow(); });
  window.addEventListener('blur', () => { gestures.resetAll(true); buttons.resetAll(true); });
  // กัน gesture ของ iOS (pinch zoom) ที่หลุดมาจาก touch-action
  document.addEventListener('gesturestart', (e) => e.preventDefault());
}

/// สแกน QR: http://ip:port/#pin=1234 → จับคู่อัตโนมัติ แล้วลบ hash — คืน true ถ้าเจอ PIN
function pairFromHash() {
  const m = /(?:^#|&)pin=(\d{4})(?:&|$)/.exec(location.hash);
  if (location.hash) {
    try { history.replaceState(null, '', location.pathname + location.search); } catch (_) { /* ignore */ }
  }
  if (!m) return false;
  showPair('');
  $('pin-input').value = m[1];
  pair(m[1]);
  return true;
}

function main() {
  applyI18n();
  initPairView();
  initSettings();
  initAudio();
  gestures.init($('pad'));
  buttons.init([$('btn-left'), $('btn-right')]);
  initLifecycle();
  // สแกน QR ซ้ำขณะหน้าเปิดอยู่ (เบราว์เซอร์ไม่โหลดหน้าใหม่ถ้าต่างกันแค่ hash)
  window.addEventListener('hashchange', pairFromHash);

  if (pairFromHash()) return;
  if (app.token) showPad();
  else showPair('');
}

main();
