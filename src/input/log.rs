//! backend ที่แค่ log — ใช้บน non-Windows, `--dry-run` และตอน debug
//!
//! การขยับเมาส์และ scroll ถูกรวมแล้ว log สรุปไม่เกินวินาทีละครั้ง (ห้าม log รัวๆ ใน hot path)
//! ข้อความที่พิมพ์ log แค่ความยาว (อาจเป็นรหัสผ่าน — ห้าม log เนื้อหา)

use super::{InputBackend, MouseButton};
use crate::keys;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SUMMARY_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Pending {
    since: Option<Instant>,
    moves: u32,
    dx: i64,
    dy: i64,
    scrolls: u32,
    sx: i64,
    sy: i64,
}

/// backend ที่พิมพ์ event ออก stderr
#[derive(Default)]
pub struct LogBackend {
    pending: Mutex<Pending>,
}

impl LogBackend {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn flush_moves(p: &mut Pending) {
        if p.moves > 0 {
            eprintln!("[input] move x{} total=({}, {})", p.moves, p.dx, p.dy);
        }
        if p.scrolls > 0 {
            eprintln!("[input] scroll x{} total=({}, {})", p.scrolls, p.sx, p.sy);
        }
        *p = Pending::default();
    }

    fn accumulate(&self, f: impl FnOnce(&mut Pending)) {
        let mut p = self.lock();
        let now = Instant::now();
        let since = *p.since.get_or_insert(now);
        f(&mut p);
        if now.duration_since(since) >= SUMMARY_INTERVAL {
            Self::flush_moves(&mut p);
        }
    }

    fn event(&self, text: std::fmt::Arguments<'_>) {
        let mut p = self.lock();
        Self::flush_moves(&mut p);
        eprintln!("[input] {text}");
    }
}

impl InputBackend for LogBackend {
    fn move_rel(&self, dx: i32, dy: i32) {
        self.accumulate(|p| {
            p.moves = p.moves.saturating_add(1);
            p.dx = p.dx.saturating_add(i64::from(dx));
            p.dy = p.dy.saturating_add(i64::from(dy));
        });
    }

    fn button(&self, b: MouseButton, down: bool) {
        self.event(format_args!(
            "button {b:?} {}",
            if down { "down" } else { "up" }
        ));
    }

    fn click(&self, b: MouseButton) {
        self.event(format_args!("click {b:?}"));
    }

    fn scroll(&self, dx: i32, dy: i32) {
        self.accumulate(|p| {
            p.scrolls = p.scrolls.saturating_add(1);
            p.sx = p.sx.saturating_add(i64::from(dx));
            p.sy = p.sy.saturating_add(i64::from(dy));
        });
    }

    fn text(&self, text: &str) {
        self.event(format_args!("text ({} chars)", text.chars().count()));
    }

    fn key(&self, hid: u8, down: bool) {
        self.event(format_args!(
            "key {} {}",
            keys::name(hid).unwrap_or("?"),
            if down { "down" } else { "up" }
        ));
    }

    fn key_tap(&self, mods: u8, hid: u8) {
        self.event(format_args!(
            "key tap mods={mods:#06b} {}",
            keys::name(hid).unwrap_or("?")
        ));
    }
}
