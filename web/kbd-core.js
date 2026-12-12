// Quick Touchpad — แกนของคีย์บอร์ด (pure, ไม่แตะ DOM) — ทดสอบด้วย `node --test tests/js/`
// ใช้ได้ทั้งในเบราว์เซอร์ (global `KbdCore`) และ Node (`require`)
// protocol: ดู docs/PROTOCOL.md (0x10 ข้อความ, 0x11 ปุ่มค้าง, 0x12 ปุ่ม + modifier)
'use strict';

(function (root) {
  // ===================== ค่าคงที่ =====================
  const KBD_CFG = {
    // ตัวกันชนในช่องพิมพ์ (โหมดพิมพ์สด): Android ไม่ส่ง event `input` เมื่อกด Backspace ในช่องที่ว่าง
    // จึงต้องมีตัวอักษรอยู่เสมอ — ถูกลบไปเท่าไรก็ส่ง Backspace เท่านั้นแล้วเติมกลับ (กดค้างจึงลบต่อเนื่องได้)
    SENTINEL: '    ',
    MAX_BUFFER_CHARS: 200,     // ข้อความในช่องยาวเกินนี้ → รีเซ็ต (เมื่อไม่ได้ composing)
    TEXT_MAX_BYTES: 512,       // ต้องตรงกับ TEXT_MAX_BYTES ใน src/config.rs
    PREVIEW_CHARS: 30,
  };

  // bit ของ mods ใน 0x12 (ตรงกับ src/keys.rs::modbits)
  const MOD = { CTRL: 0x01, SHIFT: 0x02, ALT: 0x04, WIN: 0x08 };

  // USB HID usage (Keyboard page 0x07) — ตรงกับ src/keys.rs
  const HID = {
    ENTER: 0x28, ESCAPE: 0x29, BACKSPACE: 0x2A, TAB: 0x2B, SPACE: 0x2C,
    CAPSLOCK: 0x39,
    F1: 0x3A, F2: 0x3B, F3: 0x3C, F4: 0x3D, F5: 0x3E, F6: 0x3F,
    F7: 0x40, F8: 0x41, F9: 0x42, F10: 0x43, F11: 0x44, F12: 0x45,
    PRINTSCREEN: 0x46, INSERT: 0x49, HOME: 0x4A, PAGEUP: 0x4B, DELETE: 0x4C, END: 0x4D, PAGEDOWN: 0x4E,
    RIGHT: 0x4F, LEFT: 0x50, DOWN: 0x51, UP: 0x52, MENU: 0x65,
    LCTRL: 0xE0, LSHIFT: 0xE1, LALT: 0xE2, LWIN: 0xE3,
  };

  // modifier: bit → HID ของปุ่มจริง (ใช้ตอนล็อกด้วย 0x11)
  const MOD_HID = { [MOD.CTRL]: HID.LCTRL, [MOD.SHIFT]: HID.LSHIFT, [MOD.ALT]: HID.LALT, [MOD.WIN]: HID.LWIN };

  // KeyboardEvent.key → HID (คีย์บอร์ดจริงที่ต่อกับมือถือ: เฉพาะปุ่มที่ไม่ใช่ตัวอักษร)
  const KEY_NAME_HID = {
    Escape: HID.ESCAPE, Tab: HID.TAB, Delete: HID.DELETE, Insert: HID.INSERT,
    Home: HID.HOME, End: HID.END, PageUp: HID.PAGEUP, PageDown: HID.PAGEDOWN,
    ArrowRight: HID.RIGHT, ArrowLeft: HID.LEFT, ArrowDown: HID.DOWN, ArrowUp: HID.UP,
    ContextMenu: HID.MENU, PrintScreen: HID.PRINTSCREEN,
    F1: HID.F1, F2: HID.F2, F3: HID.F3, F4: HID.F4, F5: HID.F5, F6: HID.F6,
    F7: HID.F7, F8: HID.F8, F9: HID.F9, F10: HID.F10, F11: HID.F11, F12: HID.F12,
  };

  // ปุ่มบนแป้น US: [ตัวปกติ, ตัวกด Shift, HID] — ใช้หาปุ่มจริงของตัวอักษรตอนมี modifier
  const US_KEYS = [
    ['`', '~', 0x35], ['1', '!', 0x1E], ['2', '@', 0x1F], ['3', '#', 0x20], ['4', '$', 0x21],
    ['5', '%', 0x22], ['6', '^', 0x23], ['7', '&', 0x24], ['8', '*', 0x25], ['9', '(', 0x26],
    ['0', ')', 0x27], ['-', '_', 0x2D], ['=', '+', 0x2E],
    ['[', '{', 0x2F], [']', '}', 0x30], ['\\', '|', 0x31],
    [';', ':', 0x33], ["'", '"', 0x34], [',', '<', 0x36], ['.', '>', 0x37], ['/', '?', 0x38],
    [' ', ' ', HID.SPACE],
  ];

  // ผังแป้นเกษมณี (Thai Kedmanee) วางบนตำแหน่งเดียวกับแป้น US: [ปุ่ม US, ตัวปกติ, ตัวกด Shift]
  // ตัวที่เป็น ASCII ในผังไทย (เช่น / - _ % + " , . ( ) ?) ไม่ใส่ — ใช้ตำแหน่งของแป้น US แทน
  const KEDMANEE = [
    ['1', 'ๅ', ''], ['2', '', '๑'], ['3', '', '๒'], ['4', 'ภ', '๓'], ['5', 'ถ', '๔'],
    ['6', 'ุ', 'ู'], ['7', 'ึ', '฿'], ['8', 'ค', '๕'], ['9', 'ต', '๖'], ['0', 'จ', '๗'],
    ['-', 'ข', '๘'], ['=', 'ช', '๙'],
    ['q', 'ๆ', '๐'], ['w', 'ไ', ''], ['e', 'ำ', 'ฎ'], ['r', 'พ', 'ฑ'], ['t', 'ะ', 'ธ'],
    ['y', 'ั', 'ํ'], ['u', 'ี', '๊'], ['i', 'ร', 'ณ'], ['o', 'น', 'ฯ'], ['p', 'ย', 'ญ'],
    ['[', 'บ', 'ฐ'], [']', 'ล', ''], ['\\', 'ฃ', 'ฅ'],
    ['a', 'ฟ', 'ฤ'], ['s', 'ห', 'ฆ'], ['d', 'ก', 'ฏ'], ['f', 'ด', 'โ'], ['g', 'เ', 'ฌ'],
    ['h', '้', '็'], ['j', '่', '๋'], ['k', 'า', 'ษ'], ['l', 'ส', 'ศ'], [';', 'ว', 'ซ'], ["'", 'ง', ''],
    ['z', 'ผ', ''], ['x', 'ป', ''], ['c', 'แ', 'ฉ'], ['v', 'อ', 'ฮ'], ['b', 'ิ', 'ฺ'],
    ['n', 'ื', '์'], ['m', 'ท', ''], [',', 'ม', 'ฒ'], ['.', 'ใ', 'ฬ'], ['/', 'ฝ', 'ฦ'],
  ];

  // ตัวอักษร → HID (ไม่สนตัวพิมพ์ใหญ่/เล็ก และไม่สนว่าต้องกด Shift หรือไม่)
  const CHAR_HID = new Map();
  for (let i = 0; i < 26; i++) {
    CHAR_HID.set(String.fromCharCode(97 + i), 0x04 + i);
    CHAR_HID.set(String.fromCharCode(65 + i), 0x04 + i);
  }
  for (const [plain, shifted, hid] of US_KEYS) {
    CHAR_HID.set(plain, hid);
    CHAR_HID.set(shifted, hid);
  }
  for (const [us, plain, shifted] of KEDMANEE) {
    const hid = CHAR_HID.get(us);
    if (plain && !CHAR_HID.has(plain)) CHAR_HID.set(plain, hid);
    if (shifted && !CHAR_HID.has(shifted)) CHAR_HID.set(shifted, hid);
  }

  // ===================== ฟังก์ชัน =====================

  /** จำนวนตัวอักษรแบบ code point (สระ/วรรณยุกต์ไทยนับแยก, emoji นับ 1) */
  function cpLen(s) { return Array.from(s).length; }

  /** เทียบข้อความก่อน/หลัง → { backspaces, insert } (นับเป็น code point) */
  function diff(before, after) {
    const a = Array.from(before), b = Array.from(after);
    let i = 0;
    while (i < a.length && i < b.length && a[i] === b[i]) i++;
    return { backspaces: a.length - i, insert: b.slice(i).join('') };
  }

  function utf8Len(cp) {
    const c = cp.codePointAt(0);
    return c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
  }

  /** แบ่งข้อความเป็นท่อนละ ≤ maxBytes ไบต์ UTF-8 โดยไม่ตัดกลาง code point */
  function splitUtf8(text, maxBytes = KBD_CFG.TEXT_MAX_BYTES) {
    const out = [];
    let cur = '', bytes = 0;
    for (const ch of text) {
      const n = utf8Len(ch);
      if (bytes + n > maxBytes && cur) { out.push(cur); cur = ''; bytes = 0; }
      cur += ch;
      bytes += n;
    }
    if (cur) out.push(cur);
    return out;
  }

  /** ตัวอักษร (ตัวแรก) → HID ของปุ่มจริง สำหรับกดพร้อม modifier — null ถ้าไม่มีบนแป้น */
  function charToHid(ch) {
    const first = Array.from(ch)[0];
    if (first === undefined) return null;
    const hid = CHAR_HID.get(first);
    return hid === undefined ? null : hid;
  }

  /** KeyboardEvent.key ของปุ่มพิเศษ → HID — null ถ้าไม่ใช่ปุ่มที่รองรับ */
  function keyNameToHid(key) {
    return Object.prototype.hasOwnProperty.call(KEY_NAME_HID, key) ? KEY_NAME_HID[key] : null;
  }

  /** { ctrl, shift, alt, win } → byte ของ mods */
  function modsByte(m) {
    return (m.ctrl ? MOD.CTRL : 0) | (m.shift ? MOD.SHIFT : 0) | (m.alt ? MOD.ALT : 0) | (m.win ? MOD.WIN : 0);
  }

  // ---------- encode ข้อความ protocol ----------
  const MSG = { TEXT: 0x10, KEY: 0x11, KEY_TAP: 0x12 };
  const encoder = typeof TextEncoder !== 'undefined' ? new TextEncoder() : null;

  /** 0x10 — text ต้องไม่เกิน TEXT_MAX_BYTES (ใช้ splitUtf8 ก่อน) */
  function encodeText(text) {
    const bytes = encoder.encode(text);
    const out = new Uint8Array(3 + bytes.length);
    out[0] = MSG.TEXT;
    out[1] = bytes.length & 0xff;
    out[2] = bytes.length >> 8;
    out.set(bytes, 3);
    return out;
  }
  function encodeKey(hid, down) { return new Uint8Array([MSG.KEY, hid, down ? 1 : 0]); }
  function encodeKeyTap(mods, hid) { return new Uint8Array([MSG.KEY_TAP, mods & 0x0f, hid]); }

  /**
   * สถานะของช่องพิมพ์ในโหมดพิมพ์สด
   *
   * แต่ละ event `input` → onInput(ค่าใหม่, composing) คืน
   *   { backspaces, insert, reset }  — reset = ค่าที่ต้องตั้งให้ช่องพิมพ์ (null = ไม่ต้องแตะ)
   * ห้ามเปลี่ยนค่าในช่องระหว่าง composing → reset จะเป็น null เสมอตอน composing
   */
  class LiveTyper {
    constructor(sentinel = KBD_CFG.SENTINEL, maxChars = KBD_CFG.MAX_BUFFER_CHARS) {
      this.sentinel = sentinel;
      this.maxChars = maxChars;
      this.value = sentinel;
    }

    /** ต้องรีเซ็ตไหม: ตัวกันชนถูกลบไปบางส่วน หรือข้อความยาวเกิน */
    needsReset() {
      return !this.value.startsWith(this.sentinel) ||
        cpLen(this.value) - cpLen(this.sentinel) > this.maxChars;
    }

    onInput(value, composing) {
      const d = diff(this.value, value);
      this.value = value;
      let reset = null;
      if (!composing && this.needsReset()) reset = this.reset();
      return { backspaces: d.backspaces, insert: d.insert, reset };
    }

    /** หลัง composition จบ (ช่วงนั้นห้ามรีเซ็ต) — คืนค่าที่ต้องตั้ง หรือ null */
    afterComposition() {
      return this.needsReset() ? this.reset() : null;
    }

    /** ล้าง buffer (หลัง Enter / ว่างนาน) — คืนค่าที่ต้องตั้งให้ช่องพิมพ์ */
    reset() {
      this.value = this.sentinel;
      return this.value;
    }

    /** ข้อความที่ผู้ใช้พิมพ์อยู่ในช่องตอนนี้ (ไม่รวมตัวกันชน) */
    typed() {
      return this.value.startsWith(this.sentinel) ? this.value.slice(this.sentinel.length) : '';
    }
  }

  /** ข้อความ preview: ต่อท้ายแล้วลบ ตามสิ่งที่ส่งไป PC จริง — เก็บแค่ N ตัวล่าสุด */
  function applyPreview(preview, backspaces, insert, max = KBD_CFG.PREVIEW_CHARS) {
    const a = Array.from(preview);
    a.length = Math.max(0, a.length - backspaces);
    const out = a.concat(Array.from(insert));
    return out.slice(Math.max(0, out.length - max)).join('');
  }

  const KbdCore = {
    KBD_CFG, MOD, HID, MOD_HID, MSG, KEDMANEE,
    cpLen, diff, splitUtf8, charToHid, keyNameToHid, modsByte,
    encodeText, encodeKey, encodeKeyTap, LiveTyper, applyPreview,
  };
  if (typeof module === 'object' && module.exports) module.exports = KbdCore;
  else root.KbdCore = KbdCore;
})(typeof globalThis !== 'undefined' ? globalThis : this);
