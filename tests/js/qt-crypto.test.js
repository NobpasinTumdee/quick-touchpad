// เทสต์ web/qt-crypto.js — ต้องให้ผลตรงกับ tests/vectors/crypto-v3.json (สร้างจากฝั่ง Rust)
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const C = require('../../web/qt-crypto.js');

const V = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'vectors', 'crypto-v3.json'), 'utf8'));
const hex = (u8) => Buffer.from(u8).toString('hex');
const unhex = (s) => new Uint8Array(Buffer.from(s, 'hex'));

test('HMAC-SHA512 ตรงกับ RFC 4231', () => {
  const rfc = [
    '87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854',
    '164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737',
    '80b24263c7c1a3ebb71493c1dd7be8b49b46d1f41b4aeec1121b013783f8f3526b56d037e05f2598bd0fd2215d6a1e5295e64f73f63f0aec8b915a985d786598',
    'e37b6a775dc87dbaa4dfa9f96e5e3ffddebd71f8867289865df5a32d20cdc944b6022cac3c4982b10d5eeb55c3e4de15134676fb6de0446065c97440fa8c6a58',
  ];
  V.hmac_sha512_rfc4231.forEach((c, i) => {
    assert.equal(hex(C.hmacSha512(unhex(c.key), unhex(c.data))), rfc[i]);
    assert.equal(c.mac, rfc[i]);
  });
  // แบ่ง message เป็นหลายส่วนต้องได้ผลเท่ากัน
  const c = V.hmac_sha512_rfc4231[1];
  const d = unhex(c.data);
  assert.equal(hex(C.hmacSha512(unhex(c.key), d.subarray(0, 3), d.subarray(3))), c.mac);
});

test('การจับคู่: X25519, transcript, proof, K ตรงกับ Rust', () => {
  const p = V.pair;
  const client = C.keyPair(unhex(p.client_secret));
  const server = C.keyPair(unhex(p.server_secret));
  assert.equal(hex(client.publicKey), p.cpk);
  assert.equal(hex(server.publicKey), p.spk);
  assert.equal(hex(C.shared(client.secretKey, server.publicKey)), p.shared);
  const t = C.transcript(client.publicKey, server.publicKey, unhex(p.sn));
  assert.equal(hex(t), p.transcript);
  assert.equal(hex(C.proofClient(unhex(p.secret_qr), t)), p.proof_c_qr);
  assert.equal(hex(C.proofServer(unhex(p.secret_qr), t)), p.proof_s_qr);
  assert.equal(hex(C.proofClient('1234', t)), p.proof_c_pin);
  assert.equal(hex(C.proofServer('1234', t)), p.proof_s_pin);
  assert.equal(hex(C.deviceKey(unhex(p.shared), t)), p.device_key);

  // ขั้นตอนระดับสูง
  const step = C.pairStep(client, server.publicKey, unhex(p.sn), unhex(p.secret_qr));
  assert.equal(hex(step.proofC), p.proof_c_qr);
  assert.equal(hex(step.verify(unhex(p.proof_s_qr))), p.device_key);
  const pin = C.pairStep(client, server.publicKey, unhex(p.sn), '1234');
  assert.equal(hex(pin.proofC), p.proof_c_pin);
});

test('proof_s ผิด → ไม่ได้กุญแจ (มือถือต้องไม่บันทึกอะไร)', () => {
  const p = V.pair;
  const client = C.keyPair(unhex(p.client_secret));
  const step = C.pairStep(client, unhex(p.spk), unhex(p.sn), unhex(p.secret_qr));
  const bad = unhex(p.proof_s_qr);
  bad[10] ^= 1;
  assert.equal(step.verify(bad), null);
  assert.equal(step.verify(unhex(p.proof_s_pin)), null, 'proof ของ secret อื่น');
  assert.equal(step.verify(new Uint8Array(0)), null);
  assert.equal(step.verify(unhex(p.proof_c_qr)), null, 'สะท้อน proof_c กลับมา');
});

test('จุด low-order ถูกปฏิเสธ', () => {
  const k = C.keyPair();
  assert.equal(C.shared(k.secretKey, new Uint8Array(32)), null);
  assert.equal(C.pairStep(k, new Uint8Array(32), new Uint8Array(16), '1234'), null);
});

test('session: MAC, Ks และ secretbox ตรงกับ Rust', () => {
  const s = V.session;
  const k = unhex(s.device_key), sn = unhex(s.sn), cn = unhex(s.cn);
  assert.equal(hex(C.authMac(k, 'ws', sn, cn)), s.auth_mac_ws);
  assert.equal(hex(C.authMac(k, 'audio', sn, cn)), s.auth_mac_audio);
  assert.equal(hex(C.sessionKey(k, 'ws', sn, cn)), s.session_key_ws);
  assert.equal(hex(C.sessionKey(k, 'audio', sn, cn)), s.session_key_audio);
  assert.throws(() => C.sessionKey(k, 'other', sn, cn));

  const ks = unhex(s.session_key_ws);
  const client = C.SessionCipher.client(ks);
  const server = C.SessionCipher.server(ks);
  for (const b of s.boxes) {
    if (b.dir === 'c2s') {
      assert.equal(hex(client.seal(unhex(b.plain))), b.boxed, `c2s #${b.counter}`);
      assert.equal(hex(server.open(unhex(b.boxed))), b.plain);
    } else {
      assert.equal(hex(server.seal(unhex(b.plain))), b.boxed, `s2c #${b.counter}`);
    }
  }
  // client ถอดข้อความของ server ได้ และแยกชนิดถูก
  const c2 = C.SessionCipher.client(ks);
  const s2c = s.boxes.filter((b) => b.dir === 's2c');
  const hello = c2.openMsg(unhex(s2c[0].boxed));
  assert.deepEqual(hello.json, { type: 'hello', protocol: 3, pc_name: 'PC' });
  assert.deepEqual(Array.from(c2.openMsg(unhex(s2c[1].boxed)).bin), [0x0a]);
});

test('ข้อความถูกแก้ 1 ไบต์ / ส่งซ้ำ / counter ข้าม / ทิศกลับ → ถูกปฏิเสธ', () => {
  const ks = unhex(V.session.session_key_ws);
  const s2c = V.session.boxes.filter((b) => b.dir === 's2c').map((b) => unhex(b.boxed));

  // แก้ไบต์เดียว (ทุกตำแหน่ง)
  for (let i = 0; i < s2c[0].length; i++) {
    const m = s2c[0].slice();
    m[i] ^= 0x80;
    assert.equal(C.SessionCipher.client(ks).open(m), null, `byte ${i}`);
  }
  // replay
  let c = C.SessionCipher.client(ks);
  assert.ok(c.open(s2c[0]));
  assert.equal(c.open(s2c[0]), null);
  assert.equal(c.open(s2c[1]), null, 'เสียแล้วต้องเสียตลอด');
  // counter ข้าม (ข้อความแรกหาย)
  c = C.SessionCipher.client(ks);
  assert.equal(c.open(s2c[1]), null);
  // ทิศกลับ: ข้อความ c2s ถอดด้วยฝั่ง client ไม่ได้
  const c2s = unhex(V.session.boxes[0].boxed);
  assert.equal(C.SessionCipher.client(ks).open(c2s), null);
  // key ของ /audio ใช้กับ /ws ไม่ได้
  assert.equal(C.SessionCipher.client(unhex(V.session.session_key_audio)).open(s2c[0]), null);
});

test('answerChallenge สร้าง MAC ที่ตรวจได้', () => {
  const s = V.session;
  const k = unhex(s.device_key), sn = unhex(s.sn);
  const a = C.answerChallenge(k, 'audio', sn);
  const msg = JSON.parse(a.msg);
  assert.equal(msg.type, 'auth');
  const cn = C.unb64(msg.cn, 16);
  assert.equal(msg.mac, C.b64(C.authMac(k, 'audio', sn, cn)));
  const server = C.SessionCipher.server(C.sessionKey(k, 'audio', sn, cn));
  assert.deepEqual(Array.from(server.open(a.cipher.sealBin([0x09]))), [0x00, 0x09]);
});

test('base64url', () => {
  assert.equal(C.b64(new Uint8Array([0xfb, 0xff])), '-_8');
  assert.deepEqual(Array.from(C.unb64('-_8')), [0xfb, 0xff]);
  assert.equal(C.unb64('-_8', 3), null);
  assert.equal(C.unb64('+/8'), null);
  assert.equal(C.unb64('-_8='), null);
  for (let n = 0; n < 40; n++) {
    const u = C.randomBytes(n);
    assert.deepEqual(Array.from(C.unb64(C.b64(u), n)), Array.from(u));
    assert.equal(C.b64(u), Buffer.from(u).toString('base64url'));
  }
});
