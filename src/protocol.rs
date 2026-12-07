//! WebSocket binary protocol (pure — ไม่มี I/O) ดูรายละเอียดใน `docs/PROTOCOL.md`
//!
//! ทุกข้อความขึ้นต้นด้วย type 1 ไบต์ ตามด้วย payload แบบ little-endian
//!
//! กติกา forward-compat:
//! - type ที่ไม่รู้จัก → [`parse`] คืน `None` (server ignore, ไม่ตัดการเชื่อมต่อ)
//! - payload สั้นกว่าที่กำหนด → `None`
//! - payload ยาวกว่าที่กำหนด → อ่านเฉพาะส่วนที่รู้จัก ส่วนเกินทิ้ง (เผื่อเวอร์ชันหน้าต่อท้าย field ใหม่)
//! - ตัวเลขทุกตัวถูก clamp ตาม `config`

use crate::config::{MAX_MOVE_DELTA, MAX_SCROLL_DELTA};
use crate::input::MouseButton;

/// type byte ของแต่ละข้อความ
pub mod msg_type {
    /// C→S `dx:i16, dy:i16` ขยับเมาส์แบบ relative
    pub const MOVE: u8 = 0x01;
    /// C→S `btn:u8, down:u8` กด/ปล่อยปุ่ม
    pub const BUTTON: u8 = 0x02;
    /// C→S `btn:u8` คลิก (down+up)
    pub const CLICK: u8 = 0x03;
    /// C→S `dx:i16, dy:i16` scroll หน่วย wheel (120 = 1 notch)
    pub const SCROLL: u8 = 0x04;
    /// C→S ping
    pub const PING: u8 = 0x09;
    /// S→C pong
    pub const PONG: u8 = 0x0A;
    // จองไว้: 0x10–0x1F คีย์บอร์ด, 0x20–0x2F media/ระบบ, 0x30+ สำรอง
}

/// ข้อความจาก client ที่ parse แล้ว (ค่าถูก clamp แล้ว)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientMsg {
    Move {
        dx: i32,
        dy: i32,
    },
    Button {
        button: MouseButton,
        down: bool,
    },
    Click {
        button: MouseButton,
    },
    /// `dy > 0` = หมุนล้อขึ้น (เนื้อหาเลื่อนลง/ดูด้านบน), `dx > 0` = เลื่อนไปทางขวา — ตรงกับ Windows
    Scroll {
        dx: i32,
        dy: i32,
    },
    Ping,
}

/// แปลง byte ของปุ่ม (0=ซ้าย 1=ขวา 2=กลาง) → [`MouseButton`]
pub fn button_from_u8(b: u8) -> Option<MouseButton> {
    match b {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Right),
        2 => Some(MouseButton::Middle),
        _ => None,
    }
}

/// แปลง [`MouseButton`] → byte
pub fn button_to_u8(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
    }
}

fn read_i16(buf: &[u8], at: usize) -> Option<i16> {
    let bytes = buf.get(at..at + 2)?;
    Some(i16::from_le_bytes([bytes[0], bytes[1]]))
}

fn clamp(v: i16, max: i32) -> i32 {
    i32::from(v).clamp(-max, max)
}

/// parse ข้อความ binary จาก client — คืน `None` ถ้า ignore ได้ (type ไม่รู้จัก / สั้นเกิน / ค่าผิด)
pub fn parse(buf: &[u8]) -> Option<ClientMsg> {
    let (&ty, _) = buf.split_first()?;
    match ty {
        msg_type::MOVE => Some(ClientMsg::Move {
            dx: clamp(read_i16(buf, 1)?, MAX_MOVE_DELTA),
            dy: clamp(read_i16(buf, 3)?, MAX_MOVE_DELTA),
        }),
        msg_type::BUTTON => {
            let button = button_from_u8(*buf.get(1)?)?;
            let down = *buf.get(2)? != 0;
            Some(ClientMsg::Button { button, down })
        }
        msg_type::CLICK => Some(ClientMsg::Click {
            button: button_from_u8(*buf.get(1)?)?,
        }),
        msg_type::SCROLL => Some(ClientMsg::Scroll {
            dx: clamp(read_i16(buf, 1)?, MAX_SCROLL_DELTA),
            dy: clamp(read_i16(buf, 3)?, MAX_SCROLL_DELTA),
        }),
        msg_type::PING => Some(ClientMsg::Ping),
        _ => None,
    }
}

fn sat_i16(v: i32) -> [u8; 2] {
    // clamp ก่อนแปลง จึงไม่มีทาง overflow
    (v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16).to_le_bytes()
}

/// encode ข้อความ client (ใช้ในเทสต์ และเป็นเอกสารของรูปแบบ bytes)
pub fn encode(msg: &ClientMsg) -> Vec<u8> {
    match *msg {
        ClientMsg::Move { dx, dy } => {
            let mut v = vec![msg_type::MOVE];
            v.extend_from_slice(&sat_i16(dx));
            v.extend_from_slice(&sat_i16(dy));
            v
        }
        ClientMsg::Button { button, down } => {
            vec![msg_type::BUTTON, button_to_u8(button), u8::from(down)]
        }
        ClientMsg::Click { button } => vec![msg_type::CLICK, button_to_u8(button)],
        ClientMsg::Scroll { dx, dy } => {
            let mut v = vec![msg_type::SCROLL];
            v.extend_from_slice(&sat_i16(dx));
            v.extend_from_slice(&sat_i16(dy));
            v
        }
        ClientMsg::Ping => vec![msg_type::PING],
    }
}

/// ข้อความ pong (S→C)
pub const PONG: [u8; 1] = [msg_type::PONG];

/// ข้อความ `hello` (text JSON) ที่ส่งหลังตรวจ token ผ่าน
pub fn hello_json(pc_name: &str) -> String {
    serde_json::json!({
        "type": "hello",
        "protocol": crate::config::PROTOCOL_VERSION,
        "pc_name": pc_name,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_messages() {
        assert_eq!(
            parse(&[0x01, 0x05, 0x00, 0xFB, 0xFF]),
            Some(ClientMsg::Move { dx: 5, dy: -5 })
        );
        assert_eq!(
            parse(&[0x02, 0x01, 0x01]),
            Some(ClientMsg::Button {
                button: MouseButton::Right,
                down: true
            })
        );
        assert_eq!(
            parse(&[0x02, 0x00, 0x00]),
            Some(ClientMsg::Button {
                button: MouseButton::Left,
                down: false
            })
        );
        assert_eq!(
            parse(&[0x03, 0x02]),
            Some(ClientMsg::Click {
                button: MouseButton::Middle
            })
        );
        assert_eq!(
            parse(&[0x04, 0x78, 0x00, 0x88, 0xFF]),
            Some(ClientMsg::Scroll { dx: 120, dy: -120 })
        );
        assert_eq!(parse(&[0x09]), Some(ClientMsg::Ping));
    }

    #[test]
    fn roundtrip_encode_parse() {
        let msgs = [
            ClientMsg::Move { dx: -7, dy: 1999 },
            ClientMsg::Button {
                button: MouseButton::Middle,
                down: true,
            },
            ClientMsg::Click {
                button: MouseButton::Left,
            },
            ClientMsg::Scroll { dx: 0, dy: -360 },
            ClientMsg::Ping,
        ];
        for m in msgs {
            assert_eq!(parse(&encode(&m)), Some(m));
        }
    }

    #[test]
    fn too_short_is_ignored() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0x01]), None);
        assert_eq!(parse(&[0x01, 0x00, 0x00, 0x00]), None);
        assert_eq!(parse(&[0x02, 0x00]), None);
        assert_eq!(parse(&[0x03]), None);
        assert_eq!(parse(&[0x04, 0x00, 0x00]), None);
    }

    #[test]
    fn longer_payload_is_accepted() {
        assert_eq!(
            parse(&[0x03, 0x00, 0xAA, 0xBB]),
            Some(ClientMsg::Click {
                button: MouseButton::Left
            })
        );
        assert_eq!(parse(&[0x09, 0x01]), Some(ClientMsg::Ping));
    }

    #[test]
    fn unknown_type_and_bad_button_are_ignored() {
        for ty in [0x00, 0x05, 0x0A, 0x10, 0x1F, 0x20, 0x30, 0xFF] {
            assert_eq!(parse(&[ty, 0, 0, 0, 0]), None, "type {ty:#x}");
        }
        assert_eq!(parse(&[0x02, 0x03, 0x01]), None);
        assert_eq!(parse(&[0x03, 0xFF]), None);
    }

    #[test]
    fn values_are_clamped() {
        let max = i16::MAX.to_le_bytes();
        let min = i16::MIN.to_le_bytes();
        assert_eq!(
            parse(&[0x01, max[0], max[1], min[0], min[1]]),
            Some(ClientMsg::Move {
                dx: MAX_MOVE_DELTA,
                dy: -MAX_MOVE_DELTA
            })
        );
        assert_eq!(
            parse(&[0x04, min[0], min[1], max[0], max[1]]),
            Some(ClientMsg::Scroll {
                dx: -MAX_SCROLL_DELTA,
                dy: MAX_SCROLL_DELTA
            })
        );
        // encode ของค่าที่เกิน i16 ต้องไม่ wrap
        assert_eq!(
            encode(&ClientMsg::Move {
                dx: 100_000,
                dy: -100_000
            })[1..],
            [0xFF, 0x7F, 0x00, 0x80]
        );
    }

    #[test]
    fn hello_contains_protocol_version() {
        let v: serde_json::Value = serde_json::from_str(&hello_json("PC")).unwrap();
        assert_eq!(v["type"], "hello");
        assert_eq!(v["protocol"], 1);
        assert_eq!(v["pc_name"], "PC");
    }
}
