//! `Controller` — ตัวกลางระหว่างหน้าต่าง (egui) กับโปรเซส Main
//!
//! GUI ไม่รู้จัก `AppState` / axum / tokio: อ่าน snapshot และสั่งงานผ่าน trait นี้เท่านั้น
//! implementation หลักคือ [`HttpController`] ที่คุยกับ `/local/*` ด้วย `ureq`

use crate::client::{ClientError, LocalClient};
use crate::control::{SettingsPatch, Snapshot};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// ติดต่อ Main ไม่ได้ติดกันเท่านี้ครั้ง → หน้าต่างแจ้งแล้วปิดตัวเอง
pub const MAX_FAILURES: u32 = 3;
/// เว้นระยะก่อนลองใหม่หลังติดต่อไม่ได้
const RETRY_DELAY: Duration = Duration::from_millis(300);

/// สิ่งที่หน้าต่างทำได้ — implementation ต้องไม่ block UI thread
pub trait Controller: Send + Sync {
    /// snapshot ล่าสุด (`None` = ยังไม่เคยได้)
    fn snapshot(&self) -> Option<Snapshot>;
    /// ติดต่อ Main ไม่ได้ครบ [`MAX_FAILURES`] ครั้งติดกัน
    fn lost(&self) -> bool;
    fn new_pin(&self);
    fn remove_device(&self, id: &str);
    fn set_preferred_ip(&self, ip: &str);
    fn set_settings(&self, patch: SettingsPatch);
    fn dismiss_notice(&self);
    fn restart_elevated(&self);
    fn quit(&self);
    fn action(&self, a: crate::control::LocalAction);
}

struct Shared {
    latest: Mutex<Option<Snapshot>>,
    failures: AtomicU32,
    lost: AtomicBool,
}

/// คุยกับ Main ผ่าน local API: thread หนึ่งทำ long-poll, คำสั่งแต่ละครั้งยิงใน thread สั้นๆ
pub struct HttpController {
    client: LocalClient,
    shared: Arc<Shared>,
}

impl HttpController {
    /// เริ่ม thread long-poll — `on_change` ถูกเรียกเมื่อได้ snapshot ใหม่หรือสถานะการเชื่อมต่อเปลี่ยน
    pub fn start(client: LocalClient, on_change: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            latest: Mutex::new(None),
            failures: AtomicU32::new(0),
            lost: AtomicBool::new(false),
        });
        let poll_client = client.clone();
        let poll_shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("qt-poll".into())
            .spawn(move || poll_loop(&poll_client, &poll_shared, &on_change));
        if let Err(e) = spawned {
            eprintln!("[gui] cannot start poll thread: {e}");
            shared.lost.store(true, Ordering::Release);
        }
        Self { client, shared }
    }

    /// ยิงคำสั่งใน thread แยก (UI ไม่ค้างแม้ Main ตอบช้า) — ผลลัพธ์จะมาทาง long-poll เอง
    fn fire(
        &self,
        name: &'static str,
        f: impl FnOnce(&LocalClient) -> Result<(), ClientError> + Send + 'static,
    ) {
        let client = self.client.clone();
        let spawned = std::thread::Builder::new()
            .name("qt-action".into())
            .spawn(move || {
                if let Err(e) = f(&client) {
                    eprintln!("[gui] {name}: {e}");
                }
            });
        if let Err(e) = spawned {
            eprintln!("[gui] {name}: {e}");
        }
    }
}

fn poll_loop(client: &LocalClient, shared: &Shared, on_change: &dyn Fn()) {
    let mut since = 0;
    loop {
        match client.state(since) {
            Ok(snap) => {
                since = snap.version;
                shared.failures.store(0, Ordering::Release);
                *shared.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(snap);
                on_change();
            }
            Err(e) => {
                let n = shared.failures.fetch_add(1, Ordering::AcqRel) + 1;
                eprintln!("[gui] state poll failed ({n}): {e}");
                if n >= MAX_FAILURES {
                    shared.lost.store(true, Ordering::Release);
                    on_change();
                    return;
                }
                std::thread::sleep(RETRY_DELAY);
            }
        }
    }
}

impl Controller for HttpController {
    fn snapshot(&self) -> Option<Snapshot> {
        self.shared
            .latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn lost(&self) -> bool {
        self.shared.lost.load(Ordering::Acquire)
    }

    fn new_pin(&self) {
        self.fire("new-pin", |c| c.new_pin());
    }

    fn remove_device(&self, id: &str) {
        let id = id.to_string();
        self.fire("remove-device", move |c| c.remove_device(&id));
    }

    fn set_preferred_ip(&self, ip: &str) {
        let ip = ip.to_string();
        self.fire("preferred-ip", move |c| c.set_preferred_ip(&ip));
    }

    fn set_settings(&self, patch: SettingsPatch) {
        self.fire("settings", move |c| c.set_settings(patch));
    }

    fn dismiss_notice(&self) {
        self.fire("dismiss-notice", |c| c.dismiss_notice());
    }

    fn restart_elevated(&self) {
        self.fire("restart-elevated", |c| c.restart_elevated());
    }

    fn quit(&self) {
        self.fire("quit", |c| c.quit());
    }

    fn action(&self, a: crate::control::LocalAction) {
        self.fire("action", move |c| c.action(a));
    }
}
