//! QR code วาดเองด้วย egui painter (ไม่ใช้ image crate)

use eframe::egui::{self, Color32, CornerRadius, Rect, Sense, Vec2, pos2, vec2};
use qrcode::{Color, QrCode};

/// quiet zone มาตรฐานของ QR = 4 module
const QUIET_ZONE: usize = 4;

/// QR ที่ encode แล้ว (cache ไว้ เปลี่ยนเฉพาะเมื่อข้อความเปลี่ยน)
pub struct QrImage {
    text: String,
    width: usize,
    dark: Vec<bool>,
}

impl QrImage {
    /// encode ข้อความ — ยาวเกินความจุของ QR → `None`
    pub fn new(text: &str) -> Option<Self> {
        let code = QrCode::new(text.as_bytes()).ok()?;
        let width = code.width();
        let dark = code
            .to_colors()
            .into_iter()
            .map(|c| c == Color::Dark)
            .collect();
        Some(Self {
            text: text.to_owned(),
            width,
            dark,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// วาดขนาด `size`×`size` px (พื้นขาว + quiet zone)
    pub fn paint(&self, ui: &mut egui::Ui, size: f32) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(8), Color32::WHITE);

        let modules = (self.width + QUIET_ZONE * 2) as f32;
        // ปัดขนาด module ให้ลงพิกเซลเต็ม เพื่อให้คมและสแกนง่าย
        let ppp = ui.ctx().pixels_per_point();
        let module = ((size / modules) * ppp).floor().max(1.0) / ppp;
        let offset = (size - module * self.width as f32) / 2.0;
        let origin = rect.min + vec2(offset, offset);

        // รวม module ดำที่ติดกันในแถวเป็นสี่เหลี่ยมเดียว (shape น้อยลง)
        for y in 0..self.width {
            let mut x = 0;
            while x < self.width {
                if !self.dark[y * self.width + x] {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < self.width && self.dark[y * self.width + x] {
                    x += 1;
                }
                let min = origin + vec2(start as f32 * module, y as f32 * module);
                let r = Rect::from_min_max(
                    min,
                    pos2(min.x + (x - start) as f32 * module, min.y + module),
                );
                painter.rect_filled(r, CornerRadius::ZERO, Color32::BLACK);
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_url() {
        let qr = QrImage::new("http://192.168.1.10:47888/#p=AAECAwQFBgcICQoLDA0ODw").unwrap();
        assert!(qr.width >= 21);
        assert_eq!(qr.dark.len(), qr.width * qr.width);
        assert!(qr.dark.iter().any(|d| *d));
        assert_eq!(
            qr.text(),
            "http://192.168.1.10:47888/#p=AAECAwQFBgcICQoLDA0ODw"
        );
    }
}
