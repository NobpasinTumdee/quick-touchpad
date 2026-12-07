//! อ่าน/เขียน `data.json` — schema_version, migrate, atomic write, กู้ไฟล์เสีย
//!
//! ที่อยู่ไฟล์: `%APPDATA%\QuickTouchpad\data.json` (ไม่มี APPDATA → โฟลเดอร์ข้าง exe)

use crate::config::{DATA_DIR_NAME, DATA_FILE_NAME, DEFAULT_PORT, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// อุปกรณ์ที่จับคู่แล้ว
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub token: String,
    /// unix seconds
    #[serde(default)]
    pub paired_at: u64,
    /// unix seconds
    #[serde(default)]
    pub last_seen: u64,
}

/// การตั้งค่าฝั่ง PC (schema v2)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// อนุญาตให้มือถือฟังเสียงจาก PC (ปิด → ตัด audio socket ทั้งหมดด้วย 4003)
    pub allow_audio: bool,
    /// เปิดโปรแกรมแบบผู้ดูแลระบบทุกครั้ง (relaunch ด้วย `runas` ตอนเริ่ม)
    pub run_as_admin: bool,
    /// แสดง balloon "ยังทำงานอยู่ที่ tray" ไปแล้ว (แสดงครั้งเดียว)
    pub tray_hint_shown: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            allow_audio: true,
            run_as_admin: false,
            tray_hint_shown: false,
        }
    }
}

/// ข้อมูลทั้งหมดที่บันทึกลงไฟล์
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Data {
    pub schema_version: u32,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub allow_public_ips: bool,
    #[serde(default)]
    pub preferred_ip: Option<String>,
    #[serde(default)]
    pub devices: Vec<Device>,
    #[serde(default)]
    pub settings: Settings,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for Data {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            port: DEFAULT_PORT,
            allow_public_ips: false,
            preferred_ip: None,
            devices: Vec::new(),
            settings: Settings::default(),
        }
    }
}

/// ผลของการโหลด
#[derive(Debug)]
pub struct Loaded {
    pub data: Data,
    /// ไฟล์เดิมเสีย → ย้ายไปไว้ที่ path นี้แล้วเริ่มใหม่ (GUI ต้องแจ้งผู้ใช้)
    pub backup: Option<PathBuf>,
}

/// path มาตรฐานของ data.json
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(|appdata| PathBuf::from(appdata).join(DATA_DIR_NAME))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(DATA_FILE_NAME)
}

/// แปลง JSON เวอร์ชันเก่า → ปัจจุบัน
///
/// เพิ่ม schema ใหม่: เพิ่ม `if version == N { ...แปลง value...; version = N + 1 }` ต่อท้าย
/// แล้ว bump [`SCHEMA_VERSION`] — ห้ามลบขั้นตอนเก่า
pub fn migrate(mut value: serde_json::Value) -> Result<Data, String> {
    let obj = value.as_object_mut().ok_or("root is not an object")?;
    let version = obj
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);

    let mut version = u32::try_from(version).map_err(|_| "schema_version too large")?;
    if version == 0 {
        // ไฟล์ที่ไม่มี schema_version ถือเป็น v1 ที่ field ไม่ครบ (serde default เติมให้)
        version = 1;
    }
    if version == 1 {
        // v1 → v2: เพิ่ม "settings" (field ที่ขาดใน settings เดิมถูกเติมด้วยค่าเริ่มต้นโดย serde)
        if !obj
            .get("settings")
            .is_some_and(serde_json::Value::is_object)
        {
            obj.insert("settings".into(), serde_json::json!({}));
        }
        version = 2;
    }
    // ขั้นต่อไป: if version == 2 { /* แปลง obj */ version = 3; }

    // version > SCHEMA_VERSION (ไฟล์จากเวอร์ชันที่ใหม่กว่า): อ่านเท่าที่รู้จัก field ที่ไม่รู้จักถูกข้าม
    // ข้อมูลที่เราจะเขียนกลับมีรูปแบบของ SCHEMA_VERSION ปัจจุบันเสมอ จึงตั้งเลขให้ตรง
    // (เวอร์ชันใหม่ที่เปิดไฟล์ทีหลังจะ migrate ต่อเองได้ถูกต้อง)
    if version > SCHEMA_VERSION {
        eprintln!(
            "[store] data.json is from a newer version ({version}); unknown fields are ignored"
        );
    }
    obj.insert("schema_version".into(), SCHEMA_VERSION.into());
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// โหลดข้อมูล: ไม่มีไฟล์ → ค่าเริ่มต้น, ไฟล์เสีย → rename เป็น `.bak-<timestamp>` แล้วเริ่มใหม่
pub fn load(path: &Path) -> Loaded {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                data: Data::default(),
                backup: None,
            };
        }
        Err(e) => {
            // อ่านไม่ได้ (เช่น permission) — ไม่แตะไฟล์ ใช้ค่าเริ่มต้นไปก่อน
            eprintln!("[store] read {} failed: {e}", path.display());
            return Loaded {
                data: Data::default(),
                backup: None,
            };
        }
    };
    let parsed = serde_json::from_slice::<serde_json::Value>(&bytes)
        .map_err(|e| e.to_string())
        .and_then(migrate);
    match parsed {
        Ok(data) => Loaded { data, backup: None },
        Err(err) => {
            eprintln!("[store] {} is corrupted: {err}", path.display());
            let mut backup = path.as_os_str().to_owned();
            backup.push(format!(".bak-{}", unix_now()));
            let backup = PathBuf::from(backup);
            let backup = match std::fs::rename(path, &backup) {
                Ok(()) => Some(backup),
                Err(e) => {
                    eprintln!("[store] backup failed: {e}");
                    None
                }
            };
            Loaded {
                data: Data::default(),
                backup,
            }
        }
    }
}

/// บันทึกแบบ atomic: เขียน `data.json.tmp` → flush → rename ทับไฟล์เดิม
pub fn save(path: &Path, data: &Data) -> std::io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(data).map_err(std::io::Error::other)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    // บน Windows std::fs::rename ใช้ MoveFileEx(REPLACE_EXISTING) จึงทับไฟล์เดิมได้
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Data {
        Data {
            schema_version: SCHEMA_VERSION,
            port: 47888,
            allow_public_ips: false,
            preferred_ip: Some("192.168.1.10".into()),
            devices: vec![Device {
                id: "a1b2c3d4".into(),
                name: "iPhone".into(),
                token: "ab".repeat(32),
                paired_at: 1_765_100_000,
                last_seen: 1_765_100_000,
            }],
            settings: Settings {
                allow_audio: false,
                run_as_admin: true,
                tray_hint_shown: true,
            },
        }
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("data.json");
        save(&path, &sample()).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        let loaded = load(&path);
        assert_eq!(loaded.data, sample());
        assert!(loaded.backup.is_none());
        // เขียนทับซ้ำได้
        let mut d = sample();
        d.devices.clear();
        save(&path, &d).unwrap();
        assert_eq!(load(&path).data, d);
    }

    #[test]
    fn missing_file_gives_default() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load(&dir.path().join("nope.json"));
        assert_eq!(loaded.data, Data::default());
        assert!(loaded.backup.is_none());
    }

    #[test]
    fn corrupted_file_is_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        std::fs::write(&path, b"{ this is not json").unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.data, Data::default());
        let backup = loaded.backup.expect("ต้องมีไฟล์สำรอง");
        assert!(backup.exists());
        assert!(backup.to_string_lossy().contains("data.json.bak-"));
        assert!(!path.exists());
        assert_eq!(std::fs::read(&backup).unwrap(), b"{ this is not json");
    }

    #[test]
    fn wrong_shape_is_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        std::fs::write(&path, br#"{"schema_version":1,"devices":"oops"}"#).unwrap();
        let loaded = load(&path);
        assert!(loaded.backup.is_some());
        assert_eq!(loaded.data, Data::default());
    }

    #[test]
    fn migrate_fills_defaults() {
        let d = migrate(serde_json::json!({})).unwrap();
        assert_eq!(d, Data::default());
        let d = migrate(serde_json::json!({ "port": 50000 })).unwrap();
        assert_eq!(d.port, 50000);
        assert_eq!(d.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn migrate_keeps_newer_version_and_ignores_unknown_fields() {
        let d = migrate(serde_json::json!({
            "schema_version": 99,
            "future_field": true,
            "devices": [],
        }))
        .unwrap();
        assert_eq!(d.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn migrate_v1_to_v2_adds_settings() {
        let v1 = serde_json::json!({
            "schema_version": 1,
            "port": 47888,
            "allow_public_ips": false,
            "preferred_ip": "192.168.1.10",
            "devices": [{
                "id": "a1b2c3d4", "name": "iPhone", "token": "ab",
                "paired_at": 1, "last_seen": 2
            }],
        });
        let d = migrate(v1).unwrap();
        assert_eq!(d.schema_version, 2);
        assert_eq!(d.settings, Settings::default());
        assert!(d.settings.allow_audio, "ค่าเริ่มต้นต้องอนุญาตเสียง");
        assert!(!d.settings.run_as_admin);
        assert!(!d.settings.tray_hint_shown);
        assert_eq!(d.devices.len(), 1);
        assert_eq!(d.preferred_ip.as_deref(), Some("192.168.1.10"));

        // settings ที่ไม่ใช่ object (ไฟล์ถูกแก้มือ) → แทนด้วยค่าเริ่มต้น ไม่ถือว่าไฟล์เสีย
        let d = migrate(serde_json::json!({ "schema_version": 1, "settings": 5 })).unwrap();
        assert_eq!(d.settings, Settings::default());
        // v2 ที่มี settings บางส่วน → เติมที่ขาด
        let d = migrate(serde_json::json!({
            "schema_version": 2, "settings": { "run_as_admin": true }
        }))
        .unwrap();
        assert!(d.settings.run_as_admin && d.settings.allow_audio);
    }

    #[test]
    fn migrate_rejects_non_object() {
        assert!(migrate(serde_json::json!([1, 2])).is_err());
    }
}
