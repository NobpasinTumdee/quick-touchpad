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

    /// `{}` = เวอร์ชัน, `{}` = โหมด
    pub tray_version_line: &'static str,
    pub tray_devices: &'static str,
    pub tray_no_devices: &'static str,
    pub tray_unpair: &'static str,
    pub tray_pair_new: &'static str,
    pub tray_copy_link: &'static str,
    pub tray_pause: &'static str,
    pub tray_settings: &'static str,
    pub tray_tooltip_paused: &'static str,
    pub allow_keyboard: &'static str,
    pub autostart: &'static str,
    pub autostart_needs_install: &'static str,
    pub autostart_disabled_by_windows: &'static str,
    /// `{}` = รายละเอียด
    pub autostart_failed: &'static str,
    pub run_as_admin_always: &'static str,
    pub auto_update: &'static str,
    pub check_update: &'static str,
    /// `{}` = เวอร์ชันใหม่
    pub update_to: &'static str,
    /// `{}` = ชื่ออุปกรณ์
    pub unpair_confirm: &'static str,
    /// `{}` = ชื่ออุปกรณ์
    pub balloon_paired: &'static str,
    /// `{}` = ชื่ออุปกรณ์
    pub balloon_listening: &'static str,
    /// `{}` = เวอร์ชันใหม่
    pub balloon_update: &'static str,
    pub paused_banner: &'static str,
    pub resume: &'static str,
    pub pairing_open_hint: &'static str,
    pub public_network_warning: &'static str,
    pub dhcp_warning: &'static str,
    pub dhcp_help: &'static str,
    /// `{}` = ชื่อเครื่อง.local
    pub mdns_label: &'static str,
    pub about: &'static str,
    /// `{}` = เวอร์ชัน
    pub about_version: &'static str,
    pub github_link: &'static str,
    pub update_checking: &'static str,
    pub update_latest: &'static str,
    /// `{}` = รายละเอียด
    pub update_check_failed: &'static str,
    /// `{}` = เวอร์ชันใหม่
    pub update_available: &'static str,
    pub update_install: &'static str,
    pub update_skip: &'static str,
    pub update_release_page: &'static str,
    pub update_portable_hint: &'static str,
    pub update_working: &'static str,
    /// `{}` = รายละเอียด
    pub update_failed: &'static str,
    pub update_cancelled: &'static str,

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
    tray_status: "เชื่อมต่อ {} เครื่อง · ฟังเสียง {}",
    tray_tooltip: "Quick Touchpad — เชื่อมต่อ {} เครื่อง",
    tray_allow_audio: "อนุญาตให้มือถือฟังเสียง",
    tray_version_line: "Quick Touchpad v{} · {}",
    tray_devices: "อุปกรณ์",
    tray_no_devices: "(ยังไม่ได้จับคู่)",
    tray_unpair: "ยกเลิกการจับคู่…",
    tray_pair_new: "จับคู่อุปกรณ์ใหม่…",
    tray_copy_link: "คัดลอกลิงก์สำหรับ bookmark",
    tray_pause: "หยุดรับคำสั่งชั่วคราว",
    tray_settings: "ตั้งค่า",
    tray_tooltip_paused: "Quick Touchpad — หยุดรับคำสั่งชั่วคราว",
    allow_keyboard: "อนุญาตคีย์บอร์ดจากมือถือ",
    autostart: "เปิดพร้อม Windows",
    autostart_needs_install: "ติดตั้งโปรแกรมก่อนจึงจะใช้ได้",
    autostart_disabled_by_windows: "ถูกปิดไว้ใน Settings ของ Windows",
    autostart_failed: "ตั้งค่าเปิดพร้อม Windows ไม่สำเร็จ: {}",
    run_as_admin_always: "เปิดแบบผู้ดูแลระบบทุกครั้ง",
    auto_update: "ตรวจหาอัปเดตอัตโนมัติ",
    check_update: "ตรวจหาอัปเดต…",
    update_to: "⬆ อัปเดตเป็น v{}",
    unpair_confirm: "ยกเลิกการจับคู่ \"{}\"?\n\nมือถือเครื่องนี้จะควบคุม PC ไม่ได้จนกว่าจะจับคู่ใหม่",
    balloon_paired: "จับคู่ {} แล้ว",
    balloon_listening: "{} กำลังฟังเสียงจาก PC",
    balloon_update: "มีเวอร์ชันใหม่ v{} — คลิกขวาที่ไอคอนเพื่ออัปเดต",
    paused_banner: "หยุดรับคำสั่งชั่วคราว — มือถือควบคุม PC ไม่ได้จนกว่าจะเลิกหยุด",
    resume: "เลิกหยุด",
    pairing_open_hint: "สแกน QR นี้ด้วยกล้องมือถือ (ปลอดภัยกว่า) หรือเปิด URL แล้วใส่ PIN — รับการจับคู่เฉพาะตอนหน้าต่างนี้เปิดอยู่",
    public_network_warning: "เครือข่ายนี้ถูกตั้งเป็น \"สาธารณะ\" — Windows Firewall อาจบล็อกมือถือ ใช้กับเครือข่ายที่ไว้ใจเท่านั้น และตั้งเป็น \"ส่วนตัว\" ได้ที่ Settings › Network & internet",
    dhcp_warning: "IP นี้อาจเปลี่ยนเมื่อรีสตาร์ท router ถ้าเปลี่ยน bookmark จะใช้ไม่ได้และต้องจับคู่ใหม่ แนะนำให้ตั้ง DHCP reservation",
    dhcp_help: "วิธีตั้ง DHCP reservation",
    mdns_label: "{} (ทดลอง)",
    about: "เกี่ยวกับ",
    about_version: "เวอร์ชัน {}",
    github_link: "หน้าโปรเจกต์บน GitHub",
    update_checking: "กำลังตรวจหาอัปเดต…",
    update_latest: "เป็นเวอร์ชันล่าสุดแล้ว",
    update_check_failed: "ตรวจหาอัปเดตไม่ได้: {}",
    update_available: "มีเวอร์ชันใหม่ v{}",
    update_install: "อัปเดตเลย",
    update_skip: "ข้ามเวอร์ชันนี้",
    update_release_page: "เปิดหน้าดาวน์โหลด",
    update_portable_hint: "รุ่น portable อัปเดตเองไม่ได้ — ดาวน์โหลดไฟล์ใหม่จากหน้า release",
    update_working: "กำลังดาวน์โหลดและตรวจลายเซ็น…",
    update_failed: "อัปเดตไม่สำเร็จ: {} — ยังใช้เวอร์ชันเดิมอยู่",
    update_cancelled: "ยกเลิกการอัปเดตแล้ว — ยังใช้เวอร์ชันเดิมอยู่",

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
    tray_version_line: "Quick Touchpad v{} · {}",
    tray_devices: "Devices",
    tray_no_devices: "(none paired)",
    tray_unpair: "Unpair…",
    tray_pair_new: "Pair a new device…",
    tray_copy_link: "Copy bookmark link",
    tray_pause: "Pause input",
    tray_settings: "Settings",
    tray_tooltip_paused: "Quick Touchpad — input paused",
    allow_keyboard: "Allow keyboard from phones",
    autostart: "Start with Windows",
    autostart_needs_install: "Install the app first to use this",
    autostart_disabled_by_windows: "Turned off in Windows Settings",
    autostart_failed: "Could not change start with Windows: {}",
    run_as_admin_always: "Always run as administrator",
    auto_update: "Check for updates automatically",
    check_update: "Check for updates…",
    update_to: "⬆ Update to v{}",
    unpair_confirm: "Unpair \"{}\"?\n\nThis phone will not be able to control the PC until it is paired again.",
    balloon_paired: "{} is paired",
    balloon_listening: "{} is listening to PC audio",
    balloon_update: "Version {} is available — right-click the tray icon to update",
    paused_banner: "Input is paused — phones cannot control the PC until you resume",
    resume: "Resume",
    pairing_open_hint: "Scan this QR code with the phone camera (safer), or open the URL and enter the PIN — pairing only works while this window is open",
    public_network_warning: "This network is set to \"Public\" — Windows Firewall may block phones. Only use trusted networks, and switch it to \"Private\" in Settings › Network & internet",
    dhcp_warning: "This IP may change when the router restarts. If it does, the bookmark stops working and the phone must pair again. Setting a DHCP reservation is recommended",
    dhcp_help: "How to set a DHCP reservation",
    mdns_label: "{} (experimental)",
    about: "About",
    about_version: "Version {}",
    github_link: "Project page on GitHub",
    update_checking: "Checking for updates…",
    update_latest: "You have the latest version",
    update_check_failed: "Could not check for updates: {}",
    update_available: "Version {} is available",
    update_install: "Update now",
    update_skip: "Skip this version",
    update_release_page: "Open download page",
    update_portable_hint: "The portable build cannot update itself — download the new file from the release page",
    update_working: "Downloading and verifying the signature…",
    update_failed: "Update failed: {} — still running the current version",
    update_cancelled: "Update cancelled — still running the current version",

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
