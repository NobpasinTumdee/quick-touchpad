//! qt-sign — เครื่องมือของผู้ดูแลโปรเจกต์ (ไม่ได้ build เข้า exe ของโปรแกรม)
//!
//! ```text
//! qt-sign generate <dir>              สร้างคู่คีย์ minisign: <dir>\update-signing.key (ลับ) + .pub
//! qt-sign sign <secret.key> <file>…   เซ็นไฟล์ → <file>.minisig (trusted comment = ชื่อไฟล์)
//! qt-sign pubkey <secret.key>         พิมพ์ public key จาก secret key
//! ```
//!
//! รูปแบบไฟล์ตรงกับ minisign ตัวทางการ (เปลี่ยนไปใช้ `minisign -S` ได้ทุกเมื่อ, ใส่รหัสผ่านทีหลังด้วย `minisign -C`)
//! คีย์ที่มีรหัสผ่าน: ใส่รหัสผ่านใน env `QT_SIGN_PASSWORD` (ไม่ถามแบบ interactive)

use minisign::{KeyPair, PublicKey, SecretKey, SecretKeyBox};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const KEY_FILE: &str = "update-signing.key";
const PUB_FILE: &str = "update-signing.pub";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("generate") if args.len() == 2 => generate(Path::new(&args[1])),
        Some("sign") if args.len() >= 3 => sign(Path::new(&args[1]), &args[2..]),
        Some("pubkey") if args.len() == 2 => pubkey(Path::new(&args[1])),
        _ => Err("usage: qt-sign generate <dir> | sign <secret.key> <file>... | pubkey <secret.key>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("qt-sign: {e}");
            ExitCode::FAILURE
        }
    }
}

fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true) // ไม่เขียนทับคีย์เดิมเด็ดขาด
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

fn generate(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let key_path = dir.join(KEY_FILE);
    let pub_path = dir.join(PUB_FILE);
    if key_path.exists() || pub_path.exists() {
        return Err(format!("{} already exists — refusing to overwrite", key_path.display()));
    }
    let KeyPair { pk, sk } = // รหัสผ่านว่าง = ไม่เข้ารหัสแต่มี checksum (รูปแบบเดียวกับ `minisign -G -W`)
        KeyPair::generate_encrypted_keypair(Some(String::new())).map_err(|e| e.to_string())?;
    let sk_text = sk
        .to_box(Some("Quick Touchpad update signing key — KEEP SECRET, BACK UP OFFLINE"))
        .map_err(|e| e.to_string())?
        .to_string();
    let pk_text = pk.to_box().map_err(|e| e.to_string())?.to_string();
    write_new(&key_path, &sk_text)?;
    write_new(&pub_path, &pk_text)?;
    println!("secret key: {}", key_path.display());
    println!("public key: {}", pub_path.display());
    println!("{}", pk.to_base64());
    Ok(())
}

fn load_secret(path: &Path) -> Result<SecretKey, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sk_box = SecretKeyBox::from_string(&text).map_err(|e| e.to_string())?;
    // ลองแบบไม่มีรหัสผ่านก่อน; มีรหัสผ่าน → env หรือถาม (minisign ถามเองเมื่อ None)
    if let Ok(sk) = sk_box.clone().into_secret_key(Some(String::new())) {
        return Ok(sk);
    }
    // ไม่ถามแบบ interactive (สคริปต์ release ต้องไม่ค้าง) — คีย์มีรหัสผ่าน → ต้องตั้ง QT_SIGN_PASSWORD
    let pw = std::env::var("QT_SIGN_PASSWORD")
        .map_err(|_| "key is password-protected: set QT_SIGN_PASSWORD".to_string())?;
    sk_box.into_secret_key(Some(pw)).map_err(|e| e.to_string())
}

fn sign(key: &Path, files: &[String]) -> Result<(), String> {
    let sk = load_secret(key)?;
    let pk = PublicKey::from_secret_key(&sk).map_err(|e| e.to_string())?;
    for f in files {
        let path = PathBuf::from(f);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("bad file name")?
            .to_string();
        let data = std::fs::File::open(&path).map_err(|e| format!("{f}: {e}"))?;
        let trusted = format!("quick-touchpad file:{name}");
        let sig = minisign::sign(Some(&pk), &sk, data, Some(&trusted), Some("signature from qt-sign"))
            .map_err(|e| e.to_string())?;
        let out = PathBuf::from(format!("{f}.minisig"));
        let _ = std::fs::remove_file(&out);
        write_new(&out, &sig.to_string())?;
        println!("signed {name}");
    }
    Ok(())
}

fn pubkey(key: &Path) -> Result<(), String> {
    let sk = load_secret(key)?;
    let pk = PublicKey::from_secret_key(&sk).map_err(|e| e.to_string())?;
    println!("{}", pk.to_box().map_err(|e| e.to_string())?.to_string().trim_end());
    Ok(())
}
