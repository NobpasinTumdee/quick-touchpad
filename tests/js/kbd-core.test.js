// เทสต์ของ web/kbd-core.js — รัน: node --test tests/js/
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const K = require(path.join(__dirname, '..', '..', 'web', 'kbd-core.js'));

const S = K.KBD_CFG.SENTINEL;

/** จำลอง PC: ใช้ผลของ diff กับข้อความบน PC */
function pcApply(pc, r) {
  const a = Array.from(pc);
  a.length = Math.max(0, a.length - r.backspaces);
  return a.join('') + r.insert;
}

/** ป้อนค่าในช่องทีละ event แล้วคืนข้อความบน PC */
function typeSeq(values, { composing = false, pc = '' } = {}) {
  const t = new K.LiveTyper();
  for (const v of values) pc = pcApply(pc, t.onInput(S + v, composing));
  return { pc, t };
}

test('พิมพ์ต่อท้ายและลบ', () => {
  assert.deepEqual(K.diff('ab', 'abc'), { backspaces: 0, insert: 'c' });
  assert.deepEqual(K.diff('abc', 'ab'), { backspaces: 1, insert: '' });
  assert.equal(typeSeq(['h', 'he', 'hel', 'he', 'hey']).pc, 'hey');
});

test('autocorrect แทนที่ทั้งคำ', () => {
  assert.deepEqual(K.diff('I teh', 'I the '), { backspaces: 2, insert: 'he ' });
  assert.equal(typeSeq(['teh', 'the ']).pc, 'the ');
  // คำแนะนำแทนที่ทั้งคำ (ไม่มีส่วนต้นร่วมกัน)
  assert.equal(typeSeq(['helo', 'Hello ']).pc, 'Hello ');
});

test('composition ที่อัปเดตทีละตัว (Gboard/iOS) — ไม่รีเซ็ตระหว่าง composing', () => {
  const t = new K.LiveTyper();
  let pc = '';
  for (const v of ['ส', 'สว', 'สวั', 'สวัส', 'สวัสด', 'สวัสดี']) {
    const r = t.onInput(S + v, true);
    assert.equal(r.reset, null, 'ห้ามแตะช่องตอน composing');
    pc = pcApply(pc, r);
  }
  assert.equal(pc, 'สวัสดี');
  // composition แทนที่คำที่กำลังพิมพ์ทั้งก้อน
  pc = pcApply(pc, t.onInput(S + 'สวัสดีครับ', true));
  assert.equal(pc, 'สวัสดีครับ');
  assert.equal(t.afterComposition(), null);
});

test('ภาษาไทย "ที่" และ "น้ำ" นับเป็น code point', () => {
  assert.equal(K.cpLen('ที่'), 3);
  assert.equal(K.cpLen('น้ำ'), 3);
  assert.deepEqual(K.diff('ที่', ''), { backspaces: 3, insert: '' });
  assert.deepEqual(K.diff('น้ำ', 'น้'), { backspaces: 1, insert: '' });
  assert.equal(typeSeq(['ที่', 'ที่น', 'ที่น้', 'ที่น้ำ', 'ที่']).pc, 'ที่');
});

test('emoji', () => {
  assert.equal(K.cpLen('😀'), 1);
  assert.deepEqual(K.diff('a😀', 'a'), { backspaces: 1, insert: '' });
  assert.deepEqual(K.diff('a😀', 'a😁'), { backspaces: 1, insert: '😁' });
  assert.equal(typeSeq(['hi', 'hi😀', 'hi']).pc, 'hi');
});

test('Backspace ค้างตอน buffer ว่าง (sentinel) ลบต่อเนื่องบน PC', () => {
  const t = new K.LiveTyper();
  let pc = 'ข้อความเดิมบน PC';
  let field = t.value;
  for (let i = 0; i < 10; i++) {
    // คีย์บอร์ดลบ 1 ตัวจากท้ายช่อง
    field = Array.from(field).slice(0, -1).join('');
    const r = t.onInput(field, false);
    assert.equal(r.backspaces, 1);
    assert.equal(r.insert, '');
    assert.equal(r.reset, S, 'ต้องเติมตัวกันชนกลับทันที');
    field = r.reset;
    pc = pcApply(pc, r);
  }
  assert.equal(pc, 'ข้อควา'); // 16 code point − 10
  // ลบหลายตัวในครั้งเดียว (ลบทั้งคำ) ก็นับถูก
  const r = t.onInput('', false);
  assert.equal(r.backspaces, K.cpLen(S));
  assert.equal(r.reset, S);
});

test('ตอน composing ไม่เติมตัวกันชน แต่เติมหลังจบ', () => {
  const t = new K.LiveTyper();
  const r = t.onInput(S.slice(1), true);
  assert.equal(r.backspaces, 1);
  assert.equal(r.reset, null);
  assert.equal(t.afterComposition(), S);
});

test('buffer ยาวเกินถูกรีเซ็ต (เฉพาะตอนไม่ composing)', () => {
  const t = new K.LiveTyper(S, 5);
  assert.equal(t.onInput(S + 'abcde', false).reset, null);
  assert.equal(t.onInput(S + 'abcdef', true).reset, null);
  const r = t.onInput(S + 'abcdefg', false);
  assert.equal(r.insert, 'g');
  assert.equal(r.reset, S);
  assert.equal(t.typed(), '');
});

test('Enter: ปุ่ม Enter และล้าง buffer', () => {
  const t = new K.LiveTyper();
  t.onInput(S + 'hello', false);
  assert.equal(K.HID.ENTER, 0x28);
  assert.deepEqual(Array.from(K.encodeKeyTap(0, K.HID.ENTER)), [0x12, 0, 0x28]);
  assert.equal(t.reset(), S);
  // พิมพ์ต่อหลัง Enter ไม่ต้องลบอะไร
  assert.deepEqual(t.onInput(S + 'x', false), { backspaces: 0, insert: 'x', reset: null });
});

test('Ctrl + ตัวพิมพ์ใหญ่ ได้ Ctrl + ตัวเล็ก (ไม่ใส่ Shift เอง)', () => {
  assert.equal(K.charToHid('C'), 0x06);
  assert.equal(K.charToHid('c'), 0x06);
  const mods = K.modsByte({ ctrl: true });
  assert.equal(mods, K.MOD.CTRL);
  assert.deepEqual(Array.from(K.encodeKeyTap(mods, K.charToHid('C'))), [0x12, 0x01, 0x06]);
  assert.equal(K.modsByte({ ctrl: true, shift: true, alt: true, win: true }), 0x0f);
  // สัญลักษณ์ที่ต้องกด Shift ก็ได้ปุ่มเดียวกัน
  assert.equal(K.charToHid('!'), K.charToHid('1'));
  assert.equal(K.charToHid('?'), 0x38);
});

test('Ctrl + "แ" ได้ Ctrl+C (ผังเกษมณี)', () => {
  assert.equal(K.charToHid('แ'), 0x06);
  assert.equal(K.charToHid('อ'), 0x19); // V
  assert.equal(K.charToHid('ป'), 0x1B); // X
  assert.equal(K.charToHid('ผ'), 0x1D); // Z
  assert.equal(K.charToHid('ฟ'), 0x04); // A
  assert.equal(K.charToHid('ฉ'), 0x06); // Shift+C ก็ปุ่ม C
  assert.equal(K.charToHid('ไ'), 0x1A); // W
  assert.equal(K.charToHid('ๆ'), 0x14); // Q
  assert.equal(K.charToHid('😀'), null);
  assert.equal(K.charToHid(''), null);
  // ผังไม่มีตัวซ้ำ
  const seen = new Set();
  for (const [, a, b] of K.KEDMANEE) {
    for (const c of [a, b]) {
      if (!c) continue;
      assert.ok(!seen.has(c), `ซ้ำ: ${c}`);
      seen.add(c);
    }
  }
});

test('แบ่งท่อน 512 ไบต์โดยไม่ตัดกลางตัวอักษร', () => {
  const thai = 'ก'.repeat(200); // 600 ไบต์
  const parts = K.splitUtf8(thai, 512);
  assert.equal(parts.length, 2);
  assert.equal(Buffer.byteLength(parts[0]), 510);
  assert.equal(parts.join(''), thai);
  const emoji = 'a' + '😀'.repeat(200); // 801 ไบต์
  const p2 = K.splitUtf8(emoji, 512);
  assert.ok(p2.every((p) => Buffer.byteLength(p) <= 512));
  assert.equal(p2.join(''), emoji);
  assert.ok(p2.every((p) => !/[\uD800-\uDBFF]$/.test(p)), 'ไม่ตัดกลาง surrogate pair');
  assert.deepEqual(K.splitUtf8(''), []);
  assert.deepEqual(K.splitUtf8('abc'), ['abc']);
});

test('encode ข้อความ 0x10 ตรงกับ protocol', () => {
  const b = K.encodeText('ที่');
  assert.deepEqual(Array.from(b.slice(0, 3)), [0x10, 9, 0]);
  assert.equal(Buffer.from(b.slice(3)).toString('utf8'), 'ที่');
  assert.deepEqual(Array.from(K.encodeKey(K.HID.LALT, true)), [0x11, 0xe2, 1]);
});

test('ปุ่มของคีย์บอร์ดจริง (Bluetooth)', () => {
  assert.equal(K.keyNameToHid('ArrowLeft'), 0x50);
  assert.equal(K.keyNameToHid('F5'), 0x3e);
  assert.equal(K.keyNameToHid('Escape'), 0x29);
  assert.equal(K.keyNameToHid('a'), null);
  assert.equal(K.keyNameToHid('Unidentified'), null);
  assert.equal(K.keyNameToHid('constructor'), null);
});

test('preview เก็บ 30 ตัวล่าสุดและลบตาม Backspace', () => {
  let p = K.applyPreview('', 0, 'สวัสดี');
  p = K.applyPreview(p, 1, '');
  assert.equal(p, 'สวัสด');
  p = K.applyPreview(p, 0, 'x'.repeat(40));
  assert.equal(K.cpLen(p), 30);
  assert.equal(K.applyPreview('ab', 5, ''), '');
});
