//! ไอคอนที่ tray — เขียนด้วย Win32 ตรงๆ ผ่าน `windows-sys` (เบาที่สุด ไม่มี dependency เพิ่ม)
//!
//! - เจ้าของไอคอนคือ hidden top-level window (ไม่ใช่ message-only เพราะต้องรับ broadcast
//!   `TaskbarCreated` ตอน Explorer restart แล้วเพิ่มไอคอนกลับเอง)
//! - main thread รัน `GetMessageW` loop ([`Tray::run`]); thread อื่นส่งงานเข้ามาด้วย [`TrayPoster`]
//!   (`PostMessageW` — ปลอดภัยข้าม thread)
//! - window procedure แค่เก็บ event ลงคิวของ thread; handler ถูกเรียกนอก window procedure
//!   (ไม่มี re-entrancy แม้ handler จะเปิดเมนูซึ่งมี modal loop ของตัวเอง)

#![cfg(windows)]

use crate::control::AppCommand;
use crate::win::{copy_wide, wide};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageW, GetSystemMetrics, HICON, HMENU, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, PostMessageW,
    RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPED,
};

/// ไอคอนหลายขนาด (สร้างด้วย `scripts/make-icon.ps1`)
const ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");
const CLASS_NAME: &str = "QuickTouchpadTray";
const ICON_ID: u32 = 1;

const WM_TRAY: u32 = WM_APP + 1;
const WM_APP_COMMAND: u32 = WM_APP + 2;
const WM_APP_WINDOW_EXITED: u32 = WM_APP + 3;
const WM_APP_STATE: u32 = WM_APP + 4;

/// สิ่งที่ handler ของ [`Tray::run`] ได้รับ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// คลิกซ้าย / ดับเบิลคลิกที่ไอคอน
    Click,
    /// คลิกขวาที่ไอคอน (handler เปิดเมนูด้วย [`Tray::popup_menu`])
    MenuRequested,
    /// คำสั่งจาก server (`/local/*`)
    Command(AppCommand),
    /// โปรเซส Window ปิดลง
    WindowExited,
    /// state ของโปรแกรมเปลี่ยน (อัปเดต tooltip)
    StateChanged,
}

/// รายการในเมนูคลิกขวา
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    /// รายการปกติ (`bold` = ค่า default ของเมนู แสดงตัวหนา)
    Action {
        id: u32,
        text: String,
        bold: bool,
    },
    /// มีเครื่องหมายถูกหน้ารายการ (`enabled: false` = สีเทา กดไม่ได้)
    Check {
        id: u32,
        text: String,
        checked: bool,
        enabled: bool,
    },
    /// ข้อความ (กดไม่ได้)
    Label(String),
    /// เมนูย่อย ▸
    Submenu(String, Vec<MenuItem>),
    Separator,
}

/// ส่งงานเข้า tray loop จาก thread ใดก็ได้
#[derive(Clone)]
pub struct TrayPoster {
    hwnd: isize,
    state_pending: Arc<AtomicBool>,
}

impl TrayPoster {
    fn post(&self, msg: u32, wparam: usize) -> bool {
        // SAFETY: PostMessageW ปลอดภัยข้าม thread; hwnd ที่ถูกทำลายแล้วแค่ทำให้ส่งไม่สำเร็จ
        unsafe { PostMessageW(self.hwnd as HWND, msg, wparam, 0) != 0 }
    }

    pub fn command(&self, c: AppCommand) {
        let code = match c {
            AppCommand::ShowWindow => 0,
            AppCommand::RestartElevated => 1,
            AppCommand::Quit => 2,
            AppCommand::SetAutostart(false) => 3,
            AppCommand::SetAutostart(true) => 4,
            AppCommand::RefreshAutostart => 5,
            AppCommand::CheckUpdate => 6,
            AppCommand::InstallUpdate => 7,
            AppCommand::OpenReleasePage => 8,
        };
        self.post(WM_APP_COMMAND, code);
    }

    pub fn window_exited(&self) {
        self.post(WM_APP_WINDOW_EXITED, 0);
    }

    /// รวมการแจ้งที่ถี่ๆ ให้เหลือข้อความเดียวในคิว
    pub fn state_changed(&self) {
        if !self.state_pending.swap(true, Ordering::AcqRel) && !self.post(WM_APP_STATE, 0) {
            self.state_pending.store(false, Ordering::Release);
        }
    }
}

thread_local! {
    static EVENTS: RefCell<VecDeque<RawEvent>> = const { RefCell::new(VecDeque::new()) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

#[derive(Debug, Clone, Copy)]
enum RawEvent {
    Event(TrayEvent),
    TaskbarCreated,
}

fn push(ev: RawEvent) {
    EVENTS.with(|q| q.borrow_mut().push_back(ev));
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => match (lparam & 0xFFFF) as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => push(RawEvent::Event(TrayEvent::Click)),
            WM_RBUTTONUP => push(RawEvent::Event(TrayEvent::MenuRequested)),
            _ => {}
        },
        WM_APP_COMMAND => {
            let c = match wparam {
                0 => AppCommand::ShowWindow,
                1 => AppCommand::RestartElevated,
                3 => AppCommand::SetAutostart(false),
                4 => AppCommand::SetAutostart(true),
                5 => AppCommand::RefreshAutostart,
                6 => AppCommand::CheckUpdate,
                7 => AppCommand::InstallUpdate,
                8 => AppCommand::OpenReleasePage,
                _ => AppCommand::Quit,
            };
            push(RawEvent::Event(TrayEvent::Command(c)));
        }
        WM_APP_WINDOW_EXITED => push(RawEvent::Event(TrayEvent::WindowExited)),
        WM_APP_STATE => push(RawEvent::Event(TrayEvent::StateChanged)),
        m if m != 0 && m == TASKBAR_CREATED.with(Cell::get) => push(RawEvent::TaskbarCreated),
        // SAFETY: ส่งต่อข้อความอื่นให้ระบบตามปกติ
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    0
}

/// เลือกภาพใน .ico ที่เล็กที่สุดที่ ≥ `size` (ไม่มี → ใหญ่ที่สุด) — คืน (ขนาด, bytes ของภาพ)
pub fn pick_icon(ico: &[u8], size: u32) -> Option<(u32, &[u8])> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(ico.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(ico.get(i..i + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..u16_at(4)? as usize {
        let e = 6 + i * 16;
        let w = match *ico.get(e)? {
            0 => 256,
            w => u32::from(w),
        };
        let len = u32_at(e + 8)? as usize;
        let off = u32_at(e + 12)? as usize;
        let data = ico.get(off..off.checked_add(len)?)?;
        best = match best {
            None => Some((w, data)),
            Some((bw, _)) if (bw < size && w > bw) || (w >= size && w < bw) => Some((w, data)),
            keep => keep,
        };
    }
    best
}

fn load_icon() -> HICON {
    // SAFETY: GetSystemMetrics ไม่มีผลข้างเคียง
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 256) as u32;
    let Some((_, data)) = pick_icon(ICON_ICO, size) else {
        return std::ptr::null_mut();
    };
    // SAFETY: data คือภาพ PNG/DIB หนึ่งภาพจาก .ico (รูปแบบที่ฟังก์ชันนี้รับ) และมีชีวิตตลอดการเรียก
    unsafe {
        CreateIconFromResourceEx(
            data.as_ptr(),
            data.len() as u32,
            1,
            0x0003_0000,
            size as i32,
            size as i32,
            LR_DEFAULTCOLOR,
        )
    }
}

/// สร้าง HMENU จากรายการ (รวมเมนูย่อย) — null ถ้าสร้างไม่ได้
///
/// SAFETY: เรียกบน thread ของ tray; ผู้เรียกต้อง `DestroyMenu` ผลลัพธ์
unsafe fn build_menu(items: &[MenuItem]) -> HMENU {
    // SAFETY: ดูเงื่อนไขของฟังก์ชัน; สตริงมีชีวิตจนกว่า AppendMenuW จะคัดลอกไป
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return menu;
        }
        for item in items {
            match item {
                MenuItem::Action { id, text, bold } => {
                    let t = wide(text);
                    AppendMenuW(menu, MF_STRING, *id as usize, t.as_ptr());
                    if *bold {
                        SetMenuDefaultItem(menu, *id, 0);
                    }
                }
                MenuItem::Check {
                    id,
                    text,
                    checked,
                    enabled,
                } => {
                    let t = wide(text);
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    AppendMenuW(menu, flags, *id as usize, t.as_ptr());
                }
                MenuItem::Label(text) => {
                    let t = wide(text);
                    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, t.as_ptr());
                }
                MenuItem::Submenu(text, children) => {
                    let sub = build_menu(children);
                    if !sub.is_null() {
                        let t = wide(text);
                        AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, t.as_ptr());
                    }
                }
                MenuItem::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                }
            }
        }
        menu
    }
}

/// ไอคอนสีเทาจางสร้างจากไอคอนปกติตอนรัน (ไม่ต้องมีไฟล์ไอคอนแยก)
fn load_gray_icon() -> HICON {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};
    // SAFETY: GetSystemMetrics ไม่มีผลข้างเคียง
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 256) as u32;
    let Some((_, png)) = pick_icon(ICON_ICO, size) else {
        return std::ptr::null_mut();
    };
    let Ok(img) = eframe::icon_data::from_png_bytes(png) else {
        return std::ptr::null_mut();
    };
    let (w, h) = (img.width as i32, img.height as i32);
    if img.rgba.len() != (w * h * 4) as usize {
        return std::ptr::null_mut();
    }
    // SAFETY: สร้าง DIB 32-bit top-down ขนาด w×h แล้วเขียน BGRA ลงไปไม่เกินขนาด; ลบ bitmap หลังสร้างไอคอน
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if color.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        let out = std::slice::from_raw_parts_mut(bits.cast::<u8>(), img.rgba.len());
        for (src, dst) in img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0)
        {
            let luma =
                (u32::from(src[0]) * 30 + u32::from(src[1]) * 59 + u32::from(src[2]) * 11) / 100;
            let g = (luma * 6 / 10 + 60).min(255) as u8;
            let a = (u32::from(src[3]) * 7 / 10) as u8;
            *dst = [g, g, g, a];
        }
        let mask_bytes = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
        let mask = CreateBitmap(w, h, 1, 1, mask_bytes.as_ptr().cast());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        if !mask.is_null() {
            DeleteObject(mask);
        }
        icon
    }
}

/// คัดลอกข้อความลง clipboard — `false` ถ้าไม่สำเร็จ
pub fn copy_to_clipboard(text: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    const CF_UNICODETEXT: u32 = 13;
    let w = wide(text);
    let bytes = w.len() * 2;
    // SAFETY: จองหน่วยความจำ global ขนาดพอดี คัดลอก UTF-16 (ปิดท้าย 0) แล้วยกให้ clipboard
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let mut ok = false;
        if EmptyClipboard() != 0 {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !h.is_null() {
                let p = GlobalLock(h);
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(w.as_ptr().cast::<u8>(), p.cast::<u8>(), bytes);
                    GlobalUnlock(h);
                    ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
                }
                if !ok {
                    windows_sys::Win32::Foundation::GlobalFree(h);
                }
            }
        }
        CloseClipboard();
        ok
    }
}

/// tray icon + hidden window (ใช้บน main thread เท่านั้น)
pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    /// ไอคอนสีเทา (สร้างเมื่อใช้ครั้งแรก)
    gray_icon: HICON,
    paused_icon: bool,
    tip: String,
    added: bool,
    quit: bool,
    state_pending: Arc<AtomicBool>,
}

impl Tray {
    /// สร้าง hidden window และเพิ่มไอคอนที่ tray
    pub fn new(tip: &str) -> std::io::Result<Self> {
        let class = wide(CLASS_NAME);
        // SAFETY: ลงทะเบียน class ด้วย wndproc ของเรา; ชื่อ class มีชีวิตตลอดการเรียก
        let hwnd = unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = hinstance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassExW(&wc); // ลงทะเบียนซ้ำ (เช่นในเทสต์) ล้มเหลวได้ ไม่เป็นไร
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let msg_name = wide("TaskbarCreated");
        // SAFETY: สตริงปิดท้ายด้วย 0; ChangeWindowMessageFilterEx จำเป็นตอน elevated
        // (Explorer มี integrity ต่ำกว่า ข้อความ broadcast จะถูก UIPI กรองทิ้ง)
        unsafe {
            let id = RegisterWindowMessageW(msg_name.as_ptr());
            TASKBAR_CREATED.with(|c| c.set(id));
            if id != 0 {
                ChangeWindowMessageFilterEx(hwnd, id, MSGFLT_ALLOW, std::ptr::null_mut());
            }
        }
        let mut tray = Self {
            hwnd,
            icon: load_icon(),
            gray_icon: std::ptr::null_mut(),
            paused_icon: false,
            tip: tip.to_string(),
            added: false,
            quit: false,
            state_pending: Arc::new(AtomicBool::new(false)),
        };
        tray.add();
        Ok(tray)
    }

    pub fn poster(&self) -> TrayPoster {
        TrayPoster {
            hwnd: self.hwnd as isize,
            state_pending: Arc::clone(&self.state_pending),
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        // SAFETY: struct เป็น POD ค่าศูนย์ใช้ได้
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd;
        d.uID = ICON_ID;
        d
    }

    /// เพิ่มไอคอน (ตอนเริ่ม และหลัง Explorer restart)
    fn add(&mut self) {
        let mut d = self.data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = if self.paused_icon && !self.gray_icon.is_null() {
            self.gray_icon
        } else {
            self.icon
        };
        copy_wide(&mut d.szTip, &self.tip);
        // SAFETY: d ถูกเติมครบตาม uFlags
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &d) } != 0;
        if !self.added {
            eprintln!("[tray] NIM_ADD failed");
        }
    }

    /// เปลี่ยน tooltip (ค่าเดิม → ไม่ทำอะไร)
    pub fn set_tooltip(&mut self, tip: &str) {
        if self.tip == tip {
            return;
        }
        self.tip = tip.to_string();
        let mut d = self.data();
        d.uFlags = NIF_TIP;
        copy_wide(&mut d.szTip, tip);
        // SAFETY: d ถูกเติมครบตาม uFlags
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// แสดง balloon / notification
    pub fn balloon(&self, title: &str, text: &str) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_INFO;
        // SAFETY: d ถูกเติมครบตาม uFlags
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// เปิดเมนูที่ตำแหน่งเมาส์ — คืน id ของรายการที่เลือก (เมนูสร้างใหม่ทุกครั้งจากสถานะล่าสุด)
    pub fn popup_menu(&self, items: &[MenuItem]) -> Option<u32> {
        // SAFETY: สร้าง/ใช้/ทำลายเมนูภายในฟังก์ชันนี้ (DestroyMenu ทำลายเมนูย่อยให้ด้วย)
        unsafe {
            let menu = build_menu(items);
            if menu.is_null() {
                return None;
            }
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            // quirk ของ Windows: ต้องเป็น foreground ก่อน ไม่งั้นคลิกที่อื่นแล้วเมนูไม่ปิด
            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            );
            // และต้องส่งข้อความหลอกหลังเมนูปิด (KB135788)
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            u32::try_from(chosen).ok().filter(|&id| id != 0)
        }
    }

    /// ไอคอนสีเทาตอน "หยุดรับคำสั่งชั่วคราว" (`false` = ไอคอนปกติ)
    pub fn set_paused_icon(&mut self, paused: bool) {
        if self.paused_icon == paused {
            return;
        }
        if paused && self.gray_icon.is_null() {
            self.gray_icon = load_gray_icon();
        }
        let icon = if paused && !self.gray_icon.is_null() {
            self.gray_icon
        } else {
            self.icon
        };
        self.paused_icon = paused;
        let mut d = self.data();
        d.uFlags = NIF_ICON;
        d.hIcon = icon;
        // SAFETY: d ถูกเติมครบตาม uFlags
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// กล่องยืนยัน ใช่/ไม่ (modal ต่อ hidden window ของ tray)
    pub fn confirm(&self, title: &str, text: &str) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
        };
        let (t, c) = (wide(text), wide(title));
        // SAFETY: สตริงปิดท้ายด้วย 0 และมีชีวิตตลอดการเรียก
        unsafe {
            SetForegroundWindow(self.hwnd);
            MessageBoxW(
                self.hwnd,
                t.as_ptr(),
                c.as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            ) == IDYES
        }
    }

    /// ให้ [`Tray::run`] จบหลัง handler ตัวปัจจุบัน
    pub fn quit(&mut self) {
        self.quit = true;
    }

    /// ลบไอคอนออกจาก tray (บังคับก่อนออก ไม่งั้นเหลือไอคอนผีจนกว่าจะเอาเมาส์ไปชี้)
    pub fn remove(&mut self) {
        if self.added {
            let d = self.data();
            // SAFETY: ระบุไอคอนด้วย hWnd + uID
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &d);
            }
            self.added = false;
        }
    }

    /// message loop ของ main thread — จบเมื่อ handler เรียก [`Tray::quit`]
    pub fn run(&mut self, mut handler: impl FnMut(&mut Tray, TrayEvent)) {
        // SAFETY: MSG เป็น POD; loop มาตรฐานของ Win32
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while !self.quit {
            let r = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if r == 0 || r == -1 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Some(ev) = EVENTS.with(|q| q.borrow_mut().pop_front()) {
                match ev {
                    RawEvent::TaskbarCreated => {
                        // Explorer restart: ไอคอนเดิมหายไปแล้ว — โหลดใหม่ (DPI อาจเปลี่ยน) แล้วเพิ่มกลับ
                        // ลบก่อนเสมอ (ถ้าไอคอนยังอยู่ NIM_ADD จะล้มเหลว แล้วตอนออกจะไม่ถูกลบ)
                        self.added = true;
                        self.remove();
                        let old = std::mem::replace(&mut self.icon, load_icon());
                        let old_gray = std::mem::replace(
                            &mut self.gray_icon,
                            if self.paused_icon {
                                load_gray_icon()
                            } else {
                                std::ptr::null_mut()
                            },
                        );
                        for old in [old, old_gray] {
                            if !old.is_null() {
                                // SAFETY: icon เก่าเป็นของเราและไม่ถูกใช้แล้ว
                                unsafe {
                                    DestroyIcon(old);
                                }
                            }
                        }
                        self.add();
                    }
                    RawEvent::Event(e) => {
                        if e == TrayEvent::StateChanged {
                            self.state_pending.store(false, Ordering::Release);
                        }
                        handler(self, e);
                    }
                }
                if self.quit {
                    break;
                }
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        // SAFETY: ทรัพยากรเป็นของเรา
        unsafe {
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
            if !self.gray_icon.is_null() {
                DestroyIcon(self.gray_icon);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_smallest_icon_at_least_requested() {
        let sizes = |s: u32| pick_icon(ICON_ICO, s).map(|(w, _)| w);
        assert_eq!(sizes(16), Some(16));
        assert_eq!(sizes(20), Some(20));
        assert_eq!(sizes(30), Some(32));
        assert_eq!(sizes(36), Some(40));
        assert_eq!(sizes(256), Some(256));
        assert_eq!(sizes(1000), Some(256), "ไม่มีขนาดที่ใหญ่พอ → ใหญ่ที่สุด");
        let (_, data) = pick_icon(ICON_ICO, 16).unwrap();
        assert_eq!(&data[..4], b"\x89PNG");
    }

    #[test]
    fn rejects_garbage() {
        assert!(pick_icon(b"", 16).is_none());
        assert!(pick_icon(b"\x00\x00\x02\x00\x01\x00", 16).is_none());
        // entry ชี้เกินไฟล์
        let mut ico = vec![0, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&100u32.to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        assert!(pick_icon(&ico, 16).is_none());
    }
}
