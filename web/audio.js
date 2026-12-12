// Quick Touchpad — เล่นเสียงจาก PC (WebSocket /audio, PCM s16le stereo) — ดู docs/PROTOCOL.md
// ไม่ใช้ AudioWorklet/WebCodecs (ต้อง secure context) → AudioContext + AudioBufferSourceNode ที่นัดเวลาไว้
// ข้อความ UI อยู่ใน app.js (STRINGS) — ไฟล์นี้แจ้งแค่สถานะผ่าน onState
'use strict';

// ===================== ค่าคงที่ที่ปรับจูนได้ =====================
const AUDIO_CFG = {
  LATENCY_MS: { low: 60, normal: 120, stable: 250 }, // buffer เป้าหมาย (preroll)
  DEFAULT_LATENCY: 'normal',
  DROP_EXTRA_MS: 150,         // เสียงที่รออยู่เกิน เป้าหมาย + ค่านี้ → ทิ้ง frame (ไล่ให้ทัน)
  START_SLACK_MS: 10,         // เผื่อเวลาตอนนัด frame แรกหลัง preroll
  PING_INTERVAL_MS: 3000,
  PONG_TIMEOUT_MS: 8000,
  RECONNECT_MIN_MS: 500,
  RECONNECT_MAX_MS: 5000,
  HEADER_BYTES: 4,            // [seq:u32 LE]
  CLOSE_UNPAIRED: 4001,
  CLOSE_AUDIO_DISABLED: 4003,
  PING: 0x09,
};

/// สถานะที่แจ้งออกไป: off | loading | playing | disabled | needTap | unsupported
const PcAudio = (() => {
  const s = {
    on: false,                // ผู้ใช้เปิดเสียงอยู่
    state: 'off',
    ctx: null,
    ws: null,
    format: null,             // { rate, frameMs }
    nextTime: 0,              // เวลาใน ctx ที่ frame ถัดไปจะเริ่มเล่น
    sources: new Set(),       // node ที่นัดไว้ (มีขอบเขตเพราะทิ้ง frame เมื่อเกิน)
    latency: AUDIO_CFG.DEFAULT_LATENCY,
    lastRx: 0,
    backoff: AUDIO_CFG.RECONNECT_MIN_MS,
    reconnectTimer: 0,
    pingTimer: 0,
    getPairing: () => null,   // {deviceId, key} จาก app.js
    cipher: null,             // QtCrypto.SessionCipher หลังตอบ challenge (channel "audio")
    onState: () => {},
  };

  function setState(st) {
    if (s.state === st) return;
    s.state = st;
    try { s.onState(st); } catch (_) { /* ignore */ }
  }

  function targetSec() {
    return (AUDIO_CFG.LATENCY_MS[s.latency] || AUDIO_CFG.LATENCY_MS.normal) / 1000;
  }

  function url() {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const p = s.getPairing();
    return proto + '://' + location.host + '/audio?d=' + encodeURIComponent(p ? p.deviceId : '');
  }

  function stopSources() {
    for (const n of s.sources) { try { n.onended = null; n.stop(); } catch (_) { /* ignore */ } }
    s.sources.clear();
    s.nextTime = 0;
  }

  // ---------- WebSocket ----------
  function closeWs() {
    clearTimeout(s.reconnectTimer);
    clearInterval(s.pingTimer);
    s.reconnectTimer = s.pingTimer = 0;
    const ws = s.ws;
    s.ws = null;
    s.cipher = null;
    if (ws) {
      ws.onopen = ws.onmessage = ws.onclose = ws.onerror = null;
      try { ws.close(); } catch (_) { /* ignore */ }
    }
    s.format = null;
    stopSources();
  }

  function scheduleReconnect() {
    if (!s.on || s.reconnectTimer) return;
    const delay = s.backoff;
    s.backoff = Math.min(s.backoff * 2, AUDIO_CFG.RECONNECT_MAX_MS);
    s.reconnectTimer = setTimeout(() => { s.reconnectTimer = 0; connect(); }, delay);
  }

  function heartbeat() {
    const ws = s.ws;
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    if (performance.now() - s.lastRx > AUDIO_CFG.PONG_TIMEOUT_MS) {
      closeWs();
      setState('loading');
      scheduleReconnect();
      return;
    }
    const boxed = s.cipher ? s.cipher.sealBin(new Uint8Array([AUDIO_CFG.PING])) : null;
    if (!boxed) return;
    try { ws.send(boxed); } catch (_) { /* onclose จะตามมา */ }
  }

  function connect() {
    if (!s.on || s.ws || document.visibilityState === 'hidden') return;
    if (!s.ctx || s.ctx.state !== 'running') { setState('needTap'); return; }
    const pairing = s.getPairing();
    if (!pairing || !window.QtCrypto) return;
    let ws;
    try { ws = new WebSocket(url()); } catch (_) { scheduleReconnect(); return; }
    ws.binaryType = 'arraybuffer';
    s.ws = ws;
    s.lastRx = performance.now();
    setState('loading');
    ws.onopen = () => {
      clearInterval(s.pingTimer);
      s.pingTimer = setInterval(heartbeat, AUDIO_CFG.PING_INTERVAL_MS);
    };
    ws.onmessage = (e) => {
      if (s.ws !== ws) return;
      s.lastRx = performance.now();
      if (typeof e.data === 'string') {
        // ข้อความเดียวที่ไม่เข้ารหัสคือ challenge
        if (s.cipher) return;
        let msg = null;
        try { msg = JSON.parse(e.data); } catch (_) { return; }
        const sn = msg && msg.type === 'challenge' ? window.QtCrypto.unb64(msg.sn, window.QtCrypto.NONCE_BYTES) : null;
        if (!sn) return;
        const a = window.QtCrypto.answerChallenge(pairing.key, 'audio', sn);
        s.cipher = a.cipher;
        try { ws.send(a.msg); } catch (_) { /* onclose ตามมา */ }
        return;
      }
      if (!s.cipher) return;
      const m = s.cipher.openMsg(e.data);
      if (m === null) { closeWs(); setState('loading'); scheduleReconnect(); return; } // ถูกแก้กลางทาง
      if (m.json) onJson(m.json);
      else if (m.bin && m.bin.length > 1) onFrame(m.bin.slice().buffer); // copy → byteOffset 0 (Int16Array ต้องเรียงไบต์คู่); 1 byte = pong
    };
    ws.onclose = (e) => {
      if (s.ws !== ws) return;
      closeWs();
      if (e.code === AUDIO_CFG.CLOSE_AUDIO_DISABLED) {
        // รอผู้ใช้แตะปุ่มอีกครั้ง (ไม่ต่อใหม่วนไปเรื่อยๆ)
        s.on = false;
        setState('disabled');
        return;
      }
      if (e.code === AUDIO_CFG.CLOSE_UNPAIRED) {
        // /ws ของ app.js จะพาไปหน้าจับคู่เอง
        s.on = false;
        setState('off');
        return;
      }
      setState('loading');
      scheduleReconnect();
    };
    ws.onerror = () => { /* onclose ตามมาเสมอ */ };
  }

  // ---------- เล่นเสียง ----------
  function onJson(msg) {
    if (msg && msg.type === 'ready') {
      // ยืนยันตัวตนสำเร็จ (PC รู้กุญแจ) แต่ยังไม่มี format — PC อาจเงียบอยู่
      s.backoff = AUDIO_CFG.RECONNECT_MIN_MS;
      setState('playing');
      return;
    }
    if (!msg || msg.type !== 'format') return;
    const rate = Number(msg.sample_rate);
    if (!(rate >= 8000 && rate <= 384000) || msg.channels !== 2 || msg.codec !== 's16le') return;
    const changed = !s.format || s.format.rate !== rate;
    s.format = { rate, frameMs: Number(msg.frame_ms) || 20 };
    if (changed) stopSources();
    // ต่อสำเร็จแล้ว — PC เงียบอยู่ก็ไม่ส่ง frame (ไม่ใช่ "กำลังโหลด")
    s.backoff = AUDIO_CFG.RECONNECT_MIN_MS;
    setState('playing');
  }

  function onFrame(buf) {
    const ctx = s.ctx, fmt = s.format;
    if (!ctx || !fmt || ctx.state !== 'running') return;
    const samples = (buf.byteLength - AUDIO_CFG.HEADER_BYTES) >> 2; // ต่อช่อง
    if (samples <= 0) return;
    s.backoff = AUDIO_CFG.RECONNECT_MIN_MS;
    const now = ctx.currentTime;
    const target = targetSec();
    if (s.nextTime < now) {
      // เริ่มเล่น / buffer หมด (underrun หรือ PC เงียบไป) → preroll ใหม่
      s.nextTime = now + target + AUDIO_CFG.START_SLACK_MS / 1000;
    } else if (s.nextTime - now > target + AUDIO_CFG.DROP_EXTRA_MS / 1000) {
      return; // ค้างเกิน → ทิ้ง frame นี้ ให้ความหน่วงกลับมาใกล้เป้าหมาย
    }
    const pcm = new Int16Array(buf, AUDIO_CFG.HEADER_BYTES, samples * 2);
    let ab;
    try { ab = ctx.createBuffer(2, samples, fmt.rate); } catch (_) { return; }
    const l = ab.getChannelData(0), r = ab.getChannelData(1);
    for (let i = 0, j = 0; i < samples; i++, j += 2) {
      l[i] = pcm[j] / 32768;
      r[i] = pcm[j + 1] / 32768;
    }
    const node = ctx.createBufferSource();
    node.buffer = ab;
    node.connect(ctx.destination);
    node.onended = () => { s.sources.delete(node); };
    try { node.start(s.nextTime); } catch (_) { return; }
    s.sources.add(node);
    s.nextTime += samples / fmt.rate;
    setState('playing');
  }

  // ---------- AudioContext (สร้าง/resume เฉพาะใน handler ของการแตะ) ----------
  function ensureContext() {
    if (!s.ctx) {
      const Ctx = window.AudioContext || window.webkitAudioContext;
      if (!Ctx) return null;
      try { s.ctx = new Ctx({ latencyHint: 'playback' }); } catch (_) {
        try { s.ctx = new Ctx(); } catch (_) { return null; }
      }
      s.ctx.onstatechange = () => {
        if (!s.on) return;
        if (s.ctx.state === 'running') { if (s.state === 'needTap') connect(); }
        else { closeWs(); setState('needTap'); } // iOS: interrupted / suspended โดยระบบ
      };
    }
    try {
      // iPhone: เล่นแม้เปิดสวิตช์เงียบ (Safari 16.4+) — รุ่นเก่าไม่มี API นี้
      if (navigator.audioSession) navigator.audioSession.type = 'playback';
    } catch (_) { /* ignore */ }
    return s.ctx;
  }

  /// เปิดเสียง — ต้องเรียกจาก handler ของการแตะเท่านั้น
  function start() {
    const ctx = ensureContext();
    if (!ctx) { setState('unsupported'); return; }
    s.on = true;
    s.backoff = AUDIO_CFG.RECONNECT_MIN_MS;
    setState('loading');
    const p = ctx.state === 'running' ? null : ctx.resume();
    if (p && p.then) p.then(() => connect(), () => setState('needTap'));
    else connect();
  }

  function stop() {
    s.on = false;
    closeWs();
    if (s.ctx && s.ctx.state === 'running') { try { s.ctx.suspend(); } catch (_) { /* ignore */ } }
    setState('off');
  }

  return {
    init(opts) {
      s.getPairing = opts.getPairing || s.getPairing;
      s.onState = opts.onState || s.onState;
      if (opts.latency) this.setLatency(opts.latency);
      document.addEventListener('visibilitychange', () => {
        if (!s.on) return;
        if (document.visibilityState === 'hidden') {
          closeWs(); // ล็อกจอ / สลับแอป → หยุดรับเสียง
        } else if (s.ctx && s.ctx.state === 'running') {
          s.backoff = AUDIO_CFG.RECONNECT_MIN_MS;
          connect();
        } else {
          setState('needTap');
        }
      });
    },
    /// ปุ่มลำโพง (เรียกใน click handler)
    toggle() {
      if (s.on && s.state !== 'needTap') stop();
      else start();
    },
    stop,
    isOn() { return s.on; },
    setLatency(key) {
      if (Object.prototype.hasOwnProperty.call(AUDIO_CFG.LATENCY_MS, key)) s.latency = key;
    },
    latencies() { return Object.keys(AUDIO_CFG.LATENCY_MS); },
    latencyMs(key) { return AUDIO_CFG.LATENCY_MS[key]; },
  };
})();
