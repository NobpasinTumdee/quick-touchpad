//! ชนิดข้อมูลที่ส่งผ่าน local control API (`/local/*`) ระหว่างโปรเซส Main กับโปรเซส Window
//!
//! - ใช้ร่วมกันทั้งฝั่ง server (`server/local.rs`) และฝั่ง GUI (`gui/controller.rs`)
//! - เป็น JSON ล้วน: เพิ่ม field ใหม่ต้องมี `#[serde(default)]` (Window กับ Main มาจาก exe เดียวกันเสมอ
//!   แต่กันไว้เผื่ออนาคต)

use crate::store::Settings;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// env var ที่ Main ใช้ส่ง secret ให้โปรเซส Window (ห้ามส่งทาง command line)
pub const ENV_SECRET: &str = "QT_CONTROL_SECRET";
/// env var ที่ Main ใช้ส่งพอร์ตให้โปรเซส Window
pub const ENV_PORT: &str = "QT_CONTROL_PORT";
/// header ที่ต้องแนบ secret
pub const SECRET_HEADER: &str = "x-qt-secret";
/// header ที่ `/local/show` ตอบกลับ (ให้ exe ตัวที่สองรู้ว่าพอร์ตนี้เป็นของเรา)
pub const SHOW_HEADER: &str = "x-quick-touchpad";

/// long-poll ของ `/local/state` รอนานสุดเท่านี้แล้วตอบ snapshot เดิม
pub const LONG_POLL_TIMEOUT: Duration = Duration::from_secs(25);

/// คำสั่งที่ต้องทำบน main thread ของโปรเซส Main (หน้าต่าง/tray/ออกจากโปรแกรม)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    /// เปิดหน้าต่าง หรือดึงหน้าต่างที่เปิดอยู่ขึ้นมาข้างหน้า
    ShowWindow,
    /// เปิดใหม่แบบผู้ดูแลระบบ
    RestartElevated,
    /// ออกจากโปรแกรม
    Quit,
}

/// สถานะของ server (GUI แสดงเป็นจุดสี + ข้อความ)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerStatus {
    Starting,
    Running { port: u16 },
    PortInUse { port: u16 },
    Failed(String),
}

/// ข้อความแจ้งเตือนที่ GUI ต้องแสดง
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    /// ไฟล์ข้อมูลเสีย ถูกย้ายไปไว้ที่ path นี้
    StoreReset(PathBuf),
    /// บันทึกไฟล์ไม่ได้
    SaveFailed(String),
    /// ผู้ใช้กดยกเลิกที่ UAC — ยังทำงานในโหมดปกติ
    ElevationCancelled,
    /// เปิดใหม่แบบผู้ดูแลระบบไม่ได้
    ElevationFailed(String),
}

/// IPv4 หนึ่งตัวของ PC สำหรับ dropdown "เครือข่าย"
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpView {
    pub ip: String,
    /// ชื่อ adapter
    pub label: String,
    pub is_vpn: bool,
    /// ตัวที่ใช้ทำ QR / URL อยู่ตอนนี้ (มีได้ตัวเดียว)
    pub preferred: bool,
}

/// ข้อมูลอุปกรณ์สำหรับแสดงผล (ไม่มี token)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub paired_at: u64,
    pub last_seen: u64,
    pub online: bool,
    #[serde(default)]
    pub listening_audio: bool,
}

/// ภาพรวมสถานะ ณ ขณะหนึ่ง — ตอบจาก `GET /local/state`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// เพิ่มทุกครั้งที่มีอะไรเปลี่ยน (ใช้กับ long-poll `?since=`)
    pub version: u64,
    pub app_version: String,
    pub pc_name: String,
    pub elevated: bool,
    pub server_status: ServerStatus,
    pub port: u16,
    pub pin: String,
    pub locked: bool,
    pub attempts_left: u32,
    pub preferred_ip: Option<String>,
    /// อัปเดตเฉพาะตอนมีหน้าต่างเปิดอยู่ (ทุก 5 วินาที)
    pub ips: Vec<IpView>,
    pub devices: Vec<DeviceView>,
    pub settings: Settings,
    pub notice: Option<Notice>,
}

impl Snapshot {
    /// IP ที่ใช้ทำ QR / URL
    pub fn selected_ip(&self) -> Option<&IpView> {
        self.ips.iter().find(|i| i.preferred)
    }

    pub fn online_count(&self) -> usize {
        self.devices.iter().filter(|d| d.online).count()
    }

    pub fn listening_count(&self) -> usize {
        self.devices.iter().filter(|d| d.listening_audio).count()
    }
}

/// body ของ `POST /local/remove-device`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoveDevice {
    pub id: String,
}

/// body ของ `POST /local/preferred-ip`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreferredIp {
    pub ip: String,
}

/// body ของ `POST /local/settings` — field ที่ไม่ส่งมา = ไม่เปลี่ยน
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_as_admin: Option<bool>,
}

impl SettingsPatch {
    pub fn apply(&self, s: &mut Settings) {
        if let Some(v) = self.allow_audio {
            s.allow_audio = v;
        }
        if let Some(v) = self.run_as_admin {
            s.run_as_admin = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_patch_only_touches_given_fields() {
        let mut s = Settings::default();
        let p: SettingsPatch = serde_json::from_str(r#"{"run_as_admin":true}"#).unwrap();
        p.apply(&mut s);
        assert!(s.run_as_admin && s.allow_audio && !s.tray_hint_shown);
        let p: SettingsPatch = serde_json::from_str(r#"{"allow_audio":false}"#).unwrap();
        p.apply(&mut s);
        assert!(s.run_as_admin && !s.allow_audio);
        assert_eq!(
            serde_json::to_string(&SettingsPatch::default()).unwrap(),
            "{}"
        );
    }
}
