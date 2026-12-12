//! Input worker — thread เดียวที่เรียก [`InputBackend`] ทั้งเมาส์และคีย์บอร์ด
//!
//! - ลำดับ = ลำดับที่ connection ส่งเข้าคิว (เช่น คลิกช่องข้อความ → พิมพ์) เพราะมีผู้บริโภคคนเดียว
//! - คิวมีขอบเขต ([`INPUT_QUEUE_CAPACITY`]) เต็มแล้วผู้ส่ง `await` (backpressure) — ไม่สะสมไม่จำกัด
//! - `Move` ที่ต่อกันในคิวถูกรวมเป็นครั้งเดียว (ตามไม่ทันหลังข้อความยาว → เมาส์ไม่หน่วงสะสม)
//! - backend panic → จับไว้ ทำคำสั่งถัดไปต่อ
//! - thread จบเองเมื่อผู้ส่งทุกตัวถูก drop

use super::{InputBackend, MouseButton};
use crate::config::INPUT_QUEUE_CAPACITY;
use std::sync::Arc;
use tokio::sync::mpsc;

/// ปุ่มคีย์บอร์ดที่กดค้าง (bitset 256 HID)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeySet([u64; 4]);

impl KeySet {
    pub fn set(&mut self, hid: u8, on: bool) {
        let (i, bit) = (usize::from(hid / 64), 1u64 << (hid % 64));
        if on {
            self.0[i] |= bit;
        } else {
            self.0[i] &= !bit;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = u8> + '_ {
        (0..=255u8).filter(|&h| self.0[usize::from(h / 64)] & (1u64 << (h % 64)) != 0)
    }
}

/// คำสั่งในคิว
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputCmd {
    Move(i32, i32),
    Button(MouseButton, bool),
    Click(MouseButton),
    Scroll(i32, i32),
    Text(String),
    Key(u8, bool),
    KeyTap(u8, u8),
    /// ปล่อยปุ่มที่ connection หนึ่งกดค้างไว้ (ตอน connection ปิด) — ต่อท้ายคำสั่งของ connection นั้นเสมอ
    ReleaseAll {
        buttons: [bool; 3],
        keys: KeySet,
    },
}

/// ฝั่งส่งของคิว — clone ได้ (ทุก connection ใช้ worker เดียวกัน)
#[derive(Clone)]
pub struct InputQueue {
    tx: mpsc::Sender<InputCmd>,
}

impl InputQueue {
    /// เริ่ม worker thread สำหรับ `backend`
    pub fn spawn(backend: Arc<dyn InputBackend>) -> Self {
        let (tx, rx) = mpsc::channel(INPUT_QUEUE_CAPACITY);
        let spawned = std::thread::Builder::new()
            .name("qt-input".into())
            .spawn(move || run(rx, backend));
        if let Err(e) = spawned {
            // ผู้ส่งจะได้ error (คำสั่งถูกทิ้ง) — โปรแกรมไม่ล้ม
            eprintln!("[input] cannot start input worker: {e}");
        }
        Self { tx }
    }

    /// ส่งเข้าคิว รอถ้าคิวเต็ม — `false` ถ้า worker หยุดไปแล้ว
    pub async fn send(&self, cmd: InputCmd) -> bool {
        self.tx.send(cmd).await.is_ok()
    }

    /// ส่งจากที่ที่ `await` ไม่ได้ (เช่น `Drop`): ลองใส่คิวทันที เต็ม → ให้ thread ชั่วคราวรอใส่แทน
    /// (คำสั่งปล่อยปุ่มต้องไม่หาย และต้องต่อท้ายคำสั่งเดิมของ connection)
    pub fn send_from_sync(&self, cmd: InputCmd) {
        match self.tx.try_send(cmd) {
            Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => {}
            Err(mpsc::error::TrySendError::Full(cmd)) => {
                let tx = self.tx.clone();
                let spawned = std::thread::Builder::new()
                    .name("qt-input-release".into())
                    .spawn(move || {
                        let _ = tx.blocking_send(cmd);
                    });
                if let Err(e) = spawned {
                    eprintln!("[input] cannot queue key release: {e}");
                }
            }
        }
    }
}

fn run(mut rx: mpsc::Receiver<InputCmd>, backend: Arc<dyn InputBackend>) {
    let mut pending: Option<InputCmd> = None;
    loop {
        let cmd = match pending.take() {
            Some(c) => c,
            None => match rx.blocking_recv() {
                Some(c) => c,
                None => return,
            },
        };
        let cmd = match cmd {
            InputCmd::Move(mut dx, mut dy) => {
                // รวม Move ที่ต่อกันอยู่ในคิว
                loop {
                    match rx.try_recv() {
                        Ok(InputCmd::Move(a, b)) => {
                            dx = dx.saturating_add(a);
                            dy = dy.saturating_add(b);
                        }
                        Ok(other) => {
                            pending = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                InputCmd::Move(dx, dy)
            }
            other => other,
        };
        let backend = &*backend;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exec(backend, cmd)));
        if result.is_err() {
            eprintln!("[input] backend panicked — continuing");
        }
    }
}

fn exec(b: &dyn InputBackend, cmd: InputCmd) {
    match cmd {
        InputCmd::Move(dx, dy) => b.move_rel(dx, dy),
        InputCmd::Button(btn, down) => b.button(btn, down),
        InputCmd::Click(btn) => b.click(btn),
        InputCmd::Scroll(dx, dy) => b.scroll(dx, dy),
        InputCmd::Text(t) => b.text(&t),
        InputCmd::Key(hid, down) => b.key(hid, down),
        InputCmd::KeyTap(mods, hid) => b.key_tap(mods, hid),
        InputCmd::ReleaseAll { buttons, keys } => {
            for btn in MouseButton::ALL {
                if buttons[btn.index()] {
                    b.button(btn, false);
                }
            }
            for hid in keys.iter() {
                b.key(hid, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Default)]
    struct Rec(Mutex<Vec<String>>);
    impl Rec {
        fn push(&self, s: String) {
            self.0.lock().unwrap().push(s);
        }
        fn get(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }
    impl InputBackend for Rec {
        fn move_rel(&self, dx: i32, dy: i32) {
            self.push(format!("move {dx} {dy}"));
        }
        fn button(&self, b: MouseButton, down: bool) {
            self.push(format!("button {b:?} {down}"));
        }
        fn click(&self, b: MouseButton) {
            self.push(format!("click {b:?}"));
        }
        fn scroll(&self, dx: i32, dy: i32) {
            self.push(format!("scroll {dx} {dy}"));
        }
        fn text(&self, text: &str) {
            if text == "panic" {
                panic!("test panic");
            }
            std::thread::sleep(Duration::from_millis(20));
            self.push(format!("text {text}"));
        }
        fn key(&self, hid: u8, down: bool) {
            self.push(format!("key {hid:#x} {down}"));
        }
        fn key_tap(&self, mods: u8, hid: u8) {
            self.push(format!("tap {mods} {hid:#x}"));
        }
    }

    fn wait(rec: &Rec, n: usize) -> Vec<String> {
        for _ in 0..300 {
            if rec.get().len() >= n {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        rec.get()
    }

    #[test]
    fn keyset() {
        let mut k = KeySet::default();
        assert!(k.is_empty());
        k.set(0xE2, true);
        k.set(0x04, true);
        k.set(0x04, false);
        k.set(0xFF, true);
        assert_eq!(k.iter().collect::<Vec<_>>(), vec![0xE2, 0xFF]);
    }

    #[tokio::test]
    async fn order_merge_and_panic_safety() {
        let rec = Arc::new(Rec::default());
        let q = InputQueue::spawn(rec.clone());
        // ข้อความช้า (20 ms) ทำให้ move ที่ตามมาค้างในคิวแล้วถูกรวม
        assert!(q.send(InputCmd::Click(MouseButton::Left)).await);
        assert!(q.send(InputCmd::Text("ab".into())).await);
        for _ in 0..5 {
            assert!(q.send(InputCmd::Move(1, 2)).await);
        }
        assert!(q.send(InputCmd::Text("panic".into())).await);
        assert!(q.send(InputCmd::KeyTap(1, 0x06)).await);
        let mut keys = KeySet::default();
        keys.set(0xE2, true);
        q.send_from_sync(InputCmd::ReleaseAll {
            buttons: [false, true, false],
            keys,
        });
        let got = wait(&rec, 6);
        assert_eq!(
            got,
            vec![
                "click Left",
                "text ab",
                "move 5 10",
                "tap 1 0x6",
                "button Right false",
                "key 0xe2 false",
            ]
        );
    }

    #[tokio::test]
    async fn full_queue_applies_backpressure() {
        let rec = Arc::new(Rec::default());
        let q = InputQueue::spawn(rec.clone());
        // ข้อความละ 20 ms × (ความจุ + 10) → ผู้ส่งต้องรอ ไม่ใช่สะสม
        let started = std::time::Instant::now();
        for i in 0..INPUT_QUEUE_CAPACITY + 10 {
            assert!(q.send(InputCmd::Text(format!("{i}"))).await);
        }
        assert!(started.elapsed() >= Duration::from_millis(150));
        // เต็มอยู่ → release จาก Drop ยังไม่หาย (ผ่าน thread ชั่วคราว)
        q.send_from_sync(InputCmd::Key(0xE0, false));
        let got = wait(&rec, INPUT_QUEUE_CAPACITY + 11);
        assert_eq!(got.last().map(String::as_str), Some("key 0xe0 false"));
    }
}
