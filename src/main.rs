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
  --dry-run         ไม่ขยับเมาส์จริง แค่ log event (ไว้ทดสอบ / debug)
  --wait-pid <pid>  รอโปรเซส <pid> ปิดก่อนเริ่ม (ใช้ภายในตอนเปิดใหม่แบบผู้ดูแลระบบ)
  --window          (ใช้ภายใน) หน้าต่างของโปรแกรม เปิดโดยโปรเซสหลักเท่านั้น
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
    wait_pid: Option<u32>,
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
            "-h" | "--help" => args.help = true,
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

fn main() {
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
    if args.window {
        run_window();
        return;
    }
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
        run_headless(state, backend, args.dry_run, bind_retry);
    } else {
        run_main(state, backend, &args, bind_retry);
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

/// id ของรายการในเมนูคลิกขวา
mod menu_id {
    pub const OPEN: u32 = 1;
    pub const ALLOW_AUDIO: u32 = 2;
    pub const RESTART_ELEVATED: u32 = 3;
    pub const QUIT: u32 = 4;
}

#[cfg(not(windows))]
fn run_main(
    state: Arc<AppState>,
    backend: Arc<dyn input::InputBackend>,
    args: &Args,
    bind_retry: Duration,
) {
    // ยังไม่มี tray บน OS อื่น — ทำงานแบบ headless
    run_headless(state, backend, args.dry_run, bind_retry);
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
fn tooltip(online: usize) -> String {
    i18n::fill(i18n::t().tray_tooltip, online)
}

#[cfg(windows)]
fn run_main(
    state: Arc<AppState>,
    backend: Arc<dyn input::InputBackend>,
    args: &Args,
    bind_retry: Duration,
) {
    use quick_touchpad::tray::{MenuItem, Tray, TrayEvent, TrayPoster};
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
        .with_audio(audio.clone())
        .with_secret(&secret)
        .with_commands(move |c| {
            if let Some(p) = cmd_poster.get() {
                p.command(c);
            }
        });
    if server::spawn(ctx, bind_retry).is_none() {
        gui::message_box(&i18n::fill(s.server_error, "thread"), true);
        std::process::exit(1);
    }
    let port = match wait_for_server(&state, bind_retry + SERVER_START_WAIT) {
        ServerStatus::Running { port } => port,
        ServerStatus::PortInUse { port } => {
            // เปิด exe ซ้ำ: ตัวที่รันอยู่เปิดหน้าต่างให้ แล้วเราออกเงียบๆ
            winproc::allow_any_foreground();
            if client::request_show(port) {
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

    let mut tray = match Tray::new(&tooltip(0)) {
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

    tray.run(|tray, ev| match ev {
        TrayEvent::Click | TrayEvent::Command(AppCommand::ShowWindow) => open_window(&mut window),
        TrayEvent::MenuRequested => {
            let snap = state.snapshot();
            let status = i18n::fill(
                &i18n::fill(s.tray_status, snap.online_count()),
                snap.listening_count(),
            );
            let mut items = vec![
                MenuItem::Action {
                    id: menu_id::OPEN,
                    text: s.tray_open.into(),
                    bold: true,
                },
                MenuItem::Separator,
                MenuItem::Label(status),
                MenuItem::Separator,
                MenuItem::Check {
                    id: menu_id::ALLOW_AUDIO,
                    text: s.tray_allow_audio.into(),
                    checked: snap.settings.allow_audio,
                },
            ];
            if !snap.elevated {
                items.push(MenuItem::Action {
                    id: menu_id::RESTART_ELEVATED,
                    text: s.restart_elevated.into(),
                    bold: false,
                });
            }
            items.push(MenuItem::Separator);
            items.push(MenuItem::Action {
                id: menu_id::QUIT,
                text: s.quit.into(),
                bold: false,
            });
            match tray.popup_menu(&items) {
                Some(menu_id::OPEN) => open_window(&mut window),
                Some(menu_id::ALLOW_AUDIO) => {
                    state.update_settings(|st| st.allow_audio = !st.allow_audio)
                }
                Some(menu_id::RESTART_ELEVATED) => {
                    if restart_elevated(&state, args, false) {
                        shutdown(&state, &audio, &mut window, tray);
                    }
                }
                Some(menu_id::QUIT) => shutdown(&state, &audio, &mut window, tray),
                _ => {}
            }
        }
        TrayEvent::Command(AppCommand::RestartElevated) => {
            if restart_elevated(&state, args, false) {
                shutdown(&state, &audio, &mut window, tray);
            }
        }
        TrayEvent::Command(AppCommand::Quit) => shutdown(&state, &audio, &mut window, tray),
        TrayEvent::WindowExited => {
            if !window.is_running() {
                state.set_window_open(false);
                // ย่อไปที่ tray ครั้งแรก → บอกครั้งเดียวว่ายังทำงานอยู่
                if !state.settings().tray_hint_shown {
                    tray.balloon(config::APP_NAME, s.tray_balloon);
                    state.update_settings(|st| st.tray_hint_shown = true);
                }
            }
        }
        TrayEvent::StateChanged => tray.set_tooltip(&tooltip(state.snapshot().online_count())),
    });
}

/// ออกจากโปรแกรม: หยุด audio → ปิด WebSocket ทุกตัวด้วย 1001 → ปิดโปรเซส Window
/// → ลบไอคอน tray (`NIM_DELETE`) → exit
#[cfg(windows)]
fn shutdown(
    state: &AppState,
    audio: &AudioHub,
    window: &mut winproc::WindowProcess,
    tray: &mut quick_touchpad::tray::Tray,
) -> ! {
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
    dry_run: bool,
    bind_retry: Duration,
) {
    let s = i18n::t();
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
                            format!("http://{}:{}/#pin={}", a.ip, snap.port, snap.pin)
                        )
                    );
                }
            }
            last.0 = snap.pin.clone();
            last.1 = snap.locked;
        }
    });

    let ctx = ServerCtx::new(Arc::clone(&state), backend);
    let Some(handle) = server::spawn(ctx, bind_retry) else {
        std::process::exit(1);
    };
    let _ = handle.join();
    // server จบ (bind ไม่ได้ / error) → exit code ไม่เป็น 0
    if !matches!(state.status(), ServerStatus::Running { .. }) {
        std::process::exit(1);
    }
}
