//! ไฟล์ที่ vendor มา (tweetnacl-js) ต้องตรงกับ SHA-256 ที่บันทึกไว้ใน docs/SECURITY.md ทุกไบต์
//! — แก้ไฟล์เหล่านี้ = ต้องอัปเดตตารางใน SECURITY.md ด้วย (และมีเหตุผลที่ดี)

use sha2::{Digest, Sha256};

const FILES: &[(&str, &str)] = &[
    (
        "web/vendor/nacl-fast.js",
        "6bcd37a3b20dce913f82d4b23e4e2b661058b4b953df8a3f8c45d56ac4f72447",
    ),
    (
        "web/vendor/LICENSE-tweetnacl.txt",
        "88d9b4eb60579c191ec391ca04c16130572d7eedc4a86daa58bf28c6e14c9bcd",
    ),
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn vendored_files_match_recorded_hashes() {
    let root = env!("CARGO_MANIFEST_DIR");
    let security = std::fs::read_to_string(format!("{root}/docs/SECURITY.md")).unwrap();
    for (path, want) in FILES {
        let bytes = std::fs::read(format!("{root}/{path}")).unwrap();
        assert_eq!(hex(&Sha256::digest(&bytes)), *want, "{path} ถูกแก้");
        assert!(security.contains(want), "SECURITY.md ไม่มี hash ของ {path}");
    }
    // ไฟล์ที่ฝังใน exe คือไฟล์เดียวกันนี้
    let embedded = quick_touchpad::server::http::NACL_JS.as_bytes();
    assert_eq!(hex(&Sha256::digest(embedded)), FILES[0].1);
}
