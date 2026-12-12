//! แปลงคำสั่งคีย์บอร์ด → ลำดับ event (pure, ไม่ผูก OS — ทดสอบได้)
//!
//! backend แปลง [`KeyEvent`] เป็น input ของ OS อีกที (Windows: `INPUT` ของ SendInput)

use crate::config::TEXT_BATCH_UNITS;
use crate::keys::{self, MODIFIER_ORDER, modbits};

/// event คีย์บอร์ดหนึ่งตัว
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// UTF-16 code unit (ไม่ขึ้นกับ layout ภาษาของ PC)
    Unicode { unit: u16, up: bool },
    /// ปุ่มจริง (HID)
    Key { hid: u8, up: bool },
}

fn tap(out: &mut Vec<KeyEvent>, hid: u8) {
    out.push(KeyEvent::Key { hid, up: false });
    out.push(KeyEvent::Key { hid, up: true });
}

/// ข้อความ → ชุดของ event (ส่งทีละชุด แล้วพักระหว่างชุด)
///
/// - ตัวอักษรทั่วไป → Unicode ทีละ code unit (down+up) — surrogate pair อยู่ในชุดเดียวกันเสมอ
/// - `\n` → Enter, `\t` → Tab, `\r` → ข้าม
/// - ชุดละไม่เกิน ~[`TEXT_BATCH_UNITS`] code unit
pub fn text_batches(text: &str) -> Vec<Vec<KeyEvent>> {
    let mut batches = Vec::new();
    let mut cur: Vec<KeyEvent> = Vec::new();
    let mut units = 0usize;
    let mut buf = [0u16; 2];
    for ch in text.chars() {
        let encoded: &[u16] = match ch {
            '\r' => continue,
            '\n' | '\t' => &[],
            _ => ch.encode_utf16(&mut buf),
        };
        let cost = encoded.len().max(1);
        if units + cost > TEXT_BATCH_UNITS && !cur.is_empty() {
            batches.push(std::mem::take(&mut cur));
            units = 0;
        }
        match ch {
            '\n' => tap(&mut cur, keys::ENTER),
            '\t' => tap(&mut cur, keys::TAB),
            _ => {
                for &unit in encoded {
                    cur.push(KeyEvent::Unicode { unit, up: false });
                    cur.push(KeyEvent::Unicode { unit, up: true });
                }
            }
        }
        units += cost;
    }
    if !cur.is_empty() {
        batches.push(cur);
    }
    batches
}

/// กดปุ่มหนึ่งครั้งพร้อม modifier: กด mods → กด/ปล่อยปุ่ม → ปล่อย mods ย้อนลำดับ (ส่งในครั้งเดียว)
pub fn key_tap(mods: u8, hid: u8) -> Vec<KeyEvent> {
    let mods = mods & modbits::ALL;
    let active: Vec<u8> = MODIFIER_ORDER
        .iter()
        .filter(|(bit, m)| mods & bit != 0 && *m != hid)
        .map(|&(_, m)| m)
        .collect();
    let mut out = Vec::with_capacity(active.len() * 2 + 2);
    for &m in &active {
        out.push(KeyEvent::Key { hid: m, up: false });
    }
    tap(&mut out, hid);
    for &m in active.iter().rev() {
        out.push(KeyEvent::Key { hid: m, up: true });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::KeyEvent::{Key, Unicode};
    use super::*;

    fn units_of(batches: &[Vec<KeyEvent>]) -> Vec<u16> {
        batches
            .iter()
            .flatten()
            .filter_map(|e| match *e {
                Unicode { unit, up: false } => Some(unit),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn ascii_is_down_up_per_unit() {
        let b = text_batches("ab");
        assert_eq!(
            b,
            vec![vec![
                Unicode {
                    unit: 'a' as u16,
                    up: false
                },
                Unicode {
                    unit: 'a' as u16,
                    up: true
                },
                Unicode {
                    unit: 'b' as u16,
                    up: false
                },
                Unicode {
                    unit: 'b' as u16,
                    up: true
                },
            ]]
        );
    }

    #[test]
    fn thai_with_combining_marks() {
        // "ที่" = ท + ี + ่ (3 code point, 3 unit)
        let b = text_batches("ที่น้ำ");
        assert_eq!(units_of(&b), "ที่น้ำ".encode_utf16().collect::<Vec<_>>());
        assert_eq!(units_of(&b).len(), 6);
    }

    #[test]
    fn emoji_surrogate_pair_stays_together() {
        let b = text_batches("😀");
        assert_eq!(units_of(&b), vec![0xD83D, 0xDE00]);
        // ชุดแรกเกือบเต็ม → emoji ต้องย้ายไปชุดถัดไปทั้งคู่ ไม่แยก high/low
        let s = format!("{}😀", "a".repeat(TEXT_BATCH_UNITS - 1));
        let b = text_batches(&s);
        assert_eq!(b.len(), 2);
        assert_eq!(units_of(&b[1..]), vec![0xD83D, 0xDE00]);
    }

    #[test]
    fn newline_tab_and_cr() {
        let b = text_batches("a\r\n\tb");
        let flat: Vec<KeyEvent> = b.into_iter().flatten().collect();
        assert_eq!(
            flat,
            vec![
                Unicode {
                    unit: 'a' as u16,
                    up: false
                },
                Unicode {
                    unit: 'a' as u16,
                    up: true
                },
                Key {
                    hid: keys::ENTER,
                    up: false
                },
                Key {
                    hid: keys::ENTER,
                    up: true
                },
                Key {
                    hid: keys::TAB,
                    up: false
                },
                Key {
                    hid: keys::TAB,
                    up: true
                },
                Unicode {
                    unit: 'b' as u16,
                    up: false
                },
                Unicode {
                    unit: 'b' as u16,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn batches_are_bounded() {
        let s = "x".repeat(100);
        let b = text_batches(&s);
        assert_eq!(b.len(), 100usize.div_ceil(TEXT_BATCH_UNITS));
        assert!(b.iter().all(|c| c.len() <= TEXT_BATCH_UNITS * 2));
        assert_eq!(units_of(&b).len(), 100);
        assert!(text_batches("").is_empty());
        assert!(text_batches("\r\r").is_empty());
    }

    #[test]
    fn key_tap_order() {
        let ev = key_tap(modbits::CTRL | modbits::SHIFT, keys::C);
        assert_eq!(
            ev,
            vec![
                Key {
                    hid: keys::LEFT_CTRL,
                    up: false
                },
                Key {
                    hid: keys::LEFT_SHIFT,
                    up: false
                },
                Key {
                    hid: keys::C,
                    up: false
                },
                Key {
                    hid: keys::C,
                    up: true
                },
                Key {
                    hid: keys::LEFT_SHIFT,
                    up: true
                },
                Key {
                    hid: keys::LEFT_CTRL,
                    up: true
                },
            ]
        );
        // ไม่มี mod / bit ที่ไม่รู้จัก
        assert_eq!(key_tap(0xF0, keys::A).len(), 2);
        // ทุก mod: Ctrl Shift Alt Win กด/ปล่อยเป็นคู่สมมาตร
        let all = key_tap(modbits::ALL, keys::TAB);
        assert_eq!(all.len(), 10);
        let downs: Vec<_> = all[..4].to_vec();
        let ups: Vec<_> = all[6..].iter().rev().copied().collect();
        for (d, u) in downs.iter().zip(&ups) {
            match (d, u) {
                (Key { hid: a, up: false }, Key { hid: b, up: true }) => assert_eq!(a, b),
                _ => panic!("bad pair {d:?} {u:?}"),
            }
        }
        // mod ที่ตรงกับปุ่มเอง (เช่น Shift+LeftShift) ไม่กดซ้ำ
        assert_eq!(key_tap(modbits::SHIFT, keys::LEFT_SHIFT).len(), 2);
    }
}
