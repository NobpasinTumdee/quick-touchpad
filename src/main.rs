// release build ไม่มีหน้าต่าง console
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! จุดเริ่มของโปรแกรม — เลือกโหมดตาม argument:
//!
//! | โหมด | ทำอะไร |
//! |---|---|
//! | (ไม่มี argument) | **Main**: server + audio + tray, เปิดโปรเซส Window ตามต้องการ |
//! | `--window` | **Window**: หน้าต่าง egui คุยกับ Main ผ่าน `/local/*` |
//! | `--headless` | server + audio อย่างเดียว พิมพ์ URL/PIN ออก console (ไว้ทดสอบ) |

use quick_touchpad::audio::{self, AudioHub};
use quick_touchpad::control::{AppCommand, ENV_PORT, ENV_SECRET};
use quick_touchpad::server::{self, ServerCtx};
use quick_touchpad::state::{AppState, Notice, ServerStatus};
use quick_touchpad::{
    client, config, elevation, gui, i18n, input, netinfo, pairing, state, store, winproc,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HELP: &str = "\
Quick Touchpad — ใช้มือถือเป็น touchpad ของ PC

การใช้งาน: quick-touchpad [ตัวเลือก]

  (ไม่มีตัวเลือก)   เปิดโปรแกรม (ไอคอนที่ tray + หน้าต่าง)
  --minimized       เริ่มที่ tray โดยไม่เปิดหน้าต่าง
  --headless        รัน server อย่างเดียว ไม่มี tray/หน้าต่าง (พิมพ์ URL และ PIN ออก stdout)
  --dry-run         ไม่ขยับเมาส์จริง แค่ log event (ไว้ทดสอบ / debug — รวม --allow-local)
  --allow-local     ยอมให้เบราว์เซอร์บน PC เครื่องนี้เชื่อมต่อ/จับคู่ได้ (ไว้ทดสอบ — ปกติปิด)
  --wait-pid <pid>  รอโปรเซส <pid> ปิดก่อนเริ่ม (ใช้ภายในตอนเปิดใหม่แบบผู้ดูแลระบบ)
  --window          (ใช้ภายใน) หน้าต่างของโปรแกรม เปิดโดยโปรเซสหลักเท่านั้น
  --quit-running    สั่งโปรแกรมที่รันอยู่ให้ปิดอย่างนุ่มนวล แล้วรอจนปิดเสร็จ (ตัวติดตั้งใช้)
  -h, --help        แสดงข้อความนี้
";

/// เวลารอโปรเซสเดิมปิด และเวลาลอง bind พอร์ตซ้ำ หลังเปิดใหม่แบบผู้ดูแลระบบ
const RELAUNCH_WAIT: Duration = Duration::from_secs(5);
/// รอ server bind พอร์ตนานสุดเท่านี้ (นอกเหนือจาก bind_retry)
const SERVER_START_WAIT: Duration = Duration::from_secs(3);
/// ตอนออกจากโปรแกรม รอ WebSocket ปิดด้วย 1001 นานสุดเท่านี้
const SHUTDOWN_WAIT: Duration = Duration::from_millis(800);

#[derive(Debug, Default)]
struct Args {
    headless: bool,
    dry_run: bool,
    help: bool,
    window: bool,
    minimized: bool,
    allow_local: bool,
    wait_pid: Option<u32>,
    /// โหมดตัวช่วย (`--quit-running` / `--configure-autostart` / `--apply-update` / `--run-update` /
    /// `--uninstall-cleanup`) + argument ที่เหลือทั้งหมด
    helper: Option<(String, Vec<String>)>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--headless" => args.headless = true,
            "--dry-run" => args.dry_run = true,
            "--window" => args.window = true,
            "--minimized" => args.minimized = true,
            "--allow-local" => args.allow_local = true,
            "-h" | "--help" => args.help = true,
            "--quit-running"
            | "--uninstall-cleanup"
            | "--configure-autostart"
            | "--apply-update"
            | "--run-update" => {
                args.helper = Some((a.clone(), it.by_ref().collect()));
            }
            "--wait-pid" => {
                let pid = it.next().and_then(|v| v.parse().ok());
                args.wait_pid = Some(pid.ok_or("--wait-pid needs a process id")?);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(args)
}

impl Args {
    /// argument ที่ส่งต่อให้โปรเซสใหม่ตอนเปิดใหม่แบบผู้ดูแลระบบ
    fn relaunch_params(&self, keep_minimized: bool) -> String {
        let mut keep = Vec::new();
        if self.dry_run {
            keep.push("--dry-run");
        }
        if self.allow_local {
            keep.push("--allow-local");
        }
        if keep_minimized && self.minimized {
            keep.push("--minimized");
        }
        elevation::relaunch_args(&keep, std::process::id())
    }
}

/// release build เป็น GUI subsystem → ต่อ console ของ terminal ที่เรียกเรา (ถ้ามี) เพื่อให้ println ใช้ได้
fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: เรียก Win32 API ธรรมดา ไม่มี pointer; ล้มเหลว (เช่นมี console อยู่แล้ว) ก็ไม่เป็นไร
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// S11: โหลด DLL จาก System32 เท่านั้น (กัน DLL ปลอมที่วางไว้ข้าง exe / ใน Downloads)
/// — มีผลกับ DLL ที่โหลดทีหลัง (LoadLibrary) ไม่ใช่ static import ที่ loader โหลดไปแล้ว
fn harden_dll_search() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{
            LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
        };
        // SAFETY: เรียก Win32 API ธรรมดาตอนเริ่มโปรแกรม
        unsafe {
            SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        }
    }
}

fn main() {
    harden_dll_search();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            attach_parent_console();
            eprintln!("{e}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    if args.help {
        attach_parent_console();
        println!("{HELP}");
        return;
    }
    if let Some((mode, rest)) = &args.helper {
        std::process::exit(run_helper_mode(mode, rest));
    }
    if args.window {
        run_window();
        return;
    }
    // S25: ห้ามใครสลับ exe ระหว่างที่เรารัน (เราเปิดหน้าต่าง/ตัวเองใหม่จาก path นี้ — บางทีแบบ elevated)
    winproc::lock_own_exe();
    if args.headless {
        attach_parent_console();
    }

    if let Some(pid) = args.wait_pid {
        // เปิดใหม่แบบผู้ดูแลระบบ: รอตัวเดิมปิดก่อน (ไม่ปิดภายในเวลา → ลอง bind ซ้ำต่อใน server)
        elevation::wait_for_pid(pid, RELAUNCH_WAIT);
    }
    let bind_retry = if args.wait_pid.is_some() {
        RELAUNCH_WAIT
    } else {
        Duration::ZERO
    };

    let path = store::default_path();
    let loaded = store::load(&path);
    if let Some(backup) = &loaded.backup {
        eprintln!("{}", i18n::fill(i18n::t().store_reset, backup.display()));
    }
    let state = AppState::new(loaded, Some(path), state::computer_name());
    let backend = input::default_backend(args.dry_run);

    // "เปิดแบบผู้ดูแลระบบทุกครั้ง" (ไม่ทำซ้ำถ้าเราคือโปรเซสที่ถูก relaunch มาแล้ว — กันวนไม่รู้จบ)
    if !args.headless
        && args.wait_pid.is_none()
        && state.settings().run_as_admin
        && !state.is_elevated()
        && restart_elevated(&state, &args, true)
    {
        return;
    }

    if args.headless {
        run_headless(state, backend, &args, bind_retry);
    } else {
        run_main(state, backend, &args, bind_retry);
    }
}

/// โหมดตัวช่วยที่ไม่ใช่โปรแกรมหลัก (ไม่แตะ data.json, ไม่เปิด server) → exit code
fn run_helper_mode(mode: &str, rest: &[String]) -> i32 {
    use quick_touchpad::{autostart, instance, update};
    match mode {
        // ตัวติดตั้ง/ตัวถอนการติดตั้ง: ปิดตัวที่รันอยู่แบบนุ่มนวล (ไม่ kill — ไม่งั้นไอคอนผีค้างที่ tray)
        "--quit-running" => {
            if instance::quit_running(instance::QUIT_WAIT) {
                0
            } else {
                1
            }
        }
        "--uninstall-cleanup" => {
            #[cfg(windows)]
            autostart::uninstall_cleanup();
            0
        }
        "--configure-autostart" => autostart::run_helper(rest),
        "--apply-update" => update::run_apply(rest),
        "--run-update" => update::run_stage2(rest),
        _ => 2,
    }
}

/// เปิดตัวเองใหม่แบบผู้ดูแลระบบ — `true` = สำเร็จ (ผู้เรียกต้องปิดโปรแกรมนี้)
fn restart_elevated(state: &AppState, args: &Args, keep_minimized: bool) -> bool {
    match elevation::relaunch_elevated(&args.relaunch_params(keep_minimized)) {
        Ok(()) => true,
        Err(elevation::RelaunchError::Cancelled) => {
            state.set_notice(Notice::ElevationCancelled);
            false
        }
        Err(elevation::RelaunchError::Failed(e)) => {
            eprintln!("[elevation] {e}");
            state.set_notice(Notice::ElevationFailed(e));
            false
        }
    }
}

/// รอจน server เลิกอยู่ในสถานะ Starting (bind สำเร็จ/ล้มเหลว)
fn wait_for_server(state: &AppState, max: Duration) -> ServerStatus {
    let started = Instant::now();
    loop {
        let status = state.status();
        if status != ServerStatus::Starting || started.elapsed() >= max {
            return status;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---------------------------------------------------------------------------
// โปรเซส Window
// ---------------------------------------------------------------------------

fn run_window() {
    let secret = std::env::var(ENV_SECRET).ok().filter(|s| !s.is_empty());
    let port = std::env::var(ENV_PORT)
        .ok()
        .and_then(|p| p.parse::<u16>().ok());
    // S14: ไม่ทิ้ง secret ไว้ใน environment (โปรเซสลูกจะไม่ได้รับต่อ)
    // SAFETY: ยังไม่มี thread อื่นในโปรเซสนี้ตอนนี้
    unsafe {
        std::env::remove_var(ENV_SECRET);
    }
    let (Some(secret), Some(port)) = (secret, port) else {
        // ถูกเปิดตรงๆ (ไม่ใช่จากโปรเซสหลัก) → ไม่มี secret ใช้งานไม่ได้
        attach_parent_console();
        eprintln!("--window is started by the main process only");
        std::process::exit(2);
    };
    if let Err(e) = gui::run_window(client::LocalClient::new(port, secret)) {
        // เช่นเครื่องไม่มี OpenGL 2+ — บอกผู้ใช้แทนการหายไปเงียบๆ (Main ยังทำงานต่อที่ tray)
        eprintln!("[gui] failed to start: {e}");
        gui::message_box(&i18n::fill(i18n::t().window_failed, &e), true);
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------------------
// โปรเซส Main (server + audio + tray)
// ---------------------------------------------------------------------------

/// id ของรายการในเมนูคลิกขวา (อุปกรณ์ = `UNPAIR_BASE + ลำดับ`)
#[cfg(windows)]
mod menu_id {
    pub const OPEN: u32 = 1;
    pub const PAIR_NEW: u32 = 2;
    pub const COPY_LINK: u32 = 3;
    pub const PAUSE: u32 = 4;
    pub const ALLOW_AUDIO: u32 = 5;
    pub const ALLOW_KEYBOARD: u32 = 6;
    pub const AUTOSTART: u32 = 7;
    pub const RUN_AS_ADMIN: u32 = 8;
    pub const AUTO_UPDATE: u32 = 9;
    pub const RESTART_ELEVATED: u32 = 10;
    pub const UPDATE: u32 = 11;
    pub const QUIT: u32 = 12;
    pub const UNPAIR_BASE: u32 = 1000;
}

#[cfg(not(windows))]
fn run_main(
    state: Arc<AppState>,
    backend: Arc<dyn input::InputBackend>,
    args: &Args,
    bind_retry: Duration,
) {
    // ยังไม่มี tray บน OS อื่น — ทำงานแบบ headless
    run_headless(state, backend, args, bind_retry);
}

/// ทำให้ไอคอนที่ tray คมตาม DPI (เฉพาะโปรเซส Main — โปรเซส Window ให้ winit จัดการเอง)
#[cfg(windows)]
fn set_dpi_aware() {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: เรียกครั้งเดียวตอนเริ่ม ก่อนสร้างหน้าต่าง; ล้มเหลว (Windows เก่า) ก็ไม่เป็นไร
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[cfg(windows)]
fn tooltip(snap: &quick_touchpad::control::Snapshot) -> String {
    if snap.paused {
        i18n::t().tray_tooltip_paused.to_string()
    } else {
        i18n::fill(i18n::t().tray_tooltip, snap.online_count())
    }
}

/// อ่านสถานะ "เปิดพร้อม Windows" จากระบบ (Run key / Task Scheduler / StartupApproved)
#[cfg(windows)]
fn read_autostart(busy: bool) -> quick_touchpad::control::AutostartView {
    let st = quick_touchpad::autostart::status();
    quick_touchpad::control::AutostartView {
        installed: st.installed,
        enabled: st.enabled(),
        disabled_by_windows: st.disabled_by_windows,
        busy,
    }
}

/// เปิด/ปิด "เปิดพร้อม Windows" ใน thread แยก (อาจรอ UAC) แล้วอ่านสถานะจริงกลับมา
#[cfg(windows)]
fn spawn_autostart(state: &Arc<AppState>, on: bool) {
    use quick_touchpad::autostart::{self, ApplyError, Desired};
    let mut view = state.autostart();
    if view.busy {
        return;
    }
    view.busy = true;
    state.set_autostart(view);
    let st = Arc::clone(state);
    let spawned = std::thread::Builder::new()
        .name("qt-autostart".into())
        .spawn(move || {
            let desired = match (on, st.settings().run_as_admin) {
                (false, _) => Desired::Off,
                (true, false) => Desired::Normal,
                (true, true) => Desired::Admin,
            };
            match autostart::apply(desired) {
                Ok(()) | Err(ApplyError::Cancelled) => {}
                Err(ApplyError::NotInstalled) => {
                    st.set_notice(Notice::AutostartFailed(
                        i18n::t().autostart_needs_install.into(),
                    ));
                }
                Err(ApplyError::Failed(e)) => {
                    eprintln!("[autostart] {e}");
                    st.set_notice(Notice::AutostartFailed(e));
                }
            }
            st.set_autostart(read_autostart(false));
        });
    if spawned.is_err() {
        state.set_autostart(read_autostart(false));
    }
}

/// ตรวจหาอัปเดต (thread แยก) — `manual` = ผู้ใช้กดเอง (แสดงแม้เป็นเวอร์ชันที่เคยกดข้าม)
#[cfg(windows)]
fn spawn_update_check(
    state: &Arc<AppState>,
    latest: &Arc<Mutex<Option<quick_touchpad::update::Release>>>,
    manual: bool,
) {
    use quick_touchpad::update;
    if state.update_state().checking || state.update_state().working {
        return;
    }
    state.update_view(|u| {
        u.checking = true;
        u.error = None;
    });
    let st = Arc::clone(state);
    let latest = Arc::clone(latest);
    let _ = std::thread::Builder::new()
        .name("qt-update-check".into())
        .spawn(move || {
            let result = update::fetch_latest();
            let skipped = st.skipped_version();
            st.update_view(|u| {
                u.checking = false;
                u.checked = true;
                match &result {
                    Ok(r) => {
                        let newer = update::is_newer(&r.version, config::APP_VERSION);
                        let show = newer && (manual || skipped.as_deref() != Some(&r.version));
                        u.available = show.then(|| r.version.clone());
                        u.release_url = show.then(|| r.html_url.clone());
                    }
                    Err(e) => {
                        eprintln!("[update] check failed: {e}");
                        u.error = Some(i18n::fill(i18n::t().update_check_failed, e));
                    }
                }
            });
            if let Ok(r) = result {
                *latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            }
        });
}

/// ตรวจหาอัปเดตอัตโนมัติ: 1 นาทีหลังเปิดโปรแกรม แล้ววันละครั้ง (เฉพาะเมื่อเปิด setting ไว้)
#[cfg(windows)]
fn spawn_auto_update(
    state: &Arc<AppState>,
    latest: &Arc<Mutex<Option<quick_touchpad::update::Release>>>,
) {
    let st = Arc::clone(state);
    let latest = Arc::clone(latest);
    let _ = std::thread::Builder::new()
        .name("qt-update-timer".into())
        .spawn(move || {
            std::thread::sleep(config::UPDATE_FIRST_CHECK_DELAY);
            loop {
                if st.settings().auto_update_check {
                    spawn_update_check(&st, &latest, false);
                }
                std::thread::sleep(config::UPDATE_CHECK_INTERVAL);
            }
        });
}

/// ติดตั้งอัปเดต (ผู้ใช้กดเท่านั้น): ดาวน์โหลด + ตรวจลายเซ็น → helper แบบ elevated ทำต่อ
/// รุ่น portable → เปิดหน้า release แทน
#[cfg(windows)]
fn spawn_update_install(
    state: &Arc<AppState>,
    latest: &Arc<Mutex<Option<quick_touchpad::update::Release>>>,
) {
    use quick_touchpad::update;
    let u = state.update_state();
    if u.working || u.available.is_none() {
        return;
    }
    if u.portable {
        open_url(u.release_url.as_deref().unwrap_or(config::GITHUB_URL));
        return;
    }
    let Some(release) = latest.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    state.update_view(|u| {
        u.working = true;
        u.error = None;
    });
    let st = Arc::clone(state);
    let _ = std::thread::Builder::new()
        .name("qt-update-install".into())
        .spawn(move || {
            let result = (|| -> Result<(), String> {
                let dir = update::download_dir().ok_or("LOCALAPPDATA")?;
                let dl = update::download(&release, &dir)?;
                let relaunch = if st.is_elevated() {
                    update::Relaunch::Admin
                } else {
                    update::Relaunch::Normal
                };
                match elevation::relaunch_elevated(&update::apply_params(
                    &dl.dir,
                    &release.version,
                    relaunch,
                )) {
                    // helper ทำงานต่อ: ตัวติดตั้งจะสั่ง --quit-running มาที่เราเอง
                    Ok(()) => Ok(()),
                    Err(elevation::RelaunchError::Cancelled) => {
                        let _ = std::fs::remove_dir_all(&dl.dir);
                        Err(i18n::t().update_cancelled.to_string())
                    }
                    Err(elevation::RelaunchError::Failed(e)) => Err(e),
                }
            })();
            if let Err(e) = result {
                eprintln!("[update] {e}");
                st.update_view(|u| {
                    u.working = false;
                    u.error = Some(if e == i18n::t().update_cancelled {
                        e
                    } else {
                        i18n::fill(i18n::t().update_failed, e)
                    });
                });
            }
        });
}

/// เปิด URL ด้วยเบราว์เซอร์เริ่มต้น (https เท่านั้น)
#[cfg(windows)]
fn open_url(url: &str) {
    use quick_touchpad::win::wide;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if !url.starts_with("https://") {
        return;
    }
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY: สตริงปิดท้ายด้วย 0 และมีชีวิตตลอดการเรียก
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// ลิงก์สำหรับ bookmark (ไม่มี secret ของการจับคู่)
#[cfg(windows)]
fn bookmark_url(snap: &quick_touchpad::control::Snapshot) -> Option<String> {
    let list = netinfo::list_ipv4();
    let a = netinfo::choose(&list, snap.preferred_ip.as_deref())?;
    Some(format!("http://{}:{}/", a.ip, snap.port))
}

/// เมนูคลิกขวา — สร้างใหม่จาก snapshot ทุกครั้งที่เปิด
#[cfg(windows)]
fn build_menu(
    snap: &quick_touchpad::control::Snapshot,
    autostart: quick_touchpad::control::AutostartView,
) -> Vec<quick_touchpad::tray::MenuItem> {
    use quick_touchpad::tray::MenuItem;
    let s = i18n::t();
    let mode = if snap.elevated {
        s.mode_admin
    } else {
        s.mode_normal
    };
    let action = |id, text: &str| MenuItem::Action {
        id,
        text: text.to_string(),
        bold: false,
    };
    let check = |id, text: String, checked, enabled| MenuItem::Check {
        id,
        text,
        checked,
        enabled,
    };

    let devices: Vec<MenuItem> = if snap.devices.is_empty() {
        vec![MenuItem::Label(s.tray_no_devices.into())]
    } else {
        snap.devices
            .iter()
            .enumerate()
            .take(50)
            .map(|(i, d)| {
                let mark = if d.online { "●" } else { "○" };
                MenuItem::Submenu(
                    format!("{mark} {}", d.name.replace('&', "&&")),
                    vec![action(menu_id::UNPAIR_BASE + i as u32, s.tray_unpair)],
                )
            })
            .collect()
    };

    let autostart_text = if !autostart.installed {
        format!("{} — {}", s.autostart, s.autostart_needs_install)
    } else if autostart.disabled_by_windows {
        format!("{} — {}", s.autostart, s.autostart_disabled_by_windows)
    } else {
        s.autostart.to_string()
    };
    let settings = vec![
        check(
            menu_id::ALLOW_AUDIO,
            s.tray_allow_audio.into(),
            snap.settings.allow_audio,
            true,
        ),
        check(
            menu_id::ALLOW_KEYBOARD,
            s.allow_keyboard.into(),
            snap.settings.allow_keyboard,
            true,
        ),
        check(
            menu_id::AUTOSTART,
            autostart_text,
            autostart.enabled,
            autostart.installed && !autostart.busy,
        ),
        check(
            menu_id::RUN_AS_ADMIN,
            s.run_as_admin_always.into(),
            snap.settings.run_as_admin,
            true,
        ),
        check(
            menu_id::AUTO_UPDATE,
            s.auto_update.into(),
            snap.settings.auto_update_check,
            true,
        ),
    ];

    let mut items = vec![
        MenuItem::Label(i18n::fill(
            &i18n::fill(s.tray_version_line, config::APP_VERSION),
            mode,
        )),
        MenuItem::Label(i18n::fill(
            &i18n::fill(s.tray_status, snap.online_count()),
            snap.listening_count(),
        )),
        MenuItem::Separator,
        MenuItem::Action {
            id: menu_id::OPEN,
            text: s.tray_open.into(),
            bold: true,
        },
        MenuItem::Submenu(s.tray_devices.into(), devices),
        action(menu_id::PAIR_NEW, s.tray_pair_new),
        action(menu_id::COPY_LINK, s.tray_copy_link),
        MenuItem::Separator,
        check(menu_id::PAUSE, s.tray_pause.into(), snap.paused, true),
        MenuItem::Submenu(s.tray_settings.into(), settings),
        MenuItem::Separator,
    ];
    if !snap.elevated {
        items.push(action(menu_id::RESTART_ELEVATED, s.restart_elevated));
    }
    match &snap.update.available {
        Some(v) if !snap.update.working => {
            items.push(action(menu_id::UPDATE, &i18n::fill(s.update_to, v)))
        }
        _ => items.push(check(
            menu_id::UPDATE,
            s.check_update.into(),
            false,
            !snap.update.checking && !snap.update.working,
        )),
    }
    items.push(MenuItem::Separator);
    items.push(action(menu_id::QUIT, s.quit));
    items
}

/// จำสิ่งที่เคยเห็นเพื่อแจ้ง balloon เฉพาะ 3 กรณี: จับคู่ใหม่ / เริ่มฟังเสียง / มีอัปเดต
#[cfg(windows)]
struct BalloonTracker {
    devices: std::collections::HashSet<String>,
    listening: std::collections::HashSet<String>,
    last_listen_balloon: std::collections::HashMap<String, Instant>,
    update_notified: Option<String>,
}

#[cfg(windows)]
impl BalloonTracker {
    fn new(snap: &quick_touchpad::control::Snapshot) -> Self {
        Self {
            devices: snap.devices.iter().map(|d| d.id.clone()).collect(),
            listening: Default::default(),
            last_listen_balloon: Default::default(),
            update_notified: None,
        }
    }

    /// คืน (หัวข้อ, ข้อความ) ที่ควรแจ้ง (มากสุดหนึ่งอัน — อันสำคัญสุดก่อน)
    fn observe(&mut self, snap: &quick_touchpad::control::Snapshot) -> Option<String> {
        let s = i18n::t();
        let mut out = None;
        let now: std::collections::HashSet<String> =
            snap.devices.iter().map(|d| d.id.clone()).collect();
        for d in &snap.devices {
            if !self.devices.contains(&d.id) {
                out = Some(i18n::fill(s.balloon_paired, &d.name));
            }
        }
        self.devices = now;

        let listening: std::collections::HashSet<String> = snap
            .devices
            .iter()
            .filter(|d| d.listening_audio)
            .map(|d| d.id.clone())
            .collect();
        for d in snap.devices.iter().filter(|d| d.listening_audio) {
            if self.listening.contains(&d.id) {
                continue;
            }
            // ต่อใหม่บ่อยๆ (เช่นล็อกจอ/เปิดจอ) → แจ้งไม่เกินหนึ่งครั้งต่อ BALLOON_LISTEN_DEBOUNCE ต่อเครื่อง
            let recent = self
                .last_listen_balloon
                .get(&d.id)
                .is_some_and(|t| t.elapsed() < config::BALLOON_LISTEN_DEBOUNCE);
            if !recent && out.is_none() {
                out = Some(i18n::fill(s.balloon_listening, &d.name));
                self.last_listen_balloon
                    .insert(d.id.clone(), Instant::now());
            }
        }
        self.listening = listening;
        self.last_listen_balloon
            .retain(|_, t| t.elapsed() < config::BALLOON_LISTEN_DEBOUNCE);

        if let Some(v) = &snap.update.available
            && self.update_notified.as_ref() != Some(v)
        {
            self.update_notified = Some(v.clone());
            if out.is_none() {
                out = Some(i18n::fill(s.balloon_update, v));
            }
        }
        out
    }
}

#[cfg(windows)]
fn run_main(
    state: Arc<AppState>,
    backend: Arc<dyn input::InputBackend>,
    args: &Args,
    bind_retry: Duration,
) {
    use quick_touchpad::tray::{Tray, TrayEvent, TrayPoster};
    use quick_touchpad::{autostart, instance};
    use std::sync::OnceLock;

    set_dpi_aware();
    let s = i18n::t();
    let Some(secret) = pairing::new_token() else {
        gui::message_box(&i18n::fill(s.server_error, "OS RNG unavailable"), true);
        std::process::exit(1);
    };
    // คำสั่งจาก server ส่งเข้า tray loop (ก่อนสร้าง tray เสร็จ → ทิ้ง)
    let poster_cell: Arc<OnceLock<TrayPoster>> = Arc::new(OnceLock::new());
    let cmd_poster = Arc::clone(&poster_cell);
    let audio = AudioHub::new(audio::default_source());
    let ctx = ServerCtx::new(Arc::clone(&state), backend)
        .with_allow_local(args.allow_local || args.dry_run)
        .with_audio(audio.clone())
        .with_secret(&secret)
        .with_commands(move |c| {
            if let Some(p) = cmd_poster.get() {
                p.command(c);
            }
        });
    let input_queue = ctx.input.clone();
    if server::spawn(ctx, bind_retry).is_none() {
        gui::message_box(&i18n::fill(s.server_error, "thread"), true);
        std::process::exit(1);
    }
    let port = match wait_for_server(&state, bind_retry + SERVER_START_WAIT) {
        ServerStatus::Running { port } => port,
        ServerStatus::PortInUse { port } => {
            // เปิด exe ซ้ำ: ตัวที่รันอยู่เปิดหน้าต่างให้ แล้วเราออกเงียบๆ
            winproc::allow_any_foreground();
            // S24: เชื่อคำตอบเฉพาะเมื่อเจ้าของพอร์ตคือ exe เดียวกับเรา (กันโปรแกรมอื่นแย่งพอร์ตแล้วให้เราออกเงียบๆ)
            if winproc::port_owner_is_self(port) && client::request_show(port) {
                return;
            }
            gui::message_box(&i18n::fill(s.server_port_in_use, port), true);
            std::process::exit(1);
        }
        ServerStatus::Failed(e) => {
            gui::message_box(&i18n::fill(s.server_error, e), true);
            std::process::exit(1);
        }
        ServerStatus::Starting => {
            gui::message_box(&i18n::fill(s.server_error, "timeout"), true);
            std::process::exit(1);
        }
    };

    let mut tray = match Tray::new(&tooltip(&state.snapshot())) {
        Ok(t) => t,
        Err(e) => {
            gui::message_box(&i18n::fill(s.server_error, format!("tray: {e}")), true);
            std::process::exit(1);
        }
    };
    let poster = tray.poster();
    let _ = poster_cell.set(poster.clone());
    let state_poster = poster.clone();
    state.set_repaint(move || state_poster.state_changed());

    // ตัวติดตั้ง/ตัวถอนการติดตั้ง/ตัวอัปเดตสั่งปิดผ่าน --quit-running
    let quit_poster = poster.clone();
    let _instance = instance::Instance::claim(move || quit_poster.command(AppCommand::Quit));

    // สถานะที่ต้องอ่านจากระบบ
    state.set_autostart(read_autostart(false));
    let portable = !autostart::is_installed();
    state.update_view(|u| u.portable = portable);
    let latest: Arc<Mutex<Option<quick_touchpad::update::Release>>> = Arc::new(Mutex::new(None));
    spawn_auto_update(&state, &latest);

    let mut window = winproc::WindowProcess::new();
    let open_window = |window: &mut winproc::WindowProcess| {
        let p = poster.clone();
        match window.show(port, &secret, move || p.window_exited()) {
            Ok(_) => state.set_window_open(true),
            Err(e) => eprintln!("[main] cannot open window: {e}"),
        }
    };
    if !args.minimized {
        open_window(&mut window);
    }

    let mut balloons = BalloonTracker::new(&state.snapshot());
    let mut paused_icon = false;
    let mut last_run_as_admin = state.settings().run_as_admin;

    tray.run(|tray, ev| match ev {
        TrayEvent::Click | TrayEvent::Command(AppCommand::ShowWindow) => open_window(&mut window),
        TrayEvent::MenuRequested => {
            let snap = state.snapshot();
            // สถานะจริงจากระบบทุกครั้งที่เปิดเมนู (ผู้ใช้อาจแก้ใน Settings ของ Windows)
            let auto = read_autostart(snap.autostart.busy);
            state.set_autostart(auto);
            let items = build_menu(&snap, auto);
            match tray.popup_menu(&items) {
                Some(menu_id::OPEN | menu_id::PAIR_NEW) => open_window(&mut window),
                Some(menu_id::COPY_LINK) => {
                    if let Some(url) = bookmark_url(&snap) {
                        quick_touchpad::tray::copy_to_clipboard(&url);
                    }
                }
                Some(menu_id::PAUSE) => state.set_paused(!snap.paused),
                Some(menu_id::ALLOW_AUDIO) => {
                    state.update_settings(|st| st.allow_audio = !st.allow_audio)
                }
                Some(menu_id::ALLOW_KEYBOARD) => {
                    state.update_settings(|st| st.allow_keyboard = !st.allow_keyboard)
                }
                Some(menu_id::AUTOSTART) => spawn_autostart(&state, !auto.enabled),
                Some(menu_id::RUN_AS_ADMIN) => {
                    state.update_settings(|st| st.run_as_admin = !st.run_as_admin)
                }
                Some(menu_id::AUTO_UPDATE) => {
                    state.update_settings(|st| st.auto_update_check = !st.auto_update_check)
                }
                Some(menu_id::RESTART_ELEVATED) => {
                    if restart_elevated(&state, args, false) {
                        shutdown(&state, &audio, &input_queue, &mut window, tray);
                    }
                }
                Some(menu_id::UPDATE) => {
                    if snap.update.available.is_some() {
                        // รุ่น portable: เปิดหน้า release; รุ่นติดตั้ง: เปิดหน้าต่างให้เห็นรายละเอียดก่อนกด "อัปเดตเลย"
                        if snap.update.portable {
                            spawn_update_install(&state, &latest);
                        } else {
                            open_window(&mut window);
                        }
                    } else {
                        spawn_update_check(&state, &latest, true);
                    }
                }
                Some(menu_id::QUIT) => shutdown(&state, &audio, &input_queue, &mut window, tray),
                Some(id) if id >= menu_id::UNPAIR_BASE => {
                    let i = (id - menu_id::UNPAIR_BASE) as usize;
                    if let Some(d) = snap.devices.get(i)
                        && tray.confirm(config::APP_NAME, &i18n::fill(s.unpair_confirm, &d.name))
                    {
                        state.remove_device(&d.id);
                    }
                }
                _ => {}
            }
        }
        TrayEvent::Command(AppCommand::RestartElevated) => {
            if restart_elevated(&state, args, false) {
                shutdown(&state, &audio, &input_queue, &mut window, tray);
            }
        }
        TrayEvent::Command(AppCommand::Quit) => {
            shutdown(&state, &audio, &input_queue, &mut window, tray)
        }
        TrayEvent::Command(AppCommand::SetAutostart(on)) => spawn_autostart(&state, on),
        TrayEvent::Command(AppCommand::RefreshAutostart) => {
            let busy = state.autostart().busy;
            state.set_autostart(read_autostart(busy));
        }
        TrayEvent::Command(AppCommand::CheckUpdate) => spawn_update_check(&state, &latest, true),
        TrayEvent::Command(AppCommand::InstallUpdate) => spawn_update_install(&state, &latest),
        TrayEvent::Command(AppCommand::OpenReleasePage) => {
            let u = state.update_state();
            open_url(u.release_url.as_deref().unwrap_or(config::GITHUB_URL));
        }
        TrayEvent::WindowExited => {
            if !window.is_running() {
                state.set_window_open(false);
            }
        }
        TrayEvent::StateChanged => {
            let snap = state.snapshot();
            if snap.paused != paused_icon {
                paused_icon = snap.paused;
                tray.set_paused_icon(paused_icon);
            }
            tray.set_tooltip(&tooltip(&snap));
            if let Some(text) = balloons.observe(&snap) {
                tray.balloon(config::APP_NAME, &text);
            }
            // เปลี่ยน "เปิดแบบผู้ดูแลระบบทุกครั้ง" ขณะเปิดพร้อม Windows อยู่ → ย้ายไปกลไกที่ตรงกัน
            if snap.settings.run_as_admin != last_run_as_admin {
                last_run_as_admin = snap.settings.run_as_admin;
                if snap.autostart.enabled && snap.autostart.installed {
                    spawn_autostart(&state, true);
                }
            }
        }
    });
}

/// ออกจากโปรแกรม: หยุด audio → ปิด WebSocket ทุกตัวด้วย 1001 → ปิดโปรเซส Window
/// → ลบไอคอน tray (`NIM_DELETE`) → exit
#[cfg(windows)]
fn shutdown(
    state: &AppState,
    audio: &AudioHub,
    input: &quick_touchpad::input::worker::InputQueue,
    window: &mut winproc::WindowProcess,
    tray: &mut quick_touchpad::tray::Tray,
) -> ! {
    // S29: ทิ้งคำสั่งที่ค้างในคิว + ปล่อยทุกปุ่ม/คีย์ที่กดอยู่ ก่อนโปรเซสหายไป (ไม่งั้น Shift อาจค้างทั้งระบบ)
    input.release_everything_blocking(Duration::from_millis(500));
    audio.shutdown(SHUTDOWN_WAIT);
    state.begin_shutdown();
    let started = Instant::now();
    while state.ws_connections() > 0 && started.elapsed() < SHUTDOWN_WAIT {
        std::thread::sleep(Duration::from_millis(20));
    }
    window.kill();
    tray.remove();
    std::process::exit(0);
}

// ---------------------------------------------------------------------------
// --headless
// ---------------------------------------------------------------------------

fn run_headless(
    state: Arc<AppState>,
    backend: Arc<dyn input::InputBackend>,
    args: &Args,
    bind_retry: Duration,
) {
    let dry_run = args.dry_run;
    let s = i18n::t();
    // ไม่มีหน้าต่าง → เปิดรับการจับคู่ตลอด (ผู้ใช้เห็น PIN ใน terminal ของตัวเอง)
    state.set_pairing_always(true);
    println!("{} {}", config::APP_NAME, config::APP_VERSION);
    if dry_run {
        println!("{}", s.headless_dry_run);
    }

    // พิมพ์ PIN ใหม่ / สถานะ server เมื่อเปลี่ยน
    let weak = Arc::downgrade(&state);
    let last = Mutex::new((String::new(), false, ServerStatus::Starting));
    state.set_repaint(move || {
        let Some(state) = weak.upgrade() else { return };
        let snap = state.snapshot();
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if snap.server_status != last.2 {
            match &snap.server_status {
                ServerStatus::Starting => {}
                ServerStatus::Running { port } => {
                    let list = netinfo::list_ipv4();
                    match netinfo::choose(&list, snap.preferred_ip.as_deref()) {
                        Some(_) => {
                            for a in &list {
                                println!(
                                    "{}  ({})",
                                    i18n::fill(s.headless_url, format!("http://{}:{port}", a.ip)),
                                    a.adapter
                                );
                            }
                        }
                        None => println!("{}", s.headless_no_network),
                    }
                }
                ServerStatus::PortInUse { port } => {
                    eprintln!("{}", i18n::fill(s.server_port_in_use, port))
                }
                ServerStatus::Failed(e) => eprintln!("{}", i18n::fill(s.server_error, e)),
            }
            last.2 = snap.server_status.clone();
        }
        let running = matches!(snap.server_status, ServerStatus::Running { .. });
        if running && (snap.pin != last.0 || snap.locked != last.1) {
            if snap.locked {
                println!("{}", s.pin_locked);
            } else {
                println!("{}", i18n::fill(s.headless_pin, &snap.pin));
                let list = netinfo::list_ipv4();
                if let Some(a) = netinfo::choose(&list, snap.preferred_ip.as_deref()) {
                    println!(
                        "{}",
                        i18n::fill(
                            s.headless_qr_url,
                            format!("http://{}:{}/#p={}", a.ip, snap.port, snap.qr_secret)
                        )
                    );
                }
            }
            last.0 = snap.pin.clone();
            last.1 = snap.locked;
        }
    });

    let ctx = ServerCtx::new(Arc::clone(&state), backend)
        .with_allow_local(args.allow_local || args.dry_run);
    let Some(handle) = server::spawn(ctx, bind_retry) else {
        std::process::exit(1);
    };
    let _ = handle.join();
    // server จบ (bind ไม่ได้ / error) → exit code ไม่เป็น 0
    if !matches!(state.status(), ServerStatus::Running { .. }) {
        std::process::exit(1);
    }
}
