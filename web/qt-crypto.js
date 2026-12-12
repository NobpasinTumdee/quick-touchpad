// Quick Touchpad — การเข้ารหัสของ protocol v3 ฝั่งเว็บ (pure, ไม่แตะ DOM) — ทดสอบด้วย `node --test tests/js/`
// คู่กับ src/crypto.rs: ต้องให้ผลตรงกับ tests/vectors/crypto-v3.json
// ใช้เฉพาะ primitive จาก tweetnacl (web/vendor/nacl-fast.js): X25519 (scalarMult), SHA-512 (hash), XSalsa20-Poly1305 (secretbox)
// HMAC-SHA512 เขียนครอบ nacl.hash ตาม RFC 2104 (เทสต์ด้วย RFC 4231)
'use strict';

(function (root, nacl) {
  if (!nacl) throw new Error('tweetnacl is required');
  const enc = new TextEncoder();
  const BLOCK = 128; // ขนาด block ของ SHA-512
  const NONCE_BYTES = 16;
  const DIR = { C2S: 0x01, S2C: 0x02 };
  const TAG = { BIN: 0x00, JSON: 0x01 }; // ไบต์แรกของ plaintext ในข้อความที่เข้ารหัส

  function bytes(x) { return typeof x === 'string' ? enc.encode(x) : x; }

  function concat(...parts) {
    const arrs = parts.map(bytes);
    let n = 0;
    for (const a of arrs) n += a.length;
    const out = new Uint8Array(n);
    let o = 0;
    for (const a of arrs) { out.set(a, o); o += a.length; }
    return out;
  }

  /** HMAC-SHA512(key, parts…) ตาม RFC 2104 */
  function hmacSha512(key, ...parts) {
    let k = bytes(key);
    if (k.length > BLOCK) k = nacl.hash(k);
    const ipad = new Uint8Array(BLOCK), opad = new Uint8Array(BLOCK);
    for (let i = 0; i < BLOCK; i++) {
      const b = i < k.length ? k[i] : 0;
      ipad[i] = b ^ 0x36;
      opad[i] = b ^ 0x5c;
    }
    const inner = nacl.hash(concat(ipad, ...parts));
    return nacl.hash(concat(opad, inner));
  }

  const first32 = (a) => a.slice(0, 32);

  // ---------- การจับคู่ ----------
  function transcript(cpk, spk, sn) { return concat('qt-pair-v3', cpk, spk, sn); }
  function proofClient(secret, t) { return hmacSha512(secret, 'client', t); }
  function proofServer(secret, t) { return hmacSha512(secret, 'server', t); }
  function deviceKey(shared, t) { return first32(hmacSha512(shared, 'device-key', t)); }

  function keyPair(secretKey) {
    const kp = secretKey ? nacl.box.keyPair.fromSecretKey(secretKey) : nacl.box.keyPair();
    return { secretKey: kp.secretKey, publicKey: kp.publicKey };
  }

  /** X25519 — null ถ้าผลเป็นศูนย์ทั้งหมด (จุด low-order) */
  function shared(secretKey, peerPublic) {
    const s = nacl.scalarMult(secretKey, peerPublic);
    let acc = 0;
    for (const b of s) acc |= b;
    return acc === 0 ? null : s;
  }

  // ---------- session ----------
  function channelLabel(ch) {
    if (ch !== 'ws' && ch !== 'audio') throw new Error('bad channel');
    return ch;
  }
  function authMac(k, ch, sn, cn) { return hmacSha512(k, 'auth', channelLabel(ch), sn, cn); }
  function sessionKey(k, ch, sn, cn) { return first32(hmacSha512(k, 'session', channelLabel(ch), sn, cn)); }

  /** nonce 24 ไบต์ = [ทิศทาง][0 × 15][counter u64 LE] (counter < 2^53 พอเหลือเฟือ) */
  function nonce(dir, counter) {
    const n = new Uint8Array(24);
    n[0] = dir;
    let c = counter;
    for (let i = 16; i < 24; i++) { n[i] = c % 256; c = Math.floor(c / 256); }
    return n;
  }

  /** ตัวเข้ารหัสของ session — counter ทั้งสองทิศนับเอง; ถอดไม่ผ่านครั้งเดียว = ใช้ต่อไม่ได้ (ต้องต่อใหม่) */
  class SessionCipher {
    constructor(ks, sendDir, recvDir) {
      this.ks = ks; this.sendDir = sendDir; this.recvDir = recvDir;
      this.sendCtr = 0; this.recvCtr = 0; this.broken = false;
    }
    static client(ks) { return new SessionCipher(ks, DIR.C2S, DIR.S2C); }
    static server(ks) { return new SessionCipher(ks, DIR.S2C, DIR.C2S); } // ใช้ในเทสต์
    seal(plain) {
      if (this.broken || this.sendCtr >= Number.MAX_SAFE_INTEGER) return null;
      const out = nacl.secretbox(plain, nonce(this.sendDir, this.sendCtr), this.ks);
      this.sendCtr++;
      return out;
    }
    open(boxed) {
      if (this.broken) return null;
      const plain = nacl.secretbox.open(boxed, nonce(this.recvDir, this.recvCtr), this.ks);
      if (!plain) { this.broken = true; return null; }
      this.recvCtr++;
      return plain;
    }
    /** ส่งข้อความ binary ของ protocol (ไบต์แรก = type) */
    sealBin(msg) { return this.seal(concat(new Uint8Array([TAG.BIN]), new Uint8Array(msg))); }
    /** ถอด แล้วแยกชนิด → {json} | {bin} | null (ถอดไม่ผ่าน) | {} (ไม่รู้จัก) */
    openMsg(boxed) {
      const p = this.open(new Uint8Array(boxed));
      if (!p) return null;
      if (p.length >= 1 && p[0] === TAG.JSON) {
        try { return { json: JSON.parse(new TextDecoder().decode(p.subarray(1))) }; } catch (_) { return {}; }
      }
      if (p.length >= 1 && p[0] === TAG.BIN) return { bin: p.subarray(1) };
      return {};
    }
  }

  // ---------- base64url (ไม่มี padding) ----------
  const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
  function b64(u8) {
    let s = '', i = 0;
    for (; i + 2 < u8.length; i += 3) {
      const n = (u8[i] << 16) | (u8[i + 1] << 8) | u8[i + 2];
      s += B64[n >> 18] + B64[(n >> 12) & 63] + B64[(n >> 6) & 63] + B64[n & 63];
    }
    if (i < u8.length) {
      const n = (u8[i] << 16) | ((u8[i + 1] || 0) << 8);
      s += B64[n >> 18] + B64[(n >> 12) & 63];
      if (i + 1 < u8.length) s += B64[(n >> 6) & 63];
    }
    return s;
  }
  /** ถอด base64url — ตัวอักษรผิด / ความยาวไม่ตรง `len` (ถ้าให้มา) → null */
  function unb64(s, len) {
    if (typeof s !== 'string' || s.length % 4 === 1 || s.length > 4096) return null;
    const out = [];
    let acc = 0, bits = 0;
    for (const ch of s) {
      const v = B64.indexOf(ch);
      if (v < 0) return null;
      acc = (acc << 6) | v; bits += 6;
      if (bits >= 8) { bits -= 8; out.push((acc >> bits) & 255); }
    }
    const u8 = new Uint8Array(out);
    if (len !== undefined && u8.length !== len) return null;
    return u8;
  }

  function ctEq(a, b) {
    if (!a || !b || a.length !== b.length || a.length === 0) return false;
    return nacl.verify(a, b);
  }

  // ---------- ขั้นตอนระดับสูง ----------
  /**
   * การจับคู่ฝั่งมือถือหลังได้คำตอบของ /api/pair/start
   * secret = Uint8Array 16 ไบต์ (QR) หรือ string PIN 4 หลัก
   * คืน { proofC, verify(proofS) → K | null } — ต้องเรียก verify ก่อนเก็บอะไร
   */
  function pairStep(kp, spk, sn, secret) {
    const s = bytes(secret);
    const sh = shared(kp.secretKey, spk);
    if (!sh) return null;
    const t = transcript(kp.publicKey, spk, sn);
    const expected = proofServer(s, t);
    return {
      proofC: proofClient(s, t),
      verify(proofS) { return ctEq(proofS, expected) ? deviceKey(sh, t) : null; },
    };
  }

  /** ตอบ challenge: คืน { msg: JSON string ที่ส่งกลับ, cipher } */
  function answerChallenge(k, ch, sn) {
    const cn = nacl.randomBytes(NONCE_BYTES);
    const mac = authMac(k, ch, sn, cn);
    return {
      msg: JSON.stringify({ type: 'auth', cn: b64(cn), mac: b64(mac) }),
      cipher: SessionCipher.client(sessionKey(k, ch, sn, cn)),
    };
  }

  const QtCrypto = {
    NONCE_BYTES, DIR, TAG,
    concat, hmacSha512, transcript, proofClient, proofServer, deviceKey, keyPair, shared,
    authMac, sessionKey, nonce, SessionCipher, b64, unb64, ctEq, pairStep, answerChallenge,
    randomBytes: (n) => nacl.randomBytes(n),
  };
  if (typeof module === 'object' && module.exports) module.exports = QtCrypto;
  else root.QtCrypto = QtCrypto;
})(typeof globalThis !== 'undefined' ? globalThis : this,
  typeof nacl !== 'undefined' ? nacl : (typeof require === 'function' ? require('./vendor/nacl-fast.js') : null));
