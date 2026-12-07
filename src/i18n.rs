//! ข้อความ UI ทั้งหมดของฝั่ง PC (GUI + headless + ชื่ออุปกรณ์เริ่มต้น)
//!
//! - ภาษาไทยเป็นค่าเริ่มต้น ภาษาอังกฤษเตรียมไว้แล้ว (ยังไม่มีปุ่มสลับ — ดู roadmap)
//! - ข้อความที่มีตัวแปรใช้ `{}` เป็นตัวแทน แล้วเติมด้วย [`fill`]
//! - เพิ่มข้อความใหม่: เพิ่ม field ใน [`Strings`] แล้วใส่ค่าทั้งใน [`TH`] และ [`EN`]
//!   (คอมไพเลอร์จะบังคับให้ใส่ครบทั้งสองภาษา)

/// ภาษาที่รองรับ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Th,
    En,
}

/// ชุดข้อความของหนึ่งภาษา
pub struct Strings {
    pub server_starting: &'static str,
    pub server_running: &'static str,
    /// `{}` = port
    pub server_port_in_use: &'static str,
    /// `{}` = รายละเอียด error
    pub server_error: &'static str,

    pub connect_title: &'static str,
    pub pin_label: &'static str,
    pub pin_locked: &'static str,
    pub new_pin: &'static str,
    pub copy: &'static str,
    pub copied: &'static str,
    pub network_label: &'static str,
    pub vpn_tag: &'static str,
    pub no_network: &'static str,
    pub instructions: &'static str,

    pub devices_title: &'static str,
    pub no_devices: &'static str,
    pub online: &'static str,
    pub offline: &'static str,
    /// `{}` = เวลาแบบ "5 นาทีที่แล้ว"
    pub last_used: &'static str,
    pub just_now: &'static str,
    /// `{}` = จำนวน
    pub minutes_ago: &'static str,
    /// `{}` = จำนวน
    pub hours_ago: &'static str,
    /// `{}` = จำนวน
    pub days_ago: &'static str,
    pub remove: &'static str,
    /// `{}` = ชื่ออุปกรณ์
    pub confirm_remove: &'static str,
    pub confirm_yes: &'static str,
    pub cancel: &'static str,

    /// `{}` = path ของไฟล์สำรอง
    pub store_reset: &'static str,
    /// `{}` = รายละเอียด error
    pub store_save_failed: &'static str,

    /// ชื่ออุปกรณ์เมื่อดูจาก User-Agent ไม่ออก
    pub default_device_name: &'static str,

    pub mode_admin: &'static str,
    pub mode_normal: &'static str,
    pub mode_normal_hint: &'static str,
    pub restart_elevated: &'static str,
    pub run_as_admin: &'static str,
    pub elevation_cancelled: &'static str,
    /// `{}` = รายละเอียด error
    pub elevation_failed: &'static str,

    pub settings_title: &'static str,
    pub allow_audio: &'static str,
    pub listening: &'static str,
    pub quit: &'static str,
    pub tray_hint: &'static str,
    pub connecting_main: &'static str,
    pub lost_main: &'static str,
    /// `{}` = รายละเอียด error
    pub window_failed: &'static str,

    pub tray_open: &'static str,
    /// `{}` = จำนวนที่เชื่อมต่อ, `{}` = จำนวนที่ฟังเสียง (เติมด้วย `fill` สองครั้ง)
    pub tray_status: &'static str,
    /// `{}` = จำนวนที่เชื่อมต่อ
    pub tray_tooltip: &'static str,
    pub tray_allow_audio: &'static str,
    pub tray_balloon: &'static str,

    /// `{}` = URL
    pub headless_url: &'static str,
    /// `{}` = PIN
    pub headless_pin: &'static str,
    /// `{}` = URL พร้อม PIN (สำหรับทำ QR เอง)
    pub headless_qr_url: &'static str,
    pub headless_dry_run: &'static str,
    pub headless_no_network: &'static str,
}

/// ภาษาไทย (ค่าเริ่มต้น)
pub const TH: Strings = Strings {
    server_starting: "กำลังเริ่มเซิร์ฟเวอร์…",
    server_running: "พร้อมใช้งาน",
    server_port_in_use: "พอร์ต {} ถูกใช้อยู่ — โปรแกรมอาจเปิดอยู่แล้ว",
    server_error: "เซิร์ฟเวอร์ทำงานไม่ได้: {}",

    connect_title: "เชื่อมต่อมือถือ",
    pin_label: "PIN",
    pin_locked: "ใส่ PIN ผิดหลายครั้ง — กดสร้าง PIN ใหม่",
    new_pin: "สร้าง PIN ใหม่",
    copy: "คัดลอก",
    copied: "คัดลอกแล้ว",
    network_label: "เครือข่าย",
    vpn_tag: "VPN",
    no_network: "ไม่พบเครือข่าย — ต่อ Wi-Fi หรือ LAN ก่อน",
    instructions: "1) มือถือต่อ Wi-Fi/VPN เดียวกับ PC  2) สแกน QR หรือเปิด URL แล้วใส่ PIN",

    devices_title: "อุปกรณ์ที่จับคู่แล้ว",
    no_devices: "ยังไม่มีอุปกรณ์ที่จับคู่",
    online: "ออนไลน์",
    offline: "ออฟไลน์",
    last_used: "ใช้ล่าสุด {}",
    just_now: "เมื่อสักครู่",
    minutes_ago: "{} นาทีที่แล้ว",
    hours_ago: "{} ชั่วโมงที่แล้ว",
    days_ago: "{} วันที่แล้ว",
    remove: "ลบ",
    confirm_remove: "ลบ \"{}\" ใช่ไหม?",
    confirm_yes: "ลบเลย",
    cancel: "ยกเลิก",

    store_reset: "ไฟล์ข้อมูลเสีย — สำรองไว้ที่ {} แล้วเริ่มใหม่",
    store_save_failed: "บันทึกข้อมูลไม่ได้: {}",

    default_device_name: "มือถือ",

    mode_admin: "โหมด Admin",
    mode_normal: "โหมดปกติ",
    mode_normal_hint: "โหมดปกติคลิกหน้าต่างที่รันแบบผู้ดูแลระบบ (เช่น Task Manager) ไม่ได้",
    restart_elevated: "เปิดใหม่แบบผู้ดูแลระบบ",
    run_as_admin: "เปิดแบบผู้ดูแลระบบทุกครั้ง",
    elevation_cancelled: "ยกเลิกแล้ว — ยังทำงานในโหมดปกติ",
    elevation_failed: "เปิดแบบผู้ดูแลระบบไม่ได้: {}",

    settings_title: "ตั้งค่า",
    allow_audio: "อนุญาตให้มือถือฟังเสียงจาก PC",
    listening: "กำลังฟังเสียง",
    quit: "ออกจากโปรแกรม",
    tray_hint: "ย่อหรือปิดหน้าต่างแล้ว โปรแกรมยังทำงานอยู่ที่ tray",
    connecting_main: "กำลังเชื่อมต่อกับโปรแกรมหลัก…",
    lost_main: "ติดต่อโปรแกรมหลักไม่ได้ — กำลังปิดหน้าต่าง",
    window_failed: "เปิดหน้าต่างไม่ได้: {}\n\nโปรแกรมยังทำงานอยู่ที่ tray",

    tray_open: "เปิดหน้าต่าง",
    tray_status: "เชื่อมต่อ {} เครื่อง · ฟังเสียง {} เครื่อง",
    tray_tooltip: "Quick Touchpad — เชื่อมต่อ {} เครื่อง",
    tray_allow_audio: "อนุญาตให้มือถือฟังเสียง",
    tray_balloon: "Quick Touchpad ยังทำงานอยู่ที่ tray — คลิกไอคอนเพื่อเปิด",

    headless_url: "URL : {}",
    headless_pin: "PIN : {}",
    headless_qr_url: "QR  : {}",
    headless_dry_run: "(dry-run: จะไม่ขยับเมาส์จริง แค่ log)",
    headless_no_network: "ไม่พบ IPv4 ของเครื่อง — ต่อ Wi-Fi หรือ LAN ก่อน",
};

/// English (prepared for the future language switch)
pub const EN: Strings = Strings {
    server_starting: "Starting server…",
    server_running: "Ready",
    server_port_in_use: "Port {} is already in use — the app may already be running",
    server_error: "Server error: {}",

    connect_title: "Connect a phone",
    pin_label: "PIN",
    pin_locked: "Too many wrong PINs — press New PIN",
    new_pin: "New PIN",
    copy: "Copy",
    copied: "Copied",
    network_label: "Network",
    vpn_tag: "VPN",
    no_network: "No network found — connect to Wi-Fi or LAN first",
    instructions: "1) Put the phone on the same Wi-Fi/VPN as this PC  2) Scan the QR or open the URL and enter the PIN",

    devices_title: "Paired devices",
    no_devices: "No paired devices yet",
    online: "Online",
    offline: "Offline",
    last_used: "Last used {}",
    just_now: "just now",
    minutes_ago: "{} min ago",
    hours_ago: "{} h ago",
    days_ago: "{} days ago",
    remove: "Remove",
    confirm_remove: "Remove \"{}\"?",
    confirm_yes: "Remove",
    cancel: "Cancel",

    store_reset: "Data file was corrupted — backed up to {} and started fresh",
    store_save_failed: "Could not save data: {}",

    default_device_name: "Phone",

    mode_admin: "Admin mode",
    mode_normal: "Normal mode",
    mode_normal_hint: "Normal mode cannot click windows that run as administrator (e.g. Task Manager)",
    restart_elevated: "Restart as administrator",
    run_as_admin: "Always run as administrator",
    elevation_cancelled: "Cancelled — still running in normal mode",
    elevation_failed: "Could not restart as administrator: {}",

    settings_title: "Settings",
    allow_audio: "Allow phones to listen to PC audio",
    listening: "Listening to audio",
    quit: "Quit",
    tray_hint: "Minimizing or closing the window keeps the app running in the tray",
    connecting_main: "Connecting to the main program…",
    lost_main: "Lost contact with the main program — closing the window",
    window_failed: "Could not open the window: {}\n\nThe app is still running in the tray",

    tray_open: "Open window",
    tray_status: "{} connected · {} listening",
    tray_tooltip: "Quick Touchpad — {} connected",
    tray_allow_audio: "Allow phones to listen to audio",
    tray_balloon: "Quick Touchpad is still running in the tray — click the icon to open it",

    headless_url: "URL : {}",
    headless_pin: "PIN : {}",
    headless_qr_url: "QR  : {}",
    headless_dry_run: "(dry-run: the mouse will not move, events are only logged)",
    headless_no_network: "No IPv4 address found — connect to Wi-Fi or LAN first",
};

/// ชุดข้อความของภาษาที่เลือก
pub fn strings(lang: Lang) -> &'static Strings {
    match lang {
        Lang::Th => &TH,
        Lang::En => &EN,
    }
}

/// ชุดข้อความของภาษาเริ่มต้น (ไทย) — ตอนนี้ยังไม่มีการตั้งค่าภาษา
pub fn t() -> &'static Strings {
    strings(Lang::default())
}

/// แทน `{}` ตัวแรกใน `template` ด้วย `arg`
pub fn fill(template: &str, arg: impl std::fmt::Display) -> String {
    template.replacen("{}", &arg.to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_first_placeholder() {
        assert_eq!(
            fill(TH.server_port_in_use, 47888),
            "พอร์ต 47888 ถูกใช้อยู่ — โปรแกรมอาจเปิดอยู่แล้ว"
        );
        assert_eq!(fill("no placeholder", 1), "no placeholder");
    }

    #[test]
    fn default_is_thai() {
        assert_eq!(t().connect_title, "เชื่อมต่อมือถือ");
        assert_eq!(strings(Lang::En).connect_title, "Connect a phone");
    }
}
