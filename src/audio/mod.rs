//! เสียงจาก PC → มือถือ
//!
//! ```text
//!  AudioSource (WASAPI loopback / ปลอมในเทสต์)  ── thread ของตัวเอง เฉพาะตอนมีผู้ฟัง
//!        │ stereo i16 ที่ sample rate เดิมของอุปกรณ์
//!        ▼
//!  HubSink → Framer (20 ms) → broadcast (ความจุ ~10 frame)  ──►  /audio session ต่อมือถือแต่ละเครื่อง
//! ```
//!
//! - ไม่มีผู้ฟัง → thread capture จบหลังช่วง grace (2 วินาที) → ไม่กิน CPU เลย
//! - ไม่มีเสียงเล่น (loopback ไม่ส่ง packet / flag SILENT) → ไม่ส่ง frame เงียบ
//! - capture error → retry แบบ backoff 0.5 → 5 วินาที, panic → จับไว้แล้วเริ่มใหม่แบบ backoff
//! - client ตามไม่ทัน → broadcast `Lagged` → session ข้าม frame เก่า (server ไม่สะสม buffer)

pub mod convert;
pub mod frame;
#[cfg(windows)]
pub mod wasapi_source;

use crate::config::{
    AUDIO_BACKOFF_MAX, AUDIO_BACKOFF_MIN, AUDIO_BROADCAST_FRAMES, AUDIO_FRAME_MS, AUDIO_IDLE_GRACE,
};
use bytes::Bytes;
use frame::Framer;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// ปลายทางของ [`AudioSource`]
pub trait AudioSink {
    /// แจ้ง sample rate (เรียกก่อน `samples` และทุกครั้งที่ format เปลี่ยน)
    fn format(&mut self, sample_rate: u32);
    /// sample stereo interleaved (L R L R …)
    fn samples(&mut self, stereo: &[i16]);
    /// เสียงขาดช่วง (ไม่มีเสียงเล่น / discontinuity) — ทิ้งเศษ frame ที่ค้าง
    fn gap(&mut self);
}

/// ตัวควบคุมที่ source ต้องเช็กเป็นระยะ (ทุก ~10–50 ms)
pub struct CaptureCtl<'a> {
    stop: &'a dyn Fn() -> bool,
}

impl<'a> CaptureCtl<'a> {
    pub fn new(stop: &'a dyn Fn() -> bool) -> Self {
        Self { stop }
    }

    /// `true` = หยุด capture แล้ว return `Ok(())`
    pub fn should_stop(&self) -> bool {
        (self.stop)()
    }
}

/// แหล่งเสียง — เพิ่ม macOS/Linux ได้โดย implement trait นี้
pub trait AudioSource: Send + Sync + 'static {
    /// จับเสียงจนกว่า `ctl.should_stop()` (คืน `Ok`) หรือเจอ error (คืน `Err` → hub ลองใหม่แบบ backoff)
    ///
    /// คืน `Ok` ก่อนถูกสั่งหยุดได้ (เช่นอุปกรณ์เสียงเปลี่ยน) → hub เริ่มใหม่ทันที
    fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String>;
}

/// แหล่งเสียงที่ใช้งานจริงบน OS นี้
pub fn default_source() -> Arc<dyn AudioSource> {
    #[cfg(windows)]
    {
        Arc::new(wasapi_source::WasapiLoopback)
    }
    #[cfg(not(windows))]
    {
        Arc::new(Unsupported)
    }
}

/// OS ที่ยังไม่รองรับ
pub struct Unsupported;

impl AudioSource for Unsupported {
    fn capture(&self, _: &CaptureCtl, _: &mut dyn AudioSink) -> Result<(), String> {
        Err("audio capture is not supported on this OS".into())
    }
}

/// ข้อความที่กระจายไปยังทุก session
#[derive(Debug, Clone)]
pub enum Packet {
    /// text JSON `{"type":"format",…}`
    Format(Arc<str>),
    /// binary `[seq:u32][pcm]`
    Frame(Bytes),
}

/// JSON ของข้อความ format
pub fn format_json(sample_rate: u32) -> String {
    serde_json::json!({
        "type": "format",
        "sample_rate": sample_rate,
        "channels": 2,
        "codec": "s16le",
        "frame_ms": AUDIO_FRAME_MS,
    })
    .to_string()
}

struct Inner {
    source: Arc<dyn AudioSource>,
    tx: broadcast::Sender<Packet>,
    format: Mutex<Option<Arc<str>>>,
    listeners: AtomicUsize,
    idle_since: Mutex<Option<Instant>>,
    running: AtomicBool,
    capturing: AtomicBool,
    shutdown: AtomicBool,
    captures: AtomicU64,
    grace: Duration,
}

impl Inner {
    fn should_stop(&self) -> bool {
        if self.shutdown.load(Ordering::Acquire) {
            return true;
        }
        if self.listeners.load(Ordering::Acquire) > 0 {
            return false;
        }
        self.idle_since
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none_or(|t| t.elapsed() >= self.grace)
    }
}

/// ตัวกระจายเสียง — clone ได้ (ใช้ร่วมกันระหว่าง server กับ main)
#[derive(Clone)]
pub struct AudioHub {
    inner: Arc<Inner>,
}

impl AudioHub {
    pub fn new(source: Arc<dyn AudioSource>) -> Self {
        Self::with_grace(source, AUDIO_IDLE_GRACE)
    }

    /// `grace` = เวลาที่ capture ยังทำงานต่อหลังผู้ฟังคนสุดท้ายออก
    pub fn with_grace(source: Arc<dyn AudioSource>, grace: Duration) -> Self {
        let (tx, _) = broadcast::channel(AUDIO_BROADCAST_FRAMES);
        Self {
            inner: Arc::new(Inner {
                source,
                tx,
                format: Mutex::new(None),
                listeners: AtomicUsize::new(0),
                idle_since: Mutex::new(None),
                running: AtomicBool::new(false),
                capturing: AtomicBool::new(false),
                shutdown: AtomicBool::new(false),
                captures: AtomicU64::new(0),
                grace,
            }),
        }
    }

    /// เริ่มฟัง (เริ่ม capture ถ้ายังไม่ทำงาน) — เลิกฟังเมื่อ drop [`Listener`]
    pub fn listen(&self) -> Listener {
        // subscribe ก่อนนับ เพื่อไม่พลาด format ของ capture ที่เพิ่งเริ่ม
        let rx = self.inner.tx.subscribe();
        self.inner.listeners.fetch_add(1, Ordering::AcqRel);
        *self
            .inner
            .idle_since
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.ensure_thread();
        Listener {
            rx,
            inner: Arc::clone(&self.inner),
        }
    }

    fn ensure_thread(&self) {
        if self.inner.shutdown.load(Ordering::Acquire) {
            return;
        }
        if self
            .inner
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("qt-audio".into())
            .spawn(move || supervise(&inner));
        if let Err(e) = spawned {
            eprintln!("[audio] cannot start capture thread: {e}");
            self.inner.running.store(false, Ordering::Release);
        }
    }

    /// format ล่าสุด (ส่งให้ผู้ฟังที่เพิ่งต่อเข้ามา / ตามไม่ทัน)
    pub fn current_format(&self) -> Option<Arc<str>> {
        self.inner
            .format
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// thread capture กำลังทำงานอยู่ไหม
    pub fn is_running(&self) -> bool {
        self.inner.running.load(Ordering::Acquire)
    }

    /// source กำลัง capture อยู่ไหม
    pub fn is_capturing(&self) -> bool {
        self.inner.capturing.load(Ordering::Acquire)
    }

    /// จำนวนครั้งที่เริ่ม capture (ใช้ในเทสต์)
    pub fn capture_count(&self) -> u64 {
        self.inner.captures.load(Ordering::Acquire)
    }

    pub fn listener_count(&self) -> usize {
        self.inner.listeners.load(Ordering::Acquire)
    }

    /// หยุด capture ถาวร (ตอนออกจากโปรแกรม) รอ thread จบไม่เกิน `wait`
    pub fn shutdown(&self, wait: Duration) {
        self.inner.shutdown.store(true, Ordering::Release);
        let started = Instant::now();
        while self.is_running() && started.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// ผู้ฟังหนึ่งคน
pub struct Listener {
    pub rx: broadcast::Receiver<Packet>,
    inner: Arc<Inner>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        if self.inner.listeners.fetch_sub(1, Ordering::AcqRel) == 1 {
            *self
                .inner
                .idle_since
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
    }
}

/// รับเสียงจาก source → ตัด frame → broadcast
struct HubSink<'a> {
    inner: &'a Inner,
    framer: Option<Framer>,
    rate: u32,
}

impl AudioSink for HubSink<'_> {
    fn format(&mut self, sample_rate: u32) {
        if self.framer.is_none() || sample_rate != self.rate {
            self.framer = Some(Framer::new(sample_rate));
            self.rate = sample_rate;
        }
        let json: Arc<str> = format_json(sample_rate).into();
        let mut cur = self.inner.format.lock().unwrap_or_else(|e| e.into_inner());
        if cur.as_deref() != Some(&*json) {
            *cur = Some(Arc::clone(&json));
            drop(cur);
            let _ = self.inner.tx.send(Packet::Format(json));
        }
    }

    fn samples(&mut self, stereo: &[i16]) {
        let Some(framer) = &mut self.framer else {
            return;
        };
        let tx = &self.inner.tx;
        framer.push(stereo, |b| {
            // ไม่มีผู้รับ → error (ไม่เป็นไร)
            let _ = tx.send(Packet::Frame(b));
        });
    }

    fn gap(&mut self) {
        if let Some(f) = &mut self.framer {
            f.reset();
        }
    }
}

/// หลับแบบตื่นได้เมื่อถูกสั่งหยุด
fn sleep_unless_stopped(inner: &Inner, d: Duration) {
    let started = Instant::now();
    while started.elapsed() < d && !inner.should_stop() {
        std::thread::sleep(Duration::from_millis(50).min(d));
    }
}

/// thread หลักของ audio: เริ่ม capture, จับ error/panic, retry แบบ backoff, จบเมื่อไม่มีผู้ฟัง
fn supervise(inner: &Inner) {
    let mut backoff = AUDIO_BACKOFF_MIN;
    loop {
        if inner.should_stop() {
            inner.running.store(false, Ordering::Release);
            // ผู้ฟังใหม่อาจมาถึงระหว่างที่เราตัดสินใจจบ — รับช่วงต่อเองถ้ายังไม่มีใคร start
            if !inner.shutdown.load(Ordering::Acquire)
                && inner.listeners.load(Ordering::Acquire) > 0
                && inner
                    .running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                continue;
            }
            return;
        }
        if inner.listeners.load(Ordering::Acquire) == 0 {
            // อยู่ในช่วง grace แต่ capture ไม่ได้ทำงาน (เช่นหลัง error) → รอเฉยๆ
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        inner.captures.fetch_add(1, Ordering::AcqRel);
        inner.capturing.store(true, Ordering::Release);
        let started = Instant::now();
        let stop = || inner.should_stop();
        let ctl = CaptureCtl::new(&stop);
        let mut sink = HubSink {
            inner,
            framer: None,
            rate: 0,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inner.source.capture(&ctl, &mut sink)
        }));
        inner.capturing.store(false, Ordering::Release);
        match result {
            Ok(Ok(())) => {
                backoff = AUDIO_BACKOFF_MIN;
                // กัน source ที่คืน Ok ทันทีซ้ำๆ วนกิน CPU
                if started.elapsed() < Duration::from_millis(100) {
                    sleep_unless_stopped(inner, Duration::from_millis(100));
                }
            }
            Ok(Err(e)) => {
                eprintln!("[audio] capture error: {e} (retry in {backoff:?})");
                sleep_unless_stopped(inner, backoff);
                backoff = (backoff * 2).min(AUDIO_BACKOFF_MAX);
            }
            Err(_) => {
                eprintln!("[audio] capture thread panicked (retry in {backoff:?})");
                sleep_unless_stopped(inner, backoff);
                backoff = (backoff * 2).min(AUDIO_BACKOFF_MAX);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// source ที่ส่งเสียง 20 ms ทุก 20 ms จนกว่าจะถูกสั่งหยุด
    struct Tone;
    impl AudioSource for Tone {
        fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String> {
            sink.format(48_000);
            while !ctl.should_stop() {
                sink.samples(&[100i16; 960 * 2]);
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(())
        }
    }

    /// เล่น 3 frame → เงียบ (ไม่มี packet + gap) 300 ms → เล่นอีก 3 frame
    struct Bursty;
    impl AudioSource for Bursty {
        fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String> {
            sink.format(48_000);
            sink.samples(&[1i16; 960 * 2 * 3 + 100]); // + เศษที่ต้องถูกทิ้งตอน gap
            sink.gap();
            std::thread::sleep(Duration::from_millis(300));
            sink.samples(&[2i16; 960 * 2 * 3]);
            while !ctl.should_stop() {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        }
    }

    fn recv_timeout(l: &mut Listener, d: Duration) -> Option<Packet> {
        let started = Instant::now();
        while started.elapsed() < d {
            match l.rx.try_recv() {
                Ok(p) => return Some(p),
                Err(broadcast::error::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(_) => return None,
            }
        }
        None
    }

    #[test]
    fn silence_sends_no_frames() {
        let hub = AudioHub::with_grace(Arc::new(Bursty), Duration::from_millis(50));
        let mut l = hub.listen();
        assert!(matches!(
            recv_timeout(&mut l, Duration::from_secs(2)),
            Some(Packet::Format(_))
        ));
        let mut frames = Vec::new();
        for _ in 0..3 {
            match recv_timeout(&mut l, Duration::from_secs(1)) {
                Some(Packet::Frame(b)) => frames.push(b),
                other => panic!("expected frame, got {other:?}"),
            }
        }
        // ช่วงเงียบ: ไม่มี frame (ไม่ส่ง frame เงียบ และไม่ส่งเศษที่ไม่เต็ม)
        assert!(recv_timeout(&mut l, Duration::from_millis(200)).is_none());
        for _ in 0..3 {
            match recv_timeout(&mut l, Duration::from_secs(1)) {
                Some(Packet::Frame(b)) => frames.push(b),
                other => panic!("expected frame, got {other:?}"),
            }
        }
        // frame หลังเงียบเป็นข้อมูลใหม่ล้วน (เศษเก่าถูกทิ้ง) และ seq นับต่อ
        assert_eq!(i16::from_le_bytes([frames[3][4], frames[3][5]]), 2);
        let seqs: Vec<u32> = frames
            .iter()
            .map(|b| u32::from_le_bytes(b[..4].try_into().unwrap()))
            .collect();
        assert_eq!(seqs, [0, 1, 2, 3, 4, 5]);
        assert!(recv_timeout(&mut l, Duration::from_millis(100)).is_none());
        drop(l);
        hub.shutdown(Duration::from_secs(1));
    }

    /// panic ครั้งแรก, error ครั้งที่สอง, แล้วใช้งานได้
    struct Flaky(AtomicUsize);
    impl AudioSource for Flaky {
        fn capture(&self, ctl: &CaptureCtl, sink: &mut dyn AudioSink) -> Result<(), String> {
            match self.0.fetch_add(1, Ordering::SeqCst) {
                0 => panic!("boom (test)"),
                1 => Err("device invalidated (test)".into()),
                _ => Tone.capture(ctl, sink),
            }
        }
    }

    #[test]
    fn restarts_after_panic_and_error_with_backoff() {
        let hub = AudioHub::with_grace(Arc::new(Flaky(AtomicUsize::new(0))), Duration::ZERO);
        let started = Instant::now();
        let mut l = hub.listen();
        assert!(matches!(
            recv_timeout(&mut l, Duration::from_secs(5)),
            Some(Packet::Format(_))
        ));
        // backoff 0.5 s (หลัง panic) + 1 s (หลัง error)
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(1400), "{waited:?}");
        assert!(waited < Duration::from_secs(4), "{waited:?}");
        assert_eq!(hub.capture_count(), 3);
        assert!(matches!(
            recv_timeout(&mut l, Duration::from_secs(1)),
            Some(Packet::Frame(_))
        ));
        drop(l);
        hub.shutdown(Duration::from_secs(1));
        assert!(!hub.is_running());
    }

    #[test]
    fn format_json_shape() {
        let v: serde_json::Value = serde_json::from_str(&format_json(44_100)).unwrap();
        assert_eq!(v["type"], "format");
        assert_eq!(v["sample_rate"], 44_100);
        assert_eq!(v["channels"], 2);
        assert_eq!(v["codec"], "s16le");
        assert_eq!(v["frame_ms"], 20);
    }

    #[test]
    fn lagging_receiver_skips_old_frames() {
        let hub = AudioHub::with_grace(Arc::new(Tone), Duration::from_millis(100));
        let mut l = hub.listen();
        // ไม่อ่านเลย 600 ms (~30 frame) — channel เก็บแค่ตามความจุ ที่เหลือถูกข้าม (Lagged)
        std::thread::sleep(Duration::from_millis(600));
        let mut lagged = false;
        let mut got_frame = false;
        for _ in 0..AUDIO_BROADCAST_FRAMES + 2 {
            match l.rx.try_recv() {
                Err(broadcast::error::TryRecvError::Lagged(n)) => {
                    assert!(n > 0);
                    lagged = true;
                }
                Ok(Packet::Frame(_)) => got_frame = true,
                _ => {}
            }
        }
        assert!(lagged, "ต้องได้ Lagged แทนการสะสม");
        assert!(got_frame, "หลัง Lagged ยังรับ frame ใหม่ได้");
        drop(l);
        hub.shutdown(Duration::from_secs(1));
        assert!(!hub.is_running());
    }
}
