//! อ่าน/เขียน `data.json` — schema_version, migrate, atomic write, กู้ไฟล์เสีย
//!
//! ที่อยู่ไฟล์: `%APPDATA%\QuickTouchpad\data.json` (ไม่มี APPDATA → โฟลเดอร์ข้าง exe)

use crate::config::{DATA_DIR_NAME, DATA_FILE_NAME, DEFAULT_PORT, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// กุญแจของอุปกรณ์ (`K` 32 ไบต์) — Debug ไม่แสดงค่า
///
/// `Sealed` = blob ของ DPAPI ที่ถอดไม่ได้ตอนโหลด (ไฟล์ย้ายมาจากเครื่อง/บัญชีอื่น หรือ DPAPI ใช้ไม่ได้ชั่วคราว
/// เช่น roaming profile / domain controller ติดต่อไม่ได้) — อุปกรณ์นั้นใช้ไม่ได้และไม่แสดง แต่**เก็บ blob เดิมไว้**
/// เขียนกลับตามเดิม เพื่อให้กลับมาใช้ได้เมื่อ DPAPI ถอดได้อีกครั้ง
#[derive(Clone, PartialEq, Eq)]
pub enum DeviceKey {
    Plain([u8; 32]),
    Sealed(String),
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plain(_) => f.write_str("DeviceKey(..)"),
            Self::Sealed(_) => f.write_str("DeviceKey(sealed)"),
        }
    }
}

/// serde ของกุญแจ: เขียนเป็น base64 ของ DPAPI blob, อ่านแล้วถอดไม่ได้ → `Sealed` (ไม่ถือว่าไฟล์เสีย)
mod protected {
    use super::DeviceKey;
    use crate::dpapi;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(key: &Option<DeviceKey>, s: S) -> Result<S::Ok, S::Error> {
        match key {
            None => s.serialize_none(),
            Some(DeviceKey::Sealed(blob)) => s.serialize_str(blob),
            Some(DeviceKey::Plain(k)) => {
                let sealed = dpapi::protect(k)
                    .ok_or_else(|| serde::ser::Error::custom("DPAPI CryptProtectData failed"))?;
                s.serialize_str(&STANDARD.encode(sealed))
            }
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DeviceKey>, D::Error> {
        let Some(text) = Option::<String>::deserialize(d)? else {
            return Ok(None);
        };
        let key = STANDARD
            .decode(text.as_bytes())
            .ok()
            .and_then(|b| dpapi::unprotect(&b))
            .and_then(|plain| <[u8; 32]>::try_from(plain.as_slice()).ok());
        Ok(Some(match key {
            Some(k) => DeviceKey::Plain(k),
            None => {
                // ไม่ log ค่า
                eprintln!(
                    "[store] a device key cannot be decrypted on this account — device unavailable"
                );
                DeviceKey::Sealed(text)
            }
        }))
    }
}

/// อุปกรณ์ที่จับคู่แล้ว (schema v3)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// `K` — เข้ารหัส DPAPI ในไฟล์ (ใช้ [`Device::key`] อ่าน)
    #[serde(rename = "key_dpapi", with = "protected", default)]
    pub key: Option<DeviceKey>,
    /// unix seconds
    #[serde(default)]
    pub paired_at: u64,
    /// unix seconds
    #[serde(default)]
    pub last_seen: u64,
}

impl Device {
    /// กุญแจที่ใช้งานได้ (`None` = ถอด DPAPI ไม่ได้ / ไม่มี)
    pub fn key(&self) -> Option<[u8; 32]> {
        match &self.key {
            Some(DeviceKey::Plain(k)) => Some(*k),
            _ => None,
        }
    }

    /// อุปกรณ์ที่ใช้งานได้ (แสดงใน UI / เชื่อมต่อได้)
    pub fn usable(&self) -> bool {
        self.key().is_some()
    }
}

/// การตั้งค่าฝั่ง PC (field ใหม่ต้องมีค่าเริ่มต้น — ไฟล์เก่าอ่านได้เสมอ)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// อนุญาตให้มือถือฟังเสียงจาก PC (ปิด → ตัด audio socket ทั้งหมดด้วย 4003)
    pub allow_audio: bool,
    /// อนุญาตคีย์บอร์ดจากมือถือ (ปิด → server ignore `0x10–0x12`, มือถือซ่อนปุ่ม ⌨)
    pub allow_keyboard: bool,
    /// เปิดโปรแกรมแบบผู้ดูแลระบบทุกครั้ง (relaunch ด้วย `runas` ตอนเริ่ม / task แบบ Highest เมื่อเปิดพร้อม Windows)
    pub run_as_admin: bool,
    /// ตรวจหาอัปเดตอัตโนมัติ (1 นาทีหลังเปิด แล้วทุก 24 ชั่วโมง)
    pub auto_update_check: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            allow_audio: true,
            allow_keyboard: true,
            run_as_admin: false,
            auto_update_check: true,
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
    /// "ข้ามเวอร์ชันนี้" ของการอัปเดต (เช่น "0.4.1")
    #[serde(default)]
    pub skipped_version: Option<String>,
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
            skipped_version: None,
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
    if version == 2 {
        // v2 → v3 (protocol v3): token แบบเดิมใช้กับการเข้ารหัสใหม่ไม่ได้ และเป็นข้อความธรรมดา
        // → ลบอุปกรณ์ทั้งหมด (มือถือจะขึ้น "อัปเดตความปลอดภัย — กรุณาจับคู่ใหม่ 1 ครั้ง")
        obj.insert("devices".into(), serde_json::json!([]));
        if let Some(settings) = obj
            .get_mut("settings")
            .and_then(serde_json::Value::as_object_mut)
        {
            settings.remove("tray_hint_shown");
        }
        version = 3;
    }
    // ขั้นต่อไป: if version == 3 { /* แปลง obj */ version = 4; }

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
        Ok(mut data) => {
            // ไม่มีกุญแจเลย = ข้อมูลเสีย ทิ้ง; ถอดไม่ได้ (Sealed) = เก็บไว้แต่ใช้ไม่ได้
            data.devices.retain(|d| d.key.is_some());
            Loaded { data, backup: None }
        }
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

/// เป็น reparse point (junction / symlink) ไหม — ไม่มีไฟล์ = ไม่ใช่
fn is_reparse_point(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        std::fs::symlink_metadata(path)
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
    }
}

/// บันทึกแบบ atomic: เขียน `data.json.tmp` → flush → rename ทับไฟล์เดิม
///
/// ไม่เขียนถ้าโฟลเดอร์ข้อมูลหรือไฟล์เป็น junction/symlink (S26: โปรเซส elevated ถูกหลอกให้เขียนทับไฟล์อื่น)
pub fn save(path: &Path, data: &Data) -> std::io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
        if is_reparse_point(dir) {
            return Err(std::io::Error::other(
                "data folder is a junction/symlink — refusing to write",
            ));
        }
    }
    let json = serde_json::to_vec_pretty(data).map_err(std::io::Error::other)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if is_reparse_point(path) || is_reparse_point(&tmp) {
        return Err(std::io::Error::other(
            "data file is a junction/symlink — refusing to write",
        ));
    }
    // ไฟล์ tmp ค้างจากครั้งก่อน → ลบ แล้วสร้างใหม่แบบ create_new (ไม่เขียนผ่านลิงก์ที่ถูกวางไว้)
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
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
                key: Some(DeviceKey::Plain([0xab; 32])),
                paired_at: 1_765_100_000,
                last_seen: 1_765_100_000,
            }],
            settings: Settings {
                allow_audio: false,
                allow_keyboard: false,
                run_as_admin: true,
                auto_update_check: false,
            },
            skipped_version: Some("0.4.1".into()),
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
        std::fs::write(&path, br#"{"schema_version":3,"devices":"oops"}"#).unwrap();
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
    fn migrate_v1_and_v2_to_v3_drop_plaintext_tokens() {
        let v1 = serde_json::json!({
            "schema_version": 1,
            "port": 47888,
            "preferred_ip": "192.168.1.10",
            "devices": [{
                "id": "a1b2c3d4", "name": "iPhone", "token": "ab",
                "paired_at": 1, "last_seen": 2
            }],
        });
        let d = migrate(v1).unwrap();
        assert_eq!(d.schema_version, 3);
        assert_eq!(d.settings, Settings::default());
        assert!(
            d.devices.is_empty(),
            "token เดิมต้องถูกลบ (จับคู่ใหม่ด้วย protocol v3)"
        );
        assert_eq!(d.preferred_ip.as_deref(), Some("192.168.1.10"));

        let v2 = serde_json::json!({
            "schema_version": 2,
            "devices": [{ "id": "a", "name": "x", "token": "ab", "last_seen": 2 }],
            "settings": { "allow_audio": false, "run_as_admin": true, "tray_hint_shown": true },
        });
        let d = migrate(v2).unwrap();
        assert!(d.devices.is_empty());
        assert!(!d.settings.allow_audio && d.settings.run_as_admin);
        assert!(
            d.settings.allow_keyboard && d.settings.auto_update_check,
            "field ใหม่ได้ค่าเริ่มต้น"
        );

        // settings ที่ไม่ใช่ object (ไฟล์ถูกแก้มือ) → แทนด้วยค่าเริ่มต้น ไม่ถือว่าไฟล์เสีย
        let d = migrate(serde_json::json!({ "schema_version": 1, "settings": 5 })).unwrap();
        assert_eq!(d.settings, Settings::default());
    }

    #[test]
    fn keys_are_dpapi_protected_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        save(&path, &sample()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("key_dpapi"));
        assert!(!text.contains(&"ab".repeat(32)) && !text.contains("token"));
        #[cfg(windows)]
        assert!(
            !std::fs::read(&path)
                .unwrap()
                .windows(32)
                .any(|w| w == [0xab; 32])
        );
    }

    #[test]
    fn undecryptable_key_drops_device_without_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        save(&path, &sample()).unwrap();
        // จำลองไฟล์ที่ย้ายมาจากเครื่องอื่น: blob ที่ DPAPI ของเราถอดไม่ได้
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["devices"][0]["key_dpapi"] = "AQIDBAUGBwgJCg==".into();
        let mut second = v["devices"][0].clone();
        second["id"] = "zz".into();
        second["key_dpapi"] = serde_json::Value::Null;
        v["devices"].as_array_mut().unwrap().push(second);
        std::fs::write(&path, v.to_string()).unwrap();
        let loaded = load(&path);
        assert!(loaded.backup.is_none(), "ไม่ใช่ไฟล์เสีย");
        assert_eq!(loaded.data.devices.len(), 1, "ไม่มีกุญแจเลย → ทิ้ง");
        #[cfg(windows)]
        {
            assert!(!loaded.data.devices[0].usable());
            // บันทึกกลับ → blob เดิมยังอยู่ (ไม่ถูกเขียนทับเป็น null)
            save(&path, &loaded.data).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("AQIDBAUGBwgJCg=="));
        }
        assert_eq!(loaded.data.settings, sample().settings);
    }

    #[cfg(windows)]
    #[test]
    fn refuses_to_write_through_junction() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        let link = dir.path().join("QuickTouchpad");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        if !status.status.success() {
            return; // สร้าง junction ไม่ได้ในสภาพแวดล้อมนี้
        }
        let err = save(&link.join("data.json"), &sample()).unwrap_err();
        assert!(err.to_string().contains("junction"));
        assert!(
            std::fs::read_dir(&target).unwrap().next().is_none(),
            "ต้องไม่มีไฟล์ถูกเขียน"
        );
    }

    #[test]
    fn migrate_rejects_non_object() {
        assert!(migrate(serde_json::json!([1, 2])).is_err());
    }
}
