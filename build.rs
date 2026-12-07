//! ฝังไอคอน (`assets/icon.ico`) ลงใน exe เพื่อให้ Explorer / taskbar แสดงไอคอนของโปรแกรม
//!
//! ไม่ใช้ `rc.exe` / `windres` (toolchain windows-gnu ของ rustup ไม่มี): เขียนไฟล์ `.res` เองตรงนี้
//! แล้วส่งให้ linker (ทั้ง rust-lld และ link.exe ของ MSVC รับไฟล์ `.res` เป็น input ได้โดยตรง)
//! เฉพาะ binary (`rustc-link-arg-bins`) — test / lib ไม่ต้องมี resource

use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// MOVEABLE | DISCARDABLE (| PURE สำหรับ group) — ค่าเดียวกับที่ rc.exe ใส่
const FLAGS_ICON: u16 = 0x1010;
const FLAGS_GROUP: u16 = 0x1030;
/// en-US (เหมือน rc.exe ค่าเริ่มต้น)
const LANG: u16 = 0x0409;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = match std::fs::read("assets/icon.ico") {
        Ok(b) => b,
        Err(e) => {
            println!("cargo:warning=assets/icon.ico: {e} (exe will have no icon)");
            return;
        }
    };
    let Some(res) = build_res(&ico) else {
        println!("cargo:warning=assets/icon.ico is not a valid .ico (exe will have no icon)");
        return;
    };
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("app-icon.res");
    std::fs::write(&out, res).expect("write .res");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// แปลง .ico → .res (RT_ICON 1..n + RT_GROUP_ICON 1)
fn build_res(ico: &[u8]) -> Option<Vec<u8>> {
    if u16_at(ico, 0)? != 0 || u16_at(ico, 2)? != 1 {
        return None;
    }
    let count = u16_at(ico, 4)? as usize;
    let mut res = Vec::new();
    // .res เริ่มด้วย entry ว่าง 32 ไบต์เสมอ
    push_resource(&mut res, 0, 0, 0, 0, &[]);
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let e = 6 + i * 16;
        let entry = ico.get(e..e + 16)?;
        let size = u32_at(ico, e + 8)? as usize;
        let offset = u32_at(ico, e + 12)? as usize;
        let data = ico.get(offset..offset.checked_add(size)?)?;
        let id = (i + 1) as u16;
        push_resource(&mut res, RT_ICON, id, FLAGS_ICON, LANG, data);
        // GRPICONDIRENTRY = ICONDIRENTRY 12 ไบต์แรก + id (แทน offset)
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    push_resource(&mut res, RT_GROUP_ICON, 1, FLAGS_GROUP, LANG, &group);
    Some(res)
}

/// RESOURCEHEADER (type/name เป็น ordinal) + data + padding ให้ลง 4 ไบต์
fn push_resource(out: &mut Vec<u8>, ty: u16, name: u16, flags: u16, lang: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&ty.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&name.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&lang.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
