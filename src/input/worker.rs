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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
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

    pub fn contains(&self, hid: u8) -> bool {
        self.0[usize::from(hid / 64)] & (1u64 << (hid % 64)) != 0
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
    /// (worker ปล่อยเฉพาะปุ่มที่ยังกดอยู่จริง)
    ReleaseAll {
        buttons: [bool; 3],
        keys: KeySet,
    },
}

enum Item {
    /// คำสั่งพร้อม epoch ตอนส่ง — epoch เก่ากว่าปัจจุบัน = ถูกยกเลิก (ทิ้ง ยกเว้นคำสั่งปล่อยปุ่ม)
    Cmd(u64, InputCmd),
    /// ปล่อยทุกปุ่มที่กดอยู่ (ทุก connection) แล้วตอบ ack
    ReleaseEverything(Option<std::sync::mpsc::SyncSender<()>>),
}

/// ฝั่งส่งของคิว — clone ได้ (ทุก connection ใช้ worker เดียวกัน)
#[derive(Clone)]
pub struct InputQueue {
    tx: mpsc::Sender<Item>,
    epoch: Arc<AtomicU64>,
}

impl InputQueue {
    /// เริ่ม worker thread สำหรับ `backend`
    pub fn spawn(backend: Arc<dyn InputBackend>) -> Self {
        let (tx, rx) = mpsc::channel(INPUT_QUEUE_CAPACITY);
        let epoch = Arc::new(AtomicU64::new(0));
        let worker_epoch = Arc::clone(&epoch);
        let spawned = std::thread::Builder::new()
            .name("qt-input".into())
            .spawn(move || run(rx, backend, worker_epoch));
        if let Err(e) = spawned {
            // ผู้ส่งจะได้ error (คำสั่งถูกทิ้ง) — โปรแกรมไม่ล้ม
            eprintln!("[input] cannot start input worker: {e}");
        }
        Self { tx, epoch }
    }

    fn item(&self, cmd: InputCmd) -> Item {
        Item::Cmd(self.epoch.load(Ordering::Acquire), cmd)
    }

    /// ส่งเข้าคิว รอถ้าคิวเต็ม — `false` ถ้า worker หยุดไปแล้ว
    pub async fn send(&self, cmd: InputCmd) -> bool {
        self.tx.send(self.item(cmd)).await.is_ok()
    }

    /// ส่งจากที่ที่ `await` ไม่ได้ (เช่น `Drop`): ลองใส่คิวทันที เต็ม → ให้ thread ชั่วคราวรอใส่แทน
    /// (คำสั่งปล่อยปุ่มต้องไม่หาย และต้องต่อท้ายคำสั่งเดิมของ connection)
    pub fn send_from_sync(&self, cmd: InputCmd) {
        self.try_or_thread(self.item(cmd));
    }

    fn try_or_thread(&self, item: Item) {
        match self.tx.try_send(item) {
            Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => {}
            Err(mpsc::error::TrySendError::Full(item)) => {
                let tx = self.tx.clone();
                let spawned = std::thread::Builder::new()
                    .name("qt-input-release".into())
                    .spawn(move || {
                        let _ = tx.blocking_send(item);
                    });
                if let Err(e) = spawned {
                    eprintln!("[input] cannot queue key release: {e}");
                }
            }
        }
    }

    /// ยกเลิกทุกคำสั่งที่ยังค้างในคิว (ของทุก connection) แล้วปล่อยทุกปุ่ม/คีย์ที่กดอยู่บน PC
    /// — ใช้ตอน "หยุดรับคำสั่งชั่วคราว" และก่อนออกจากโปรแกรม (ไม่รอผล)
    pub fn release_everything(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.try_or_thread(Item::ReleaseEverything(None));
    }

    /// เหมือน [`release_everything`](Self::release_everything) แต่รอจน worker ปล่อยเสร็จ (สูงสุด `timeout`)
    /// — เรียกจาก thread ที่ไม่ได้อยู่ใน tokio runtime เท่านั้น (เช่น main thread ตอน shutdown)
    pub fn release_everything_blocking(&self, timeout: Duration) -> bool {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        self.try_or_thread(Item::ReleaseEverything(Some(ack_tx)));
        ack_rx.recv_timeout(timeout).is_ok()
    }
}

/// ปุ่มที่กดอยู่บน PC จริงตอนนี้ (นับจากคำสั่งที่ worker ทำไปแล้ว ของทุก connection)
#[derive(Default)]
struct Pressed {
    buttons: [bool; 3],
    keys: KeySet,
}

fn run(mut rx: mpsc::Receiver<Item>, backend: Arc<dyn InputBackend>, epoch: Arc<AtomicU64>) {
    let mut pending: Option<Item> = None;
    let mut pressed = Pressed::default();
    loop {
        let item = match pending.take() {
            Some(c) => c,
            None => match rx.blocking_recv() {
                Some(c) => c,
                None => return,
            },
        };
        let cmd = match item {
            Item::ReleaseEverything(ack) => {
                let all = std::mem::take(&mut pressed);
                let cmd = InputCmd::ReleaseAll {
                    buttons: all.buttons,
                    keys: all.keys,
                };
                guarded(&*backend, cmd);
                if let Some(ack) = ack {
                    let _ = ack.try_send(());
                }
                continue;
            }
            Item::Cmd(e, cmd) => {
                let stale = e < epoch.load(Ordering::Acquire);
                match cmd {
                    // คำสั่งปล่อยปุ่มทำเสมอ (แต่เฉพาะปุ่มที่ยังกดอยู่จริง)
                    InputCmd::ReleaseAll { buttons, keys } => {
                        let mut b = [false; 3];
                        for (i, held) in buttons.iter().enumerate() {
                            b[i] = *held && pressed.buttons[i];
                            if b[i] {
                                pressed.buttons[i] = false;
                            }
                        }
                        let mut k = KeySet::default();
                        for hid in keys.iter() {
                            if pressed.keys.contains(hid) {
                                k.set(hid, true);
                                pressed.keys.set(hid, false);
                            }
                        }
                        InputCmd::ReleaseAll {
                            buttons: b,
                            keys: k,
                        }
                    }
                    _ if stale => continue,
                    InputCmd::Move(mut dx, mut dy) => {
                        // รวม Move ที่ต่อกันอยู่ในคิว (epoch เดียวกัน)
                        loop {
                            match rx.try_recv() {
                                Ok(Item::Cmd(e2, InputCmd::Move(a, b))) if e2 == e => {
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
                }
            }
        };
        match &cmd {
            InputCmd::Button(b, down) => pressed.buttons[b.index()] = *down,
            InputCmd::Key(hid, down) => pressed.keys.set(*hid, *down),
            _ => {}
        }
        guarded(&*backend, cmd);
    }
}

fn guarded(backend: &dyn InputBackend, cmd: InputCmd) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exec(backend, cmd)));
    if result.is_err() {
        eprintln!("[input] backend panicked — continuing");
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
        assert!(q.send(InputCmd::Button(MouseButton::Right, true)).await);
        assert!(q.send(InputCmd::Key(0xE2, true)).await);
        q.send_from_sync(InputCmd::ReleaseAll {
            buttons: [true, true, false],
            keys,
        });
        let got = wait(&rec, 8);
        assert_eq!(
            got,
            vec![
                "click Left",
                "text ab",
                "move 5 10",
                "tap 1 0x6",
                "button Right true",
                "key 0xe2 true",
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

    #[tokio::test(flavor = "multi_thread")]
    async fn release_everything_drops_queue_and_releases_held() {
        let rec = Arc::new(Rec::default());
        let q = InputQueue::spawn(rec.clone());
        assert!(q.send(InputCmd::Key(0xE0, true)).await);
        assert!(q.send(InputCmd::Button(MouseButton::Left, true)).await);
        for i in 0..20 {
            assert!(q.send(InputCmd::Text(format!("t{i}"))).await);
        }
        let q2 = q.clone();
        let ok = tokio::task::spawn_blocking(move || {
            q2.release_everything_blocking(Duration::from_millis(500))
        })
        .await
        .unwrap();
        assert!(ok, "ต้องได้ ack ภายใน 500 ms แม้คิวมีข้อความค้าง");
        let got = rec.get();
        assert!(got.len() < 10, "ข้อความที่ค้างต้องถูกทิ้ง: {got:?}");
        assert!(got.ends_with(&["button Left false".into(), "key 0xe0 false".into()]));
        // คำสั่งหลังจากนั้นทำงานตามปกติ, ReleaseAll ของ connection ไม่ปล่อยซ้ำ
        let mut keys = KeySet::default();
        keys.set(0xE0, true);
        q.send_from_sync(InputCmd::ReleaseAll {
            buttons: [true, false, false],
            keys,
        });
        assert!(q.send(InputCmd::Click(MouseButton::Right)).await);
        let n = got.len();
        let after = wait(&rec, n + 1);
        assert_eq!(&after[n..], &["click Right".to_string()]);
    }
}
