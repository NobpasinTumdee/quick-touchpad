//! อัปเดตจาก GitHub Releases — ตรวจเอง (ถ้าเปิดไว้) แต่**ติดตั้งเฉพาะเมื่อผู้ใช้กด**
//!
//! ```text
//! โปรเซสหลัก (ไม่ elevated)                       helper (elevated, runas)                 stage 2 (elevated)
//!  GET releases/latest (HTTPS, Schannel)
//!  ดาวน์โหลด Setup.exe + SHA256SUMS + .minisig
//!  ตรวจลายเซ็น + hash (ตัดจบเร็ว)
//!  runas --apply-update <dir> <ver> <relaunch> ──►  อ่านไฟล์เข้าหน่วยความจำครั้งเดียว
//!                                                  ตรวจลายเซ็น + hash + เวอร์ชันใหม่กว่า
//!                                                  เขียนลง {app}\update\ (admin เท่านั้น)
//!                                                  copy ตัวเองเป็น helper ──────────────►  ตรวจซ้ำในโฟลเดอร์ admin
//!                                                  จบ (ไม่ล็อก exe เดิม)                  รัน Setup /VERYSILENT (มัน --quit-running ให้)
//!                                                                                          เปิดโปรแกรมใหม่ที่สิทธิ์เดิม
//! ```
//!
//! - ลายเซ็น: minisign (Ed25519) ของ `SHA256SUMS` ด้วย public key ที่ฝังใน exe (`assets/update-signing.pub`)
//! - ไม่ยอมลดเวอร์ชัน: ชื่อไฟล์ใน SHA256SUMS ที่ถูกเซ็นมีเวอร์ชันอยู่ และต้องใหม่กว่าเวอร์ชันที่รันอยู่
//! - URL ของ API และไฟล์ถูกตรึงไว้ที่ repo นี้บน github.com; debug build เท่านั้นที่เปลี่ยน API ได้ (`QT_UPDATE_API`)

use crate::config::{APP_VERSION, GITHUB_URL};

/// public key ของผู้ดูแล (minisign) — สร้างด้วย `tools/sign` (private key อยู่นอก repo)
pub const SIGNING_PUBKEY: &str = include_str!("../assets/update-signing.pub");
const API_URL: &str = "https://api.github.com/repos/NobpasinTumdee/quick-touchpad/releases/latest";
/// ไฟล์ทั้งหมดต้องมาจาก path นี้ (GitHub redirect ไปที่ CDN ของตัวเองต่อ — ureq ตาม redirect ภายใต้ HTTPS เท่านั้น)
const DOWNLOAD_PREFIX: &str = "https://github.com/NobpasinTumdee/quick-touchpad/releases/download/";
pub const SUMS_NAME: &str = "SHA256SUMS";
pub const SIG_NAME: &str = "SHA256SUMS.minisig";
/// ขนาดสูงสุดของไฟล์ที่ดาวน์โหลด
const MAX_API_BYTES: u64 = 1 << 20;
const MAX_SUMS_BYTES: u64 = 64 * 1024;
pub const MAX_INSTALLER_BYTES: u64 = 64 << 20;
/// argument ของ helper
pub const APPLY_ARG: &str = "--apply-update";
pub const RUN_ARG: &str = "--run-update";
/// ชื่อไฟล์ของ helper ใน {app}\update\
const STAGE2_EXE: &str = "qt-update-helper.exe";

/// ชื่อไฟล์ตัวติดตั้งของเวอร์ชันนั้น
pub fn installer_name(version: &str) -> String {
    format!("QuickTouchpad-Setup-{version}.exe")
}

/// `"v1.2.3"` / `"1.2.3"` → (1,2,3); ไม่รับ pre-release / build metadata
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut it = s.split('.');
    let mut part = || -> Option<u64> {
        let p = it.next()?;
        if p.is_empty() || p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let v = (part()?, part()?, part()?);
    it.next().is_none().then_some(v)
}

/// `candidate` ใหม่กว่า `current` ไหม
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// ไม่มี `v` นำหน้า
    pub version: String,
    pub html_url: String,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

/// แปลงคำตอบของ GitHub API (pure — มีเทสต์); draft / prerelease / URL นอก repo → `None`
pub fn parse_release(json: &str, allow_any_url: bool) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v.get("draft")?.as_bool()? || v.get("prerelease")?.as_bool()? {
        return None;
    }
    let tag = v.get("tag_name")?.as_str()?;
    let (a, b, c) = parse_version(tag)?;
    let html_url = v.get("html_url")?.as_str()?.to_string();
    let release_prefix = format!("{GITHUB_URL}/releases/");
    if !allow_any_url && !html_url.starts_with(&release_prefix) {
        return None;
    }
    let assets = v
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?.to_string();
            let url = a.get("browser_download_url")?.as_str()?.to_string();
            let size = a.get("size")?.as_u64()?;
            (allow_any_url || url.starts_with(DOWNLOAD_PREFIX)).then_some(Asset { name, url, size })
        })
        .collect();
    Some(Release {
        version: format!("{a}.{b}.{c}"),
        html_url,
        assets,
    })
}

/// ตรวจลายเซ็น minisign ของ `SHA256SUMS` (รวม trusted comment)
pub fn verify_sums(sums: &[u8], sig: &str, pubkey: &str) -> Result<(), String> {
    use minisign_verify::{PublicKey, Signature};
    let pk = PublicKey::decode(pubkey.trim())
        .map_err(|_| "no valid update signing key in this build".to_string())?;
    let sig = Signature::decode(sig.trim()).map_err(|e| format!("bad signature file: {e}"))?;
    pk.verify(sums, &sig, false)
        .map_err(|e| format!("signature check failed: {e}"))
}

/// hash ของไฟล์ `name` ใน `SHA256SUMS` (`<hex>  <name>` หรือ `<hex> *<name>`)
pub fn expected_hash(sums: &[u8], name: &str) -> Option<[u8; 32]> {
    let text = std::str::from_utf8(sums).ok()?;
    let mut found = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let Some((hex, rest)) = line.split_once(' ') else {
            continue;
        };
        let file = rest.trim_start_matches(' ').trim_start_matches('*');
        if file != name {
            continue;
        }
        if found.is_some() || hex.len() != 64 {
            return None; // ชื่อซ้ำ = กำกวม → ไม่เชื่อ
        }
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            *o = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        found = Some(out);
    }
    found
}

/// ตรวจครบชุด: ลายเซ็นของ SHA256SUMS → hash ของตัวติดตั้งของเวอร์ชันนี้ → เวอร์ชันใหม่กว่า `current`
pub fn verify_installer(
    version: &str,
    current: &str,
    installer: &[u8],
    sums: &[u8],
    sig: &str,
    pubkey: &str,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    if !is_newer(version, current) {
        return Err(format!("{version} is not newer than {current}"));
    }
    verify_sums(sums, sig, pubkey)?;
    let want = expected_hash(sums, &installer_name(version))
        .ok_or_else(|| "installer is not listed in SHA256SUMS".to_string())?;
    let got: [u8; 32] = Sha256::digest(installer).into();
    if !crate::pairing::ct_eq(&got, &want) {
        return Err("installer hash mismatch".into());
    }
    Ok(())
}

/// URL ของ API (debug build เปลี่ยนได้ด้วย `QT_UPDATE_API` เพื่อทดสอบกับ server ปลอม)
fn api_url() -> (String, bool) {
    #[cfg(debug_assertions)]
    if let Ok(u) = std::env::var("QT_UPDATE_API")
        && !u.is_empty()
    {
        return (u, true);
    }
    (API_URL.to_string(), false)
}

fn agent(test_mode: bool) -> ureq::Agent {
    use std::time::Duration;
    let mut cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .https_only(!test_mode)
        .max_redirects(5)
        .user_agent(format!("quick-touchpad/{APP_VERSION}"));
    #[cfg(windows)]
    {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        cfg = cfg.tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        );
    }
    cfg.build().new_agent()
}

fn get(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut resp = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// ถาม GitHub ว่าเวอร์ชันล่าสุดคืออะไร
pub fn fetch_latest() -> Result<Release, String> {
    let (url, test) = api_url();
    let body = get(&agent(test), &url, MAX_API_BYTES)?;
    let text = String::from_utf8(body).map_err(|_| "bad response".to_string())?;
    parse_release(&text, test).ok_or_else(|| "unexpected response from GitHub".to_string())
}

/// ไฟล์ที่ดาวน์โหลดแล้ว (อยู่ในโฟลเดอร์ของผู้ใช้ — helper อ่านแล้วตรวจซ้ำเองทั้งหมด)
pub struct Downloaded {
    pub dir: std::path::PathBuf,
}

/// ดาวน์โหลดตัวติดตั้ง + SHA256SUMS + ลายเซ็น แล้วตรวจก่อน (ล้มเหลว = ไม่ถาม UAC ให้เสียเวลา)
pub fn download(release: &Release, dir: &std::path::Path) -> Result<Downloaded, String> {
    let (_, test) = api_url();
    let agent = agent(test);
    let name = installer_name(&release.version);
    let asset = |n: &str| {
        release
            .asset(n)
            .ok_or_else(|| format!("{n} is missing from the release"))
    };
    let inst = asset(&name)?;
    if inst.size > MAX_INSTALLER_BYTES {
        return Err("installer is too large".into());
    }
    let sums = get(&agent, &asset(SUMS_NAME)?.url, MAX_SUMS_BYTES)?;
    let sig = get(&agent, &asset(SIG_NAME)?.url, MAX_SUMS_BYTES)?;
    let sig = String::from_utf8(sig).map_err(|_| "bad signature file".to_string())?;
    // ตรวจลายเซ็นก่อนดาวน์โหลดไฟล์ใหญ่
    verify_sums(&sums, &sig, SIGNING_PUBKEY)?;
    let bytes = get(&agent, &inst.url, MAX_INSTALLER_BYTES)?;
    verify_installer(
        &release.version,
        APP_VERSION,
        &bytes,
        &sums,
        &sig,
        SIGNING_PUBKEY,
    )?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(&name), &bytes).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(SUMS_NAME), &sums).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(SIG_NAME), sig.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Downloaded {
        dir: dir.to_path_buf(),
    })
}

/// โฟลเดอร์ดาวน์โหลด: `%LOCALAPPDATA%\QuickTouchpad\update`
pub fn download_dir() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        std::path::PathBuf::from(base)
            .join("QuickTouchpad")
            .join("update"),
    )
}

/// สิทธิ์ที่จะเปิดโปรแกรมใหม่หลังอัปเดต
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relaunch {
    Normal,
    Admin,
}

impl Relaunch {
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Admin => "admin",
        }
    }
    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "normal" => Some(Self::Normal),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// argument ที่ส่งให้ helper (path มีเครื่องหมายคำพูด)
pub fn apply_params(dir: &std::path::Path, version: &str, relaunch: Relaunch) -> String {
    format!(
        "{APPLY_ARG} \"{}\" {version} {}",
        dir.display(),
        relaunch.as_arg()
    )
}

#[cfg(windows)]
mod helper {
    use super::*;
    use std::path::{Path, PathBuf};

    fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut buf = Vec::new();
        f.take(limit + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        if buf.len() as u64 > limit {
            return Err("file too large".into());
        }
        Ok(buf)
    }

    struct Files {
        installer: Vec<u8>,
        sums: Vec<u8>,
        sig: String,
    }

    fn load_and_verify(dir: &Path, version: &str) -> Result<Files, String> {
        let installer = read_limited(&dir.join(installer_name(version)), MAX_INSTALLER_BYTES)?;
        let sums = read_limited(&dir.join(SUMS_NAME), MAX_SUMS_BYTES)?;
        let sig = String::from_utf8(read_limited(&dir.join(SIG_NAME), MAX_SUMS_BYTES)?)
            .map_err(|_| "bad signature file".to_string())?;
        verify_installer(
            version,
            APP_VERSION,
            &installer,
            &sums,
            &sig,
            SIGNING_PUBKEY,
        )?;
        Ok(Files {
            installer,
            sums,
            sig,
        })
    }

    fn update_dir() -> Result<(PathBuf, PathBuf), String> {
        let exe = crate::autostart::installed_exe().ok_or("not installed")?;
        let app = exe.parent().ok_or("install dir")?.to_path_buf();
        Ok((app.join("update"), exe))
    }

    fn is_reparse(p: &Path) -> bool {
        use std::os::windows::fs::MetadataExt;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
    }

    fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        f.write_all(data).map_err(|e| e.to_string())
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()),
            _ => false,
        }
    }

    /// ขั้นที่ 1 (elevated): ตรวจไฟล์ที่ผู้ใช้ดาวน์โหลด → ย้ายเข้า {app}\update → เริ่มขั้นที่ 2 แล้วจบ
    pub fn apply(dir: &Path, version: &str, relaunch: Relaunch) -> Result<(), String> {
        if !crate::elevation::is_elevated() {
            return Err("helper must run elevated".into());
        }
        if !crate::autostart::is_installed() {
            return Err("not running from the installed location".into());
        }
        let files = load_and_verify(dir, version)?;
        let (udir, _) = update_dir()?;
        if is_reparse(&udir) {
            return Err("update folder is a link — refusing".into());
        }
        let _ = std::fs::remove_dir_all(&udir);
        std::fs::create_dir(&udir).map_err(|e| format!("{}: {e}", udir.display()))?;
        write_new(&udir.join(installer_name(version)), &files.installer)?;
        write_new(&udir.join(SUMS_NAME), &files.sums)?;
        write_new(&udir.join(SIG_NAME), files.sig.as_bytes())?;
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let stage2 = udir.join(STAGE2_EXE);
        std::fs::copy(&me, &stage2).map_err(|e| e.to_string())?;
        std::process::Command::new(&stage2)
            .args([RUN_ARG, version, relaunch.as_arg()])
            .spawn()
            .map_err(|e| e.to_string())?;
        // ลบไฟล์ที่ดาวน์โหลดไว้ในโฟลเดอร์ของผู้ใช้
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    /// ขั้นที่ 2 (elevated, รันจาก {app}\update): ติดตั้ง แล้วเปิดโปรแกรมใหม่ที่สิทธิ์เดิม
    pub fn run(version: &str, relaunch: Relaunch) -> Result<(), String> {
        if !crate::elevation::is_elevated() {
            return Err("helper must run elevated".into());
        }
        let (udir, exe) = update_dir()?;
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        if !same_file(&me, &udir.join(STAGE2_EXE)) {
            return Err("stage 2 must run from the update folder".into());
        }
        let result = (|| {
            let files = load_and_verify(&udir, version)?;
            drop(files);
            let status = std::process::Command::new(udir.join(installer_name(version)))
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
                .status()
                .map_err(|e| e.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("installer exit code {:?}", status.code()))
            }
        })();
        let _ = std::fs::remove_file(udir.join(installer_name(version)));
        let _ = std::fs::remove_file(udir.join(SUMS_NAME));
        let _ = std::fs::remove_file(udir.join(SIG_NAME));
        if let Err(e) = &result {
            crate::gui::message_box(&crate::i18n::fill(crate::i18n::t().update_failed, e), true);
        }
        relaunch_app(&exe, relaunch);
        result
    }

    fn windows_dir() -> Option<PathBuf> {
        use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
        let mut buf = [0u16; 260];
        // SAFETY: buffer ขนาดตามที่บอก
        let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }

    /// เปิดโปรแกรมใหม่: Admin → ตรงๆ (เราเป็น admin อยู่แล้ว); Normal → ผ่าน explorer.exe ของ session
    /// (explorer ที่รันอยู่เปิดโปรแกรมด้วยสิทธิ์ของผู้ใช้ ไม่ elevated)
    fn relaunch_app(exe: &Path, relaunch: Relaunch) {
        if !exe.is_file() {
            return;
        }
        let r = match relaunch {
            Relaunch::Admin => std::process::Command::new(exe).spawn().map(|_| ()),
            Relaunch::Normal => match windows_dir() {
                Some(w) => std::process::Command::new(w.join("explorer.exe"))
                    .arg(exe)
                    .spawn()
                    .map(|_| ()),
                None => Err(std::io::Error::other("windows dir")),
            },
        };
        if let Err(e) = r {
            eprintln!("[update] relaunch failed: {e}");
        }
    }
}

/// `--apply-update <dir> <version> <normal|admin>` → exit code
pub fn run_apply(args: &[String]) -> i32 {
    #[cfg(windows)]
    {
        let (Some(dir), Some(ver), Some(rel)) = (args.first(), args.get(1), args.get(2)) else {
            return 2;
        };
        let (Some(rel), Some(_)) = (Relaunch::from_arg(rel), parse_version(ver)) else {
            return 2;
        };
        match helper::apply(std::path::Path::new(dir), ver, rel) {
            Ok(()) => 0,
            Err(e) => {
                crate::gui::message_box(
                    &crate::i18n::fill(crate::i18n::t().update_failed, &e),
                    true,
                );
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        2
    }
}

/// `--run-update <version> <normal|admin>` → exit code
pub fn run_stage2(args: &[String]) -> i32 {
    #[cfg(windows)]
    {
        let (Some(ver), Some(rel)) = (args.first(), args.get(1)) else {
            return 2;
        };
        let (Some(rel), Some(_)) = (Relaunch::from_arg(rel), parse_version(ver)) else {
            return 2;
        };
        match helper::run(ver, rel) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("[update] {e}");
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vectors/update/");

    fn read(name: &str) -> Vec<u8> {
        std::fs::read(format!("{V}{name}")).unwrap()
    }

    fn text(name: &str) -> String {
        String::from_utf8(read(name)).unwrap()
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.4.0"), Some((0, 4, 0)));
        for bad in [
            "1.2",
            "1.2.3.4",
            "v1.2.3-beta",
            "1..3",
            "",
            "v",
            "1.2.x",
            "01234567890.0.0",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(is_newer("0.4.1", "0.4.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.9", "0.4.0"));
        assert!(!is_newer("garbage", "0.4.0"));
    }

    fn release_json(draft: bool, pre: bool, html: &str, dl: &str) -> String {
        serde_json::json!({
            "tag_name": "v0.5.0", "draft": draft, "prerelease": pre, "html_url": html,
            "assets": [
                {"name": "SHA256SUMS", "browser_download_url": format!("{dl}SHA256SUMS"), "size": 200},
                {"name": "QuickTouchpad-Setup-0.5.0.exe", "browser_download_url": format!("{dl}QuickTouchpad-Setup-0.5.0.exe"), "size": 3000000}
            ]
        })
        .to_string()
    }

    #[test]
    fn release_parsing_pins_the_repo() {
        let html = format!("{GITHUB_URL}/releases/tag/v0.5.0");
        let dl = format!("{DOWNLOAD_PREFIX}v0.5.0/");
        let r = parse_release(&release_json(false, false, &html, &dl), false).unwrap();
        assert_eq!(r.version, "0.5.0");
        assert_eq!(r.assets.len(), 2);
        assert!(r.asset("SHA256SUMS").is_some());
        assert!(parse_release(&release_json(true, false, &html, &dl), false).is_none());
        assert!(parse_release(&release_json(false, true, &html, &dl), false).is_none());
        assert!(
            parse_release(
                &release_json(false, false, "https://evil.example/r", &dl),
                false
            )
            .is_none()
        );
        // ไฟล์จาก host อื่นถูกตัดทิ้ง
        let r = parse_release(
            &release_json(false, false, &html, "https://evil.example/"),
            false,
        )
        .unwrap();
        assert!(r.assets.is_empty());
        assert!(parse_release("{", false).is_none());
    }

    #[test]
    fn sums_parsing() {
        let h = "8ff1875b9fd88ab1ca50eb662169230dce4b645fca871c25a832a2bd8add9a76";
        let sums = format!("{h}  a.exe\r\n{h} *b.exe\n");
        assert_eq!(expected_hash(sums.as_bytes(), "a.exe").unwrap()[0], 0x8f);
        assert!(expected_hash(sums.as_bytes(), "b.exe").is_some());
        assert!(expected_hash(sums.as_bytes(), "c.exe").is_none());
        let dup = format!("{h}  a.exe\n{h}  a.exe\n");
        assert!(
            expected_hash(dup.as_bytes(), "a.exe").is_none(),
            "ชื่อซ้ำ = ไม่เชื่อ"
        );
        assert!(expected_hash(b"zz  a.exe", "a.exe").is_none());
    }

    #[test]
    fn verifies_signed_vectors() {
        let pk = text("test-key.pub");
        let sums = read("SHA256SUMS");
        let sig = text("SHA256SUMS.minisig");
        let inst = read("QuickTouchpad-Setup-9.9.9.exe");
        verify_sums(&sums, &sig, &pk).unwrap();
        verify_installer("9.9.9", "0.4.0", &inst, &sums, &sig, &pk).unwrap();

        // คีย์อื่นเซ็น
        let other = text("SHA256SUMS.wrong-key.minisig");
        assert!(verify_sums(&sums, &other, &pk).is_err());
        // SHA256SUMS ถูกแก้
        let mut bad = sums.clone();
        bad[0] ^= 1;
        assert!(verify_sums(&bad, &sig, &pk).is_err());
        // ตัวติดตั้งถูกแก้
        let mut inst2 = inst.clone();
        inst2.push(0);
        assert!(verify_installer("9.9.9", "0.4.0", &inst2, &sums, &sig, &pk).is_err());
        // ไฟล์ที่เซ็นถูกต้องแต่เป็นของอีกตัว (portable) → ชื่อไม่ตรง
        let portable = read("quick-touchpad-9.9.9-portable.exe");
        assert!(verify_installer("9.9.9", "0.4.0", &portable, &sums, &sig, &pk).is_err());
        // ลดเวอร์ชัน / เวอร์ชันเท่าเดิม
        assert!(verify_installer("9.9.9", "9.9.9", &inst, &sums, &sig, &pk).is_err());
        assert!(verify_installer("9.9.9", "10.0.0", &inst, &sums, &sig, &pk).is_err());
        // เวอร์ชันที่ไม่อยู่ในไฟล์ที่เซ็น
        assert!(verify_installer("9.9.10", "0.4.0", &inst, &sums, &sig, &pk).is_err());
        // trusted comment ถูกแก้ → global signature เสีย
        let tampered = sig.replace("file:SHA256SUMS", "file:SHA256SUMX");
        assert!(verify_sums(&sums, &tampered, &pk).is_err());
        // ไม่มีคีย์
        assert!(verify_sums(&sums, &sig, "untrusted comment: none\nNONE").is_err());
    }

    #[test]
    fn apply_params_quote_path() {
        let p = apply_params(
            std::path::Path::new(r"C:\Users\a b\x"),
            "0.5.0",
            Relaunch::Admin,
        );
        assert_eq!(p, r#"--apply-update "C:\Users\a b\x" 0.5.0 admin"#);
        assert_eq!(Relaunch::from_arg("normal"), Some(Relaunch::Normal));
        assert_eq!(Relaunch::from_arg("x"), None);
    }
}
