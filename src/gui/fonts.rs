//! โหลดฟอนต์ไทยจากระบบ (Leelawadee UI → Tahoma) แล้วใส่เป็นฟอนต์แรกของ Proportional
//!
//! หาไม่เจอ / อ่านไม่ได้ → ใช้ฟอนต์ default ของ egui ต่อไป (ภาษาไทยจะแสดงเป็นกล่อง แต่ไม่ crash)

use crate::config::THAI_FONT_CANDIDATES;
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

const THAI_FONT_NAME: &str = "thai-system";

/// ติดตั้งฟอนต์ไทย — คืน path ที่ใช้ (ถ้ามี)
pub fn install(ctx: &egui::Context) -> Option<&'static str> {
    let (path, bytes) = THAI_FONT_CANDIDATES
        .iter()
        .find_map(|p| std::fs::read(p).ok().map(|b| (*p, b)))?;

    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        THAI_FONT_NAME.to_owned(),
        Arc::new(FontData::from_owned(bytes)),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, THAI_FONT_NAME.to_owned());
    // monospace: ใช้ฟอนต์ไทยเป็น fallback (ตัวเลข/ละตินยังเป็น monospace)
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push(THAI_FONT_NAME.to_owned());
    ctx.set_fonts(fonts);
    Some(path)
}
