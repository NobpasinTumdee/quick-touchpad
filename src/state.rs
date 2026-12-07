//! `AppState` — สถานะกลางที่ GUI และ server ใช้ร่วมกัน
//!
//! - GUI ไม่รู้จัก axum/tokio, server ไม่รู้จัก egui: คุยกันผ่าน struct นี้เท่านั้น
//! - server แจ้ง GUI ผ่าน callback `repaint` (GUI ตั้งเป็น `ctx.request_repaint()`)
//! - การลบอุปกรณ์แจ้ง WebSocket session ผ่าน `tokio::sync::watch` (ใช้ได้โดยไม่ต้องมี runtime)
//! - ทุก method ไม่ panic, Mutex poisoning → `into_inner`
//! - callback `repaint` ถูกเรียก *หลัง* ปล่อย lock เสมอ (เรียก [`AppState::snapshot`] ใน callback ได้)
//! - ทุกการเปลี่ยนแปลงผ่าน `notify()` ซึ่งเพิ่ม `version` (long-poll ของ `/local/state` รอค่านี้)

use crate::config::{APP_VERSION, AUDIO_MAX_LISTENERS, LAST_SEEN_WRITE_INTERVAL_SECS, MAX_DEVICES};
use crate::i18n;
use crate::netinfo::{self, NetAddr};
use crate::pairing::{self, Pairing, PinResult};
use crate::store::{self, Data, Device, Loaded, Settings};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

pub use crate::control::{DeviceView, IpView, Notice, ServerStatus, Snapshot};

/// ผลของ `POST /api/pair`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairOutcome {
    Paired {
        token: String,
        device_id: String,
    },
    WrongPin {
        attempts_left: u32,
    },
    Locked,
    BadRequest,
    /// สุ่ม token ไม่ได้ (OS RNG เสีย)
    Internal,
}

type RepaintFn = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    data: Data,
    pairing: Pairing,
    /// device id → จำนวน connection ที่เปิดอยู่
    online: HashMap<String, usize>,
    /// device id → จำนวน audio connection ที่เปิดอยู่
    listening: HashMap<String, usize>,
    status: ServerStatus,
    notice: Option<Notice>,
    /// รายการ IP ล่าสุด (อัปเดตเฉพาะตอนมีหน้าต่างเปิด)
    net: Vec<NetAddr>,
}

/// สถานะกลาง — ใช้ผ่าน `Arc<AppState>`
pub struct AppState {
    inner: Mutex<Inner>,
    data_path: Option<PathBuf>,
    pc_name: String,
    devices_rev: watch::Sender<u64>,
    /// เพิ่มทุกครั้งที่ state เปลี่ยน
    version: watch::Sender<u64>,
    /// มีหน้าต่าง (โปรเซส Window) เปิดอยู่ไหม — ตัวอัปเดตรายการ IP ทำงานเฉพาะตอน `true`
    window_open: watch::Sender<bool>,
    /// กำลังออกจากโปรแกรม — ทุก session ปิดด้วย 1001
    shutdown: watch::Sender<bool>,
    repaint: Mutex<Option<RepaintFn>>,
    ws_count: AtomicUsize,
    ws_limit: usize,
    audio_count: AtomicUsize,
    elevated: bool,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// ชื่อเครื่อง (COMPUTERNAME) สำหรับแสดงบนมือถือ
pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "PC".to_string())
}

impl AppState {
    /// `data_path = None` → ไม่บันทึกลงไฟล์ (ใช้ในเทสต์)
    pub fn new(loaded: Loaded, data_path: Option<PathBuf>, pc_name: String) -> Arc<Self> {
        Self::with_ws_limit(
            loaded,
            data_path,
            pc_name,
            crate::config::WS_MAX_CONNECTIONS,
        )
    }

    pub fn with_ws_limit(
        loaded: Loaded,
        data_path: Option<PathBuf>,
        pc_name: String,
        ws_limit: usize,
    ) -> Arc<Self> {
        let notice = loaded.backup.map(Notice::StoreReset);
        Arc::new(Self {
            inner: Mutex::new(Inner {
                data: loaded.data,
                pairing: Pairing::new(),
                online: HashMap::new(),
                listening: HashMap::new(),
                status: ServerStatus::Starting,
                notice,
                net: Vec::new(),
            }),
            data_path,
            pc_name,
            devices_rev: watch::channel(0).0,
            version: watch::channel(1).0,
            window_open: watch::channel(false).0,
            shutdown: watch::channel(false).0,
            repaint: Mutex::new(None),
            ws_count: AtomicUsize::new(0),
            ws_limit,
            audio_count: AtomicUsize::new(0),
            elevated: crate::elevation::is_elevated(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- notify ----------

    /// ตั้ง callback ที่จะถูกเรียกเมื่อ state เปลี่ยน (GUI: request_repaint)
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.repaint.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    fn notify(&self) {
        self.version.send_modify(|v| *v = v.wrapping_add(1));
        let f = self
            .repaint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(f) = f {
            f();
        }
    }

    fn bump_devices(&self) {
        self.devices_rev.send_modify(|v| *v = v.wrapping_add(1));
    }

    /// บันทึกไฟล์ (เรียกขณะถือ lock — ไฟล์เล็กมาก)
    fn persist(&self, inner: &mut Inner) {
        let Some(path) = &self.data_path else { return };
        match store::save(path, &inner.data) {
            Ok(()) => {
                if matches!(inner.notice, Some(Notice::SaveFailed(_))) {
                    inner.notice = None;
                }
            }
            Err(e) => {
                eprintln!("[store] save failed: {e}");
                inner.notice = Some(Notice::SaveFailed(e.to_string()));
            }
        }
    }

    // ---------- read ----------

    pub fn pc_name(&self) -> &str {
        &self.pc_name
    }

    pub fn port(&self) -> u16 {
        self.lock().data.port
    }

    pub fn allow_public_ips(&self) -> bool {
        self.lock().data.allow_public_ips
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.lock();
        let preferred = inner.data.preferred_ip.as_deref();
        let chosen = netinfo::choose(&inner.net, preferred).map(|a| a.ip);
        let count = |m: &HashMap<String, usize>, id: &str| m.get(id).copied().unwrap_or(0) > 0;
        Snapshot {
            version: *self.version.borrow(),
            app_version: APP_VERSION.to_string(),
            pc_name: self.pc_name.clone(),
            elevated: self.elevated,
            server_status: inner.status.clone(),
            port: inner.data.port,
            pin: inner.pairing.pin().to_string(),
            locked: inner.pairing.is_locked(),
            attempts_left: inner.pairing.attempts_left(),
            preferred_ip: inner.data.preferred_ip.clone(),
            ips: inner
                .net
                .iter()
                .map(|a| IpView {
                    ip: a.ip.to_string(),
                    label: a.adapter.clone(),
                    is_vpn: a.is_vpn(),
                    preferred: Some(a.ip) == chosen,
                })
                .collect(),
            devices: inner
                .data
                .devices
                .iter()
                .map(|d| DeviceView {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    paired_at: d.paired_at,
                    last_seen: d.last_seen,
                    online: count(&inner.online, &d.id),
                    listening_audio: count(&inner.listening, &d.id),
                })
                .collect(),
            settings: inner.data.settings,
            notice: inner.notice.clone(),
        }
    }

    /// version ปัจจุบัน (เพิ่มทุกครั้งที่ state เปลี่ยน)
    pub fn version(&self) -> u64 {
        *self.version.borrow()
    }

    /// รับแจ้งเมื่อ state เปลี่ยน (ใช้กับ long-poll / audio session)
    pub fn subscribe_version(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    pub fn preferred_ip(&self) -> Option<String> {
        self.lock().data.preferred_ip.clone()
    }

    // ---------- network list (เฉพาะตอนมีหน้าต่าง) ----------

    /// อัปเดตรายการ IP — ไม่เปลี่ยน → ไม่ notify
    pub fn set_net(&self, net: Vec<NetAddr>) {
        {
            let mut inner = self.lock();
            if inner.net == net {
                return;
            }
            inner.net = net;
        }
        self.notify();
    }

    pub fn set_window_open(&self, open: bool) {
        self.window_open
            .send_if_modified(|v| std::mem::replace(v, open) != open);
    }

    pub fn subscribe_window_open(&self) -> watch::Receiver<bool> {
        self.window_open.subscribe()
    }

    // ---------- shutdown ----------

    /// เริ่มออกจากโปรแกรม: ทุก WebSocket ปิดด้วย 1001
    pub fn begin_shutdown(&self) {
        self.shutdown.send_replace(true);
    }

    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown.subscribe()
    }

    pub fn is_elevated(&self) -> bool {
        self.elevated
    }

    pub fn settings(&self) -> Settings {
        self.lock().data.settings
    }

    /// แก้การตั้งค่า แล้วบันทึกลงไฟล์ (ไม่เปลี่ยน → ไม่เขียนไฟล์)
    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) {
        {
            let mut inner = self.lock();
            let before = inner.data.settings;
            f(&mut inner.data.settings);
            if inner.data.settings == before {
                return;
            }
            self.persist(&mut inner);
        }
        self.notify();
    }

    // ---------- server status ----------

    pub fn status(&self) -> ServerStatus {
        self.lock().status.clone()
    }

    pub fn set_status(&self, status: ServerStatus) {
        self.lock().status = status;
        self.notify();
    }

    pub fn set_notice(&self, notice: Notice) {
        self.lock().notice = Some(notice);
        self.notify();
    }

    pub fn dismiss_notice(&self) {
        self.lock().notice = None;
        self.notify();
    }

    // ---------- pairing ----------

    /// สร้าง PIN ใหม่ (ปุ่มบน PC) — ปลดล็อกด้วย
    pub fn regenerate_pin(&self) {
        self.lock().pairing.regenerate();
        self.notify();
    }

    /// จับคู่ด้วย PIN (ไม่มีการหน่วงเวลาในนี้ — ทำที่ HTTP handler)
    pub fn try_pair(&self, pin: &str, user_agent: &str) -> PairOutcome {
        let outcome = {
            let mut inner = self.lock();
            match inner.pairing.try_pin(pin) {
                PinResult::Malformed => PairOutcome::BadRequest,
                PinResult::Locked => PairOutcome::Locked,
                PinResult::Wrong { attempts_left } => PairOutcome::WrongPin { attempts_left },
                PinResult::Accepted => self.add_device(&mut inner, user_agent),
            }
        };
        if !matches!(outcome, PairOutcome::BadRequest) {
            self.notify();
        }
        outcome
    }

    fn add_device(&self, inner: &mut Inner, user_agent: &str) -> PairOutcome {
        let (Some(token), Some(device_id)) = (pairing::new_token(), pairing::new_device_id())
        else {
            return PairOutcome::Internal;
        };
        let base = pairing::base_name_from_user_agent(user_agent, i18n::t().default_device_name);
        let name =
            pairing::unique_device_name(base, inner.data.devices.iter().map(|d| d.name.as_str()));
        let now = unix_now();
        let mut evicted = false;
        while inner.data.devices.len() >= MAX_DEVICES {
            // เกินจำนวน → ลบตัวที่ไม่ได้ใช้นานที่สุด
            let oldest = inner
                .data
                .devices
                .iter()
                .enumerate()
                .min_by_key(|(_, d)| d.last_seen)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    inner.data.devices.remove(i);
                    evicted = true;
                }
                None => break,
            }
        }
        inner.data.devices.push(Device {
            id: device_id.clone(),
            name,
            token: token.clone(),
            paired_at: now,
            last_seen: now,
        });
        self.persist(inner);
        if evicted {
            self.bump_devices();
        }
        PairOutcome::Paired { token, device_id }
    }

    /// หา device id จาก token (เทียบแบบ constant-time กับทุกอุปกรณ์ ไม่หยุดกลางทาง)
    pub fn device_by_token(&self, token: &str) -> Option<String> {
        let inner = self.lock();
        let mut found = None;
        for d in &inner.data.devices {
            if pairing::ct_eq(d.token.as_bytes(), token.as_bytes()) && found.is_none() {
                found = Some(d.id.clone());
            }
        }
        found
    }

    pub fn device_exists(&self, id: &str) -> bool {
        self.lock().data.devices.iter().any(|d| d.id == id)
    }

    /// อัปเดต last_seen (เขียนไฟล์เฉพาะเมื่อค่าเดิมเก่ากว่า `LAST_SEEN_WRITE_INTERVAL_SECS`)
    pub fn touch_last_seen(&self, id: &str) {
        {
            let mut inner = self.lock();
            let now = unix_now();
            let Some(d) = inner.data.devices.iter_mut().find(|d| d.id == id) else {
                return;
            };
            let stale = now.saturating_sub(d.last_seen) >= LAST_SEEN_WRITE_INTERVAL_SECS;
            d.last_seen = now;
            if stale {
                self.persist(&mut inner);
            }
        }
        self.notify();
    }

    /// ลบอุปกรณ์ — connection ของอุปกรณ์นั้นจะถูกปิดด้วย 4001 ทันที
    pub fn remove_device(&self, id: &str) {
        {
            let mut inner = self.lock();
            let before = inner.data.devices.len();
            inner.data.devices.retain(|d| d.id != id);
            if inner.data.devices.len() == before {
                return;
            }
            self.persist(&mut inner);
        }
        self.bump_devices();
        self.notify();
    }

    /// รับแจ้งเมื่อรายการอุปกรณ์ถูกลบ
    pub fn subscribe_devices(&self) -> watch::Receiver<u64> {
        self.devices_rev.subscribe()
    }

    pub fn set_preferred_ip(&self, ip: Option<String>) {
        {
            let mut inner = self.lock();
            if inner.data.preferred_ip == ip {
                return;
            }
            inner.data.preferred_ip = ip;
            self.persist(&mut inner);
        }
        self.notify();
    }

    // ---------- connections ----------

    /// จองช่อง WebSocket (สูงสุด `ws_limit`) — คืน `None` ถ้าเต็ม
    pub fn try_acquire_ws(self: &Arc<Self>) -> Option<WsSlot> {
        let ok = self
            .ws_count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < self.ws_limit).then_some(n + 1)
            })
            .is_ok();
        ok.then(|| WsSlot {
            state: Arc::clone(self),
        })
    }

    pub fn ws_connections(&self) -> usize {
        self.ws_count.load(Ordering::Acquire)
    }

    /// จองช่อง audio WebSocket (สูงสุด `AUDIO_MAX_LISTENERS`) — คืน `None` ถ้าเต็ม
    pub fn try_acquire_audio(self: &Arc<Self>) -> Option<AudioSlot> {
        let ok = self
            .audio_count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < AUDIO_MAX_LISTENERS).then_some(n + 1)
            })
            .is_ok();
        ok.then(|| AudioSlot {
            state: Arc::clone(self),
        })
    }

    /// ทำเครื่องหมายว่าอุปกรณ์กำลังฟังเสียง จนกว่า guard จะถูก drop
    pub fn go_listening(self: &Arc<Self>, id: &str) -> ListeningGuard {
        *self.lock().listening.entry(id.to_string()).or_insert(0) += 1;
        self.notify();
        ListeningGuard {
            state: Arc::clone(self),
            id: id.to_string(),
        }
    }

    /// ทำเครื่องหมายว่าอุปกรณ์ออนไลน์ จนกว่า guard จะถูก drop
    pub fn go_online(self: &Arc<Self>, id: &str) -> OnlineGuard {
        *self.lock().online.entry(id.to_string()).or_insert(0) += 1;
        self.notify();
        OnlineGuard {
            state: Arc::clone(self),
            id: id.to_string(),
        }
    }
}

/// ช่อง WebSocket ที่จองไว้ — คืนช่องเมื่อ drop
pub struct WsSlot {
    state: Arc<AppState>,
}

impl Drop for WsSlot {
    fn drop(&mut self) {
        self.state.ws_count.fetch_sub(1, Ordering::AcqRel);
    }
}

/// ช่อง audio WebSocket ที่จองไว้ — คืนช่องเมื่อ drop
pub struct AudioSlot {
    state: Arc<AppState>,
}

impl Drop for AudioSlot {
    fn drop(&mut self) {
        self.state.audio_count.fetch_sub(1, Ordering::AcqRel);
    }
}

/// อุปกรณ์กำลังฟังเสียง — เลิกฟังเมื่อ drop
pub struct ListeningGuard {
    state: Arc<AppState>,
    id: String,
}

impl Drop for ListeningGuard {
    fn drop(&mut self) {
        {
            let mut inner = self.state.lock();
            if let Some(n) = inner.listening.get_mut(&self.id) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    inner.listening.remove(&self.id);
                }
            }
        }
        self.state.notify();
    }
}

/// สถานะออนไลน์ของอุปกรณ์ — กลับเป็นออฟไลน์เมื่อ drop
pub struct OnlineGuard {
    state: Arc<AppState>,
    id: String,
}

impl Drop for OnlineGuard {
    fn drop(&mut self) {
        {
            let mut inner = self.state.lock();
            if let Some(n) = inner.online.get_mut(&self.id) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    inner.online.remove(&self.id);
                }
            }
        }
        self.state.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Arc<AppState> {
        AppState::new(
            Loaded {
                data: Data::default(),
                backup: None,
            },
            None,
            "TEST-PC".into(),
        )
    }

    #[test]
    fn pair_then_lookup_and_remove() {
        let s = state();
        let pin = s.snapshot().pin;
        let PairOutcome::Paired { token, device_id } = s.try_pair(&pin, "iPhone") else {
            panic!("pair failed")
        };
        assert_ne!(s.snapshot().pin, pin);
        assert_eq!(s.device_by_token(&token), Some(device_id.clone()));
        assert_eq!(s.device_by_token("nope"), None);
        assert_eq!(s.device_by_token(&"0".repeat(64)), None);
        let mut rx = s.subscribe_devices();
        s.remove_device(&device_id);
        assert!(rx.has_changed().unwrap());
        rx.mark_unchanged();
        let v = s.version();
        s.remove_device("not-there");
        assert_eq!(s.version(), v, "ไม่มีอะไรเปลี่ยน → version เดิม");
        assert_eq!(s.device_by_token(&token), None);
        assert!(s.snapshot().devices.is_empty());
    }

    #[test]
    fn locked_until_regenerated() {
        let s = state();
        for left in (1..5).rev() {
            assert_eq!(s.try_pair("xxxx", ""), PairOutcome::BadRequest);
            let wrong = if s.snapshot().pin == "0000" {
                "0001"
            } else {
                "0000"
            };
            assert_eq!(
                s.try_pair(wrong, ""),
                PairOutcome::WrongPin {
                    attempts_left: left
                }
            );
        }
        let wrong = if s.snapshot().pin == "0000" {
            "0001"
        } else {
            "0000"
        };
        assert_eq!(s.try_pair(wrong, ""), PairOutcome::Locked);
        let pin = s.snapshot().pin;
        assert_eq!(s.try_pair(&pin, ""), PairOutcome::Locked);
        assert!(s.snapshot().locked);
        s.regenerate_pin();
        let pin = s.snapshot().pin;
        assert!(matches!(s.try_pair(&pin, ""), PairOutcome::Paired { .. }));
    }

    #[test]
    fn names_are_unique() {
        let s = state();
        for _ in 0..2 {
            let pin = s.snapshot().pin;
            s.try_pair(&pin, "Mozilla/5.0 (iPhone)");
        }
        let names: Vec<_> = s.snapshot().devices.into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["iPhone", "iPhone 2"]);
    }

    #[test]
    fn ws_slots_are_bounded_and_released() {
        let s = AppState::with_ws_limit(
            Loaded {
                data: Data::default(),
                backup: None,
            },
            None,
            "PC".into(),
            2,
        );
        let a = s.try_acquire_ws().unwrap();
        let _b = s.try_acquire_ws().unwrap();
        assert!(s.try_acquire_ws().is_none());
        drop(a);
        assert!(s.try_acquire_ws().is_some());
    }

    #[test]
    fn online_guard_tracks_connections() {
        let s = state();
        let pin = s.snapshot().pin;
        let PairOutcome::Paired { device_id, .. } = s.try_pair(&pin, "") else {
            panic!()
        };
        let g1 = s.go_online(&device_id);
        let g2 = s.go_online(&device_id);
        assert!(s.snapshot().devices[0].online);
        drop(g1);
        assert!(s.snapshot().devices[0].online);
        drop(g2);
        assert!(!s.snapshot().devices[0].online);
    }

    #[test]
    fn repaint_callback_may_read_state() {
        let s = state();
        let weak = Arc::downgrade(&s);
        let seen = Arc::new(Mutex::new(String::new()));
        let seen2 = Arc::clone(&seen);
        s.set_repaint(move || {
            if let Some(s) = weak.upgrade() {
                *seen2.lock().unwrap() = s.snapshot().pin;
            }
        });
        s.regenerate_pin();
        assert_eq!(*seen.lock().unwrap(), s.snapshot().pin);
    }

    #[test]
    fn version_bumps_on_every_change() {
        let s = state();
        let v0 = s.snapshot().version;
        s.regenerate_pin();
        let v1 = s.snapshot().version;
        assert!(v1 > v0);
        s.update_settings(|st| st.allow_audio = false);
        assert!(s.version() > v1);
        let v2 = s.version();
        s.update_settings(|st| st.allow_audio = false);
        assert_eq!(s.version(), v2, "ค่าเดิม → ไม่ notify");
    }

    #[test]
    fn net_list_marks_preferred() {
        let s = state();
        let net = netinfo::sort_addrs([
            ("Wi-Fi".to_string(), "192.168.1.10".parse().unwrap()),
            ("Tailscale".to_string(), "100.100.1.1".parse().unwrap()),
        ]);
        s.set_net(net.clone());
        let snap = s.snapshot();
        assert_eq!(snap.selected_ip().unwrap().ip, "192.168.1.10");
        s.set_preferred_ip(Some("100.100.1.1".into()));
        let snap = s.snapshot();
        assert_eq!(snap.ips.iter().filter(|i| i.preferred).count(), 1);
        assert_eq!(snap.selected_ip().unwrap().ip, "100.100.1.1");
        assert!(snap.selected_ip().unwrap().is_vpn);
        let v = s.version();
        s.set_net(net);
        assert_eq!(s.version(), v);
    }

    #[test]
    fn listening_guard_and_audio_slots() {
        let s = state();
        let pin = s.snapshot().pin;
        let PairOutcome::Paired { device_id, .. } = s.try_pair(&pin, "") else {
            panic!()
        };
        let g = s.go_listening(&device_id);
        assert!(s.snapshot().devices[0].listening_audio);
        assert_eq!(s.snapshot().listening_count(), 1);
        drop(g);
        assert!(!s.snapshot().devices[0].listening_audio);
        let slots: Vec<_> = (0..AUDIO_MAX_LISTENERS)
            .map(|_| s.try_acquire_audio().unwrap())
            .collect();
        assert!(s.try_acquire_audio().is_none());
        drop(slots);
        assert!(s.try_acquire_audio().is_some());
    }

    #[test]
    fn persists_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        let s = AppState::new(store::load(&path), Some(path.clone()), "PC".into());
        let pin = s.snapshot().pin;
        assert!(matches!(
            s.try_pair(&pin, "Android"),
            PairOutcome::Paired { .. }
        ));
        s.set_preferred_ip(Some("10.0.0.5".into()));
        let loaded = store::load(&path);
        assert_eq!(loaded.data.devices.len(), 1);
        assert_eq!(loaded.data.devices[0].name, "Android");
        assert_eq!(loaded.data.preferred_ip.as_deref(), Some("10.0.0.5"));
    }
}
