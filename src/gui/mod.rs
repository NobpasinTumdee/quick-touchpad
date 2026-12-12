//! หน้าต่างบน PC (eframe/egui) — รันในโปรเซสแยก (`--window`)
//!
//! - ไม่รู้จัก `AppState` / axum / tokio: อ่าน/สั่งงานผ่าน [`Controller`] (local API) เท่านั้น
//! - ไม่ repaint ต่อเนื่อง: thread long-poll เรียก `request_repaint()` เมื่อได้ snapshot ใหม่
//!   และใช้ `request_repaint_after(5s)` เป็น timer เดียวสำหรับเวลา "ใช้ล่าสุด"
//! - ย่อ (minimize) หรือกด X = ปิดโปรเซสนี้ทั้งหมด (คืน RAM) โปรแกรมหลักยังทำงานที่ tray

pub mod controller;
mod fonts;
mod qr;

use crate::client::LocalClient;
use crate::config::{
    APP_NAME, DHCP_HELP_URL, GITHUB_URL, ICON_PNG, NET_REFRESH_INTERVAL, PIN_FONT_SIZE, QR_SIZE,
    WINDOW_MIN_SIZE, WINDOW_SIZE,
};
use crate::control::{
    AppCommand, DeviceView, IpView, LocalAction, Notice, ServerStatus, SettingsPatch, Snapshot,
};
use crate::i18n::{self, fill};
use controller::{Controller, HttpController};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use qr::QrImage;
use std::sync::Arc;
use std::time::{Duration, Instant};

const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
const RED: Color32 = Color32::from_rgb(239, 68, 68);
const YELLOW: Color32 = Color32::from_rgb(245, 158, 11);
const BLUE: Color32 = Color32::from_rgb(96, 165, 250);
const GRAY: Color32 = Color32::from_rgb(110, 116, 130);
const CARD_FILL: Color32 = Color32::from_rgb(30, 33, 41);
const COPIED_SHOW_FOR: Duration = Duration::from_secs(2);
/// ติดต่อ Main ไม่ได้ → แสดงข้อความนานเท่านี้แล้วปิดหน้าต่าง (รวมเวลาลองใหม่แล้ว < 3 วินาที)
const LOST_CLOSE_AFTER: Duration = Duration::from_millis(1800);

/// เปิดหน้าต่าง (block จนกว่าจะปิด) — คืน error ถ้าเปิดหน้าต่างไม่ได้ (เช่นไม่มี OpenGL)
pub fn run_window(client: LocalClient) -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size(WINDOW_MIN_SIZE);
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(Arc::new(icon)),
        Err(e) => eprintln!("[gui] icon: {e}"),
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            if fonts::install(&cc.egui_ctx).is_none() {
                eprintln!("[gui] Thai font not found; using default fonts");
            }
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let ctx = cc.egui_ctx.clone();
            let ctl = HttpController::start(client, move || ctx.request_repaint());
            Ok(Box::new(QtApp::new(Box::new(ctl))))
        }),
    )
    .map_err(|e| e.to_string())
}

/// แสดง message box (ใช้เมื่อเปิดหน้าต่าง egui ไม่ได้ หรือ error ตอนเริ่มโปรแกรม)
pub fn message_box(text: &str, error: bool) {
    #[cfg(windows)]
    {
        use crate::win::wide;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW,
        };
        let (body, title) = (wide(text), wide(APP_NAME));
        let icon = if error {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
        // SAFETY: สตริงทั้งสองเป็น UTF-16 ที่ปิดท้ายด้วย 0 และมีชีวิตตลอดการเรียก
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                MB_OK | icon,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        eprintln!("{text}");
    }
}

struct QtApp {
    ctl: Box<dyn Controller>,
    qr: Option<QrImage>,
    copied_at: Option<Instant>,
    /// (id, name) ของอุปกรณ์ที่รอยืนยันการลบ
    confirm_remove: Option<(String, String)>,
    lost_since: Option<Instant>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// "5 นาทีที่แล้ว" ฯลฯ
fn ago(now: u64, then: u64) -> String {
    let s = i18n::t();
    let secs = now.saturating_sub(then);
    match secs {
        0..60 => s.just_now.to_string(),
        60..3600 => fill(s.minutes_ago, secs / 60),
        3600..86_400 => fill(s.hours_ago, secs / 3600),
        _ => fill(s.days_ago, secs / 86_400),
    }
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
}

/// ไอคอนลำโพง (วาดเอง ไม่พึ่งฟอนต์ emoji)
fn speaker_icon(ui: &mut egui::Ui, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.left_center();
    let body = egui::Rect::from_min_size(c + egui::vec2(0.0, -2.5), egui::vec2(3.5, 5.0));
    p.rect_filled(body, CornerRadius::ZERO, color);
    let cone = vec![
        c + egui::vec2(3.0, -2.5),
        c + egui::vec2(8.0, -6.5),
        c + egui::vec2(8.0, 6.5),
        c + egui::vec2(3.0, 2.5),
    ];
    p.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));
    let stroke = Stroke::new(1.4, color);
    for r in [3.5_f32, 6.5] {
        let center = c + egui::vec2(8.0, 0.0);
        let pts: Vec<egui::Pos2> = (-4..=4)
            .map(|i| {
                let a = i as f32 * 0.16;
                center + egui::vec2(r * a.cos(), r * a.sin())
            })
            .collect();
        p.add(egui::Shape::line(pts, stroke));
    }
    resp
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD_FILL)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn net_label(a: &IpView) -> String {
    if a.is_vpn {
        format!("{} — {} [{}]", a.ip, a.label, i18n::t().vpn_tag)
    } else {
        format!("{} — {}", a.ip, a.label)
    }
}

impl QtApp {
    fn new(ctl: Box<dyn Controller>) -> Self {
        // สถานะ "เปิดพร้อม Windows" อ่านจากระบบใหม่ทุกครั้งที่เปิดหน้าต่าง
        ctl.action(LocalAction::Command(AppCommand::RefreshAutostart));
        Self {
            ctl,
            qr: None,
            copied_at: None,
            confirm_remove: None,
            lost_since: None,
        }
    }

    fn header(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        ui.horizontal(|ui| {
            ui.heading(RichText::new(APP_NAME).strong());
            ui.label(RichText::new(format!("v{}", snap.app_version)).color(GRAY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (color, text) = match &snap.server_status {
                    ServerStatus::Running { .. } => (GREEN, s.server_running),
                    ServerStatus::Starting => (YELLOW, s.server_starting),
                    ServerStatus::PortInUse { .. } | ServerStatus::Failed(_) => (RED, ""),
                };
                if !text.is_empty() {
                    ui.label(RichText::new(text).color(GRAY));
                }
                dot(ui, color);
            });
        });
        let error = match &snap.server_status {
            ServerStatus::PortInUse { port } => Some(fill(s.server_port_in_use, port)),
            ServerStatus::Failed(e) => Some(fill(s.server_error, e)),
            _ => None,
        };
        if let Some(error) = error {
            ui.label(RichText::new(error).color(RED));
        }
    }

    fn mode_row(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        ui.horizontal(|ui| {
            let (text, color) = if snap.elevated {
                (s.mode_admin, GREEN)
            } else {
                (s.mode_normal, GRAY)
            };
            let badge = egui::Frame::new()
                .stroke(Stroke::new(1.0, color))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.label(RichText::new(text).color(color).size(13.0));
                })
                .response;
            if !snap.elevated {
                badge.on_hover_text(s.mode_normal_hint);
                if ui.button(s.restart_elevated).clicked() {
                    self.ctl.restart_elevated();
                }
            }
        });
    }

    fn notice(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let Some(notice) = &snap.notice else { return };
        let s = i18n::t();
        let text = match notice {
            Notice::StoreReset(path) => fill(s.store_reset, path.display()),
            Notice::SaveFailed(e) => fill(s.store_save_failed, e),
            Notice::ElevationCancelled => s.elevation_cancelled.to_string(),
            Notice::ElevationFailed(e) => fill(s.elevation_failed, e),
            Notice::AutostartFailed(e) => fill(s.autostart_failed, e),
        };
        egui::Frame::new()
            .stroke(Stroke::new(1.0, YELLOW))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("✕").clicked() {
                        self.ctl.dismiss_notice();
                    }
                    ui.label(RichText::new(text).color(YELLOW));
                });
            });
    }

    /// แถบ "หยุดรับคำสั่งชั่วคราว" + ปุ่มเลิกหยุด
    fn paused_banner(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        if !snap.paused {
            return;
        }
        let s = i18n::t();
        egui::Frame::new()
            .stroke(Stroke::new(1.0, YELLOW))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(s.paused_banner).color(YELLOW));
                    if ui.button(RichText::new(s.resume).strong()).clicked() {
                        self.ctl.action(LocalAction::SetPaused(false));
                    }
                });
            });
    }

    /// คำเตือนของเครือข่ายที่เลือก: สาธารณะ / DHCP
    fn network_warnings(&self, ui: &mut egui::Ui, selected: &IpView) {
        let s = i18n::t();
        if selected.public_network {
            ui.label(
                RichText::new(s.public_network_warning)
                    .color(YELLOW)
                    .size(13.0),
            );
        }
        if selected.dhcp {
            ui.label(RichText::new(s.dhcp_warning).color(GRAY).size(13.0));
            ui.hyperlink_to(RichText::new(s.dhcp_help).size(13.0), DHCP_HELP_URL);
        }
    }

    fn connect_card(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        card(ui, |ui| {
            ui.label(RichText::new(s.connect_title).size(18.0).strong());
            ui.add_space(8.0);

            let Some(selected) = snap.selected_ip().cloned() else {
                ui.label(RichText::new(s.no_network).color(YELLOW));
                self.pin_and_button(ui, snap);
                return;
            };
            let base_url = format!("http://{}:{}", selected.ip, snap.port);
            // QR ใช้ pairing secret 16 ไบต์ (ไม่ใช่ PIN) — เดาไม่ได้ ไม่เปิดช่องเดาแบบ offline
            let qr_text = format!("{base_url}/#p={}", snap.qr_secret);

            if self.qr.as_ref().map(QrImage::text) != Some(qr_text.as_str()) {
                self.qr = QrImage::new(&qr_text);
            }
            ui.vertical_centered(|ui| {
                if let Some(qr) = &self.qr {
                    qr.paint(ui, QR_SIZE);
                }
            });
            ui.add_space(6.0);
            self.pin_and_button(ui, snap);
            ui.add_space(8.0);

            // URL + คัดลอก
            ui.horizontal(|ui| {
                ui.label(RichText::new(&base_url).monospace().size(15.0));
                let copied = self
                    .copied_at
                    .is_some_and(|t| t.elapsed() < COPIED_SHOW_FOR);
                let label = if copied { s.copied } else { s.copy };
                if ui.button(label).clicked() {
                    ui.ctx().copy_text(base_url.clone());
                    self.copied_at = Some(Instant::now());
                    ui.ctx().request_repaint_after(COPIED_SHOW_FOR);
                }
            });

            // เลือกเครือข่าย
            ui.horizontal(|ui| {
                ui.label(s.network_label);
                egui::ComboBox::from_id_salt("network")
                    .width(ui.available_width())
                    .selected_text(net_label(&selected))
                    .show_ui(ui, |ui| {
                        for a in &snap.ips {
                            if ui
                                .selectable_label(a.ip == selected.ip, net_label(a))
                                .clicked()
                            {
                                self.ctl.set_preferred_ip(&a.ip);
                            }
                        }
                    });
            });
            // ชื่อเครื่อง .local (ทดลอง) — แสดงเฉพาะเมื่อ resolve เป็น IP ของเราได้จริง
            if snap.mdns_ok {
                let local_url = format!("http://{}.local:{}", snap.pc_name, snap.port);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(fill(s.mdns_label, &local_url))
                            .monospace()
                            .color(GRAY),
                    );
                    if ui.small_button(s.copy).clicked() {
                        ui.ctx().copy_text(local_url.clone());
                    }
                });
            }
            self.network_warnings(ui, &selected);
            ui.add_space(6.0);
            ui.label(RichText::new(s.instructions).color(GRAY).size(13.0));
            ui.label(RichText::new(s.pairing_open_hint).color(GRAY).size(13.0));
        });
    }

    fn pin_and_button(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        ui.vertical_centered(|ui| {
            let spaced: String = snap
                .pin
                .chars()
                .map(String::from)
                .collect::<Vec<_>>()
                .join(" ");
            let color = if snap.locked { GRAY } else { Color32::WHITE };
            ui.label(
                RichText::new(spaced)
                    .size(PIN_FONT_SIZE)
                    .strong()
                    .monospace()
                    .color(color),
            );
            if snap.locked {
                ui.label(RichText::new(s.pin_locked).color(RED).strong());
            }
            if ui.button(RichText::new(s.new_pin).size(15.0)).clicked() {
                self.ctl.new_pin();
            }
        });
    }

    fn devices_card(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        card(ui, |ui| {
            ui.label(RichText::new(s.devices_title).size(16.0).strong());
            ui.add_space(6.0);
            if snap.devices.is_empty() {
                ui.label(RichText::new(s.no_devices).color(GRAY));
                return;
            }
            let now = unix_now();
            for d in &snap.devices {
                self.device_row(ui, d, now);
            }
        });
    }

    fn device_row(&mut self, ui: &mut egui::Ui, d: &DeviceView, now: u64) {
        let s = i18n::t();
        ui.horizontal(|ui| {
            dot(ui, if d.online { GREEN } else { GRAY });
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.name).strong());
                    if d.listening_audio {
                        speaker_icon(ui, BLUE).on_hover_text(s.listening);
                    }
                });
                let status = if d.online {
                    s.online.to_string()
                } else {
                    fill(s.last_used, ago(now, d.last_seen))
                };
                ui.label(RichText::new(status).color(GRAY).size(12.0));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(s.remove).clicked() {
                    self.confirm_remove = Some((d.id.clone(), d.name.clone()));
                }
            });
        });
        ui.add_space(4.0);
    }

    fn settings_card(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        let patch = |p: SettingsPatch| self.ctl.set_settings(p);
        card(ui, |ui| {
            ui.label(RichText::new(s.settings_title).size(16.0).strong());
            ui.add_space(4.0);
            let mut v = snap.settings.allow_audio;
            if ui.checkbox(&mut v, s.allow_audio).changed() {
                patch(SettingsPatch {
                    allow_audio: Some(v),
                    ..Default::default()
                });
            }
            let mut v = snap.settings.allow_keyboard;
            if ui.checkbox(&mut v, s.allow_keyboard).changed() {
                patch(SettingsPatch {
                    allow_keyboard: Some(v),
                    ..Default::default()
                });
            }
            let mut v = snap.paused;
            if ui.checkbox(&mut v, s.tray_pause).changed() {
                self.ctl.action(LocalAction::SetPaused(v));
            }

            // เปิดพร้อม Windows — สถานะจริงจากระบบ; รุ่น portable ใช้ไม่ได้
            let auto = snap.autostart;
            let mut v = auto.enabled;
            ui.horizontal(|ui| {
                let r = ui.add_enabled(
                    auto.installed && !auto.busy,
                    egui::Checkbox::new(&mut v, s.autostart),
                );
                if r.changed() {
                    self.ctl
                        .action(LocalAction::Command(AppCommand::SetAutostart(v)));
                }
                if !auto.installed {
                    r.on_disabled_hover_text(s.autostart_needs_install);
                    ui.label(
                        RichText::new(s.autostart_needs_install)
                            .color(GRAY)
                            .size(12.0),
                    );
                } else if auto.busy {
                    ui.spinner();
                } else if auto.disabled_by_windows {
                    ui.label(
                        RichText::new(s.autostart_disabled_by_windows)
                            .color(YELLOW)
                            .size(12.0),
                    );
                }
            });

            let mut v = snap.settings.run_as_admin;
            if ui.checkbox(&mut v, s.run_as_admin_always).changed() {
                patch(SettingsPatch {
                    run_as_admin: Some(v),
                    ..Default::default()
                });
            }
            let mut v = snap.settings.auto_update_check;
            if ui.checkbox(&mut v, s.auto_update).changed() {
                patch(SettingsPatch {
                    auto_update_check: Some(v),
                    ..Default::default()
                });
            }
        });
    }

    /// "เกี่ยวกับ": เวอร์ชัน, ลิงก์ GitHub, สถานะอัปเดต (ติดตั้งเฉพาะเมื่อผู้ใช้กด)
    fn about_card(&self, ui: &mut egui::Ui, snap: &Snapshot) {
        let s = i18n::t();
        let u = &snap.update;
        let cmd = |c| self.ctl.action(LocalAction::Command(c));
        card(ui, |ui| {
            ui.label(RichText::new(s.about).size(16.0).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(fill(s.about_version, &snap.app_version));
                ui.label(RichText::new("·").color(GRAY));
                ui.hyperlink_to(s.github_link, GITHUB_URL);
            });
            if u.working {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(s.update_working);
                });
            } else if let Some(v) = &u.available {
                ui.label(
                    RichText::new(fill(s.update_available, v))
                        .color(GREEN)
                        .strong(),
                );
                if u.portable {
                    ui.label(RichText::new(s.update_portable_hint).color(GRAY).size(12.0));
                }
                ui.horizontal(|ui| {
                    if u.portable {
                        if ui.button(s.update_release_page).clicked() {
                            cmd(AppCommand::OpenReleasePage);
                        }
                    } else {
                        if ui
                            .button(RichText::new(s.update_install).strong())
                            .clicked()
                        {
                            cmd(AppCommand::InstallUpdate);
                        }
                        if ui.button(s.update_release_page).clicked() {
                            cmd(AppCommand::OpenReleasePage);
                        }
                    }
                    if ui.button(s.update_skip).clicked() {
                        self.ctl.action(LocalAction::SkipUpdate);
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    if u.checking {
                        ui.spinner();
                        ui.label(s.update_checking);
                    } else {
                        if ui.button(s.check_update).clicked() {
                            cmd(AppCommand::CheckUpdate);
                        }
                        if u.checked && u.error.is_none() {
                            ui.label(RichText::new(s.update_latest).color(GRAY));
                        }
                    }
                });
            }
            if let Some(e) = &u.error {
                ui.label(RichText::new(e).color(YELLOW).size(12.0));
            }
        });
    }

    fn footer(&self, ui: &mut egui::Ui) {
        let s = i18n::t();
        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(s.tray_hint).color(GRAY).size(12.0));
            if ui.button(RichText::new(s.quit).color(RED)).clicked() {
                self.ctl.quit();
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some((id, name)) = self.confirm_remove.clone() else {
            return;
        };
        let s = i18n::t();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("confirm-remove")).show(ctx, |ui| {
            ui.set_width(280.0);
            ui.label(RichText::new(fill(s.confirm_remove, &name)).size(16.0));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new(s.confirm_yes).color(RED).strong())
                    .clicked()
                {
                    self.ctl.remove_device(&id);
                    close = true;
                }
                if ui.button(s.cancel).clicked() {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            self.confirm_remove = None;
        }
    }

    /// ติดต่อ Main ไม่ได้ → แสดงข้อความแล้วปิดหน้าต่างเอง
    fn lost_view(&mut self, ui: &mut egui::Ui) {
        let since = *self.lost_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= LOST_CLOSE_AFTER {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            ui.ctx()
                .request_repaint_after(LOST_CLOSE_AFTER.saturating_sub(since.elapsed()));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new(i18n::t().lost_main).color(RED).size(16.0));
            });
        });
    }
}

impl eframe::App for QtApp {
    /// ถูกเรียกทุก pass แม้หน้าต่างถูกย่อ (ตอนนั้น eframe ไม่เรียก `ui`)
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // ย่อหน้าต่าง = ปิดโปรเซสนี้ (โปรแกรมหลักยังอยู่ที่ tray) เพื่อคืน RAM ทั้งหมด
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.ctl.lost() {
            self.lost_view(ui);
            return;
        }
        // timer เดียวของ GUI: อัปเดตเวลา "ใช้ล่าสุด" (state เปลี่ยน → long-poll สั่ง repaint เอง)
        ui.ctx().request_repaint_after(NET_REFRESH_INTERVAL);
        let Some(snap) = self.ctl.snapshot() else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.spinner();
                    ui.label(RichText::new(i18n::t().connecting_main).color(GRAY));
                });
            });
            return;
        };

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    self.header(ui, &snap);
                    self.mode_row(ui, &snap);
                    self.notice(ui, &snap);
                    self.paused_banner(ui, &snap);
                    self.connect_card(ui, &snap);
                    self.devices_card(ui, &snap);
                    self.settings_card(ui, &snap);
                    self.about_card(ui, &snap);
                    self.footer(ui);
                });
        });
        let ctx = ui.ctx().clone();
        self.confirm_dialog(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time() {
        assert_eq!(ago(1000, 990), "เมื่อสักครู่");
        assert_eq!(ago(1000, 1000 - 5 * 60), "5 นาทีที่แล้ว");
        assert_eq!(ago(100_000, 100_000 - 7200), "2 ชั่วโมงที่แล้ว");
        assert_eq!(ago(1_000_000, 1_000_000 - 3 * 86_400), "3 วันที่แล้ว");
        assert_eq!(ago(0, 50), "เมื่อสักครู่");
    }
}
