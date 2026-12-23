//! topbar: process startup, CLI modes (--restore, --shot, --clip, --preview), and main message loop.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

unsafe fn init_dpi_awareness() {
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
        SetProcessDPIAware();
    }
}

pub(crate) unsafe fn main_bar_scale() -> f32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dx, mut dy) = (0u32, 0u32);
    let mon = barmon::hmon();
    if !mon.is_null() && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 && dx > 0 {
        return dx as f32 / 96.0;
    }
    let dc = GetDC(null_mut());
    let s = GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0;
    ReleaseDC(null_mut(), dc);
    if s > 0.0 { s } else { 1.0 }
}

pub(crate) unsafe fn apply_main_scale(s: f32) -> bool {
    if !s.is_finite() || s <= 0.0 {
        return false;
    }
    let changed = (SCALE.get() - s).abs() >= 0.001;
    SCALE.set(s);
    SCALE_BITS.store(s.to_bits(), Relaxed);
    if changed {
        reload_icons();
    }
    changed
}

pub(super) fn run() {
    unsafe {
        // `topbar --activate <app id>`: the short-lived helper of an elevated bar (see activate_app); no bar, no hooks
        let argv: Vec<String> = std::env::args().collect();
        if let Some(id) = activate_request(&argv) {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            std::process::exit(if activate_here(id) { 0 } else { 1 }); // the exit code tells whether the app started
        }
        if std::env::args().any(|a| a == "--restore") {
            show_taskbar(saved_taskbar_state().unwrap_or(ABS_ALWAYSONTOP as usize));
            forget_taskbar_state();
            barmon::apply();
            let [l, t, r, b] = barmon::rect();
            set_work_area(RECT { left: l, top: t, right: r, bottom: b }); // a killed bar's reserved strip
            second::restore_work_areas();
            announce(); // a killed bar took its tray icons with it; apps re-register with explorer
            return;
        }
        if let Some(file) = std::env::args().skip_while(|a| a != "--edit").nth(1) {
            shot::edit(std::path::Path::new(&file)); // a picture in the editor a screenshot's notice opens
            return;
        }
        if std::env::args().any(|a| a == "--shot") {
            init_dpi_awareness();
            barmon::apply();
            let s = main_bar_scale();
            SCALE.set(s);
            SCALE_BITS.store(s.to_bits(), Relaxed);
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
            inp.GdiplusVersion = 1;
            GdiplusStartup(&mut tok, &inp, null_mut());
            screenshot();
            return;
        }
        // `topbar --clip [video]`: the clipper of Win+Shift+S without a bar, until it and a recording it started are done
        if std::env::args().any(|a| a == "--clip") {
            SetProcessDPIAware();
            winrust_common::style::load_private_fonts();
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
            inp.GdiplusVersion = 1;
            GdiplusStartup(&mut tok, &inp, null_mut());
            clip::run(std::env::args().any(|a| a == "video"));
            while rec::running() {
                thread::sleep(std::time::Duration::from_millis(50));
            }
            return;
        }
        // `topbar --preview quick|wifi|start|menu|month|settings`: one flyout (or the settings window) on its own (no bar, no hooks),
        // to look at a style change (`month`: the calendar the island's date opens); the process is closed by hand
        // `topbar --end-app <window handle> [dry]`: what "End process" does for that window's app, without a bar (to
        // check it on a window made for the test); with `dry` it only lists the processes in the trace file
        if let Some(h) = std::env::args().skip_while(|a| a != "--end-app").nth(1).and_then(|h| h.parse::<isize>().ok()) {
            end_app(&[h as HWND], std::env::args().any(|a| a == "dry"));
            return;
        }
        if let Some(p) = std::env::args().skip_while(|a| a != "--preview").nth(1) {
            init_dpi_awareness();
            barmon::apply();
            let s = main_bar_scale();
            SCALE.set(s);
            SCALE_BITS.store(s.to_bits(), Relaxed);
            let catalog = (p == "start").then(|| thread::Builder::new().spawn(fly::load_apps));
            winrust_common::style::load_private_fonts();
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
            inp.GdiplusVersion = 1;
            GdiplusStartup(&mut tok, &inp, null_mut());
            fly::init(GetModuleHandleW(null()));
            fly::PREVIEW.store(true, Relaxed);
            // as the running bar sees it, so the tiles that depend on it look the same: its own tray host window is not Explorer's
            let pid = |h: HWND| {
                let mut p = 0;
                GetWindowThreadProcessId(h, &mut p);
                p
            };
            let (bar, class) = (FindWindowW(wide("topbar").as_ptr(), null()), wide("Shell_TrayWnd"));
            let mut h = null_mut();
            EXPLORER_UP.store(
                loop {
                    h = FindWindowExW(null_mut(), h, class.as_ptr(), null());
                    if h.is_null() || bar.is_null() || pid(h) != pid(bar) {
                        break !h.is_null();
                    }
                },
                Relaxed,
            );
            if let Some(file) = std::env::var_os("OXID_PREVIEW_SHOT") {
                let _ = liquid::PICTURE.set(file.into());
            }
            if p == "settings" {
                settings::bar_settings();
            } else if p == "menu" {
                // an app button's menu with three windows, laid out like app_menu's; nothing in it acts
                let row = |t: &str| fly::MItem::new(t).closable();
                let items = vec![
                    row("README.md - Notepad"),
                    row("notes.txt - Notepad"),
                    row("todo.txt - Notepad"),
                    fly::MItem::new(t!("Новое окно", "New window", ja: "新しいウィンドウ", pt: "Nova janela", zh: "新建窗口", es: "Nueva ventana", de: "Neues Fenster", fr: "Nouvelle fenêtre", tr: "Yeni pencere", tw: "開啟新視窗", uk: "Нове вікно")).sep(),
                    fly::MItem::new(t!("Закрыть все окна", "Close all windows", ja: "すべてのウィンドウを閉じる", pt: "Fechar todas as janelas", zh: "关闭所有窗口", es: "Cerrar todas las ventanas", de: "Alle Fenster schließen", fr: "Fermer toutes les fenêtres", tr: "Tüm pencereleri kapat", tw: "關閉所有視窗", uk: "Закрити всі вікна")).hint("Alt+F4").sep(),
                    fly::MItem::new(t!("Завершить процесс", "End process", ja: "プロセスを終了", pt: "Finalizar processo", zh: "结束进程", es: "Finalizar proceso", de: "Prozess beenden", fr: "Terminer le processus", tr: "İşlemi sonlandır", tw: "結束處理程序", uk: "Завершити процес")).danger(),
                ];
                let sub = tf!("Запущено · {}", "Running · {}", ja: "実行中 · {}", pt: "Em execução · {}", zh: "运行中 · {}", es: "En ejecución · {}", de: "Aktiv · {}", fr: "En cours · {}", tr: "Çalışıyor · {}", tw: "執行中 · {}", uk: "Запущено · {}", windows_ru(3));
                fly::menu(barmon::width() / 2, Some((null_mut(), "\u{E8A5}", "Notepad".into(), sub)), items, |_| {});
                fly::menu_closer(|_| {});
            } else if p == "month" {
                fly::toggle_month(barmon::left() + barmon::width() / 2, barmon::top() + sc(40));
            } else if p == "start" {
                fly::preview_start(catalog.and_then(|r| r.ok()));
                if let Ok(q) = std::env::var("OXID_PREVIEW_TYPE") {
                    fly::preview_type(&q); // as if this had been typed into the search
                }
            } else {
                fly::toggle(match p.as_str() { "wifi" => fly::Kind::Wifi, "bt" => fly::Kind::Bt, _ => fly::Kind::Quick });
            }
            let mut msg: MSG = zeroed();
            while winrust_common::msg::next(&mut msg) {
                if fly::start_admin_key(&msg) { continue; }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            return;
        }
        // Atomic single-instance guard (FindWindow alone raced when two launchers started us at once); the handle lives until exit.
        let m = windows_sys::Win32::System::Threading::CreateMutexW(null(), 0, wide("Local\\topbar-single").as_ptr());
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS || !FindWindowW(wide("topbar").as_ptr(), null()).is_null() {
            return; // already running
        }
        // our Shell_TrayWnd up before Explorer's kept a sign-in Explorer from becoming the shell (no Settings, no Win+I)
        winrust_common::settings::wait_for_explorer(std::time::Duration::from_secs(45));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Without explorer nobody hides minimized windows: they sit as small caption stubs at the bottom left of the screen.
        // ARW_HIDE moves them off screen (this session only: fWinIni 0 does not touch the saved setting).
        let mut mm: MINIMIZEDMETRICS = zeroed();
        mm.cbSize = size_of::<MINIMIZEDMETRICS>() as u32;
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as *mut _, 0) != 0 {
            mm.iArrange |= ARW_HIDE;
            SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as *mut _, 0);
        }
        let (mut gtok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
        gin.GdiplusVersion = 1;
        GdiplusStartup(&mut gtok, &gin, null_mut()); // anti-aliased shapes; fill() falls back to GDI if this failed
        winrust_common::style::load_private_fonts(); // Inter for the macOS style, when it ships next to the exe
        TB_MSG.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        SH_MSG.set(RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()));
        init_dpi_awareness();
        barmon::apply(); // the monitor chosen for the main bar (default: the primary one)
        let s = main_bar_scale();
        SCALE.set(s);
        SCALE_BITS.store(s.to_bits(), Relaxed);
        thread::spawn(fly::load_apps); // overlap the shortcut scan with reading tray preferences and pins
        // our own list once the user moved an icon; before that, what Windows 11 shows on its taskbar
        SHOWN.set(std::fs::read_to_string(appdata_file("topbar-tray.txt")).ok().map(|s| s.lines().map(str::to_string).collect()).or_else(windows_promoted));
        load_pins();
        fly::init(GetModuleHandleW(null()));
        thread::spawn(winrust_common::eco::auto_loop); // efficiency mode for background CPU hogs while the Game profile is on
        thread::spawn(winrust_common::mem::auto_loop); // standby purge when memory runs short, switched on from the task manager's Speed page
        let hi = GetModuleHandleW(null());
        let class = wide("topbar");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
        let [bx, by, br, _] = barmon::rect();
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED, class.as_ptr(), class.as_ptr(), WS_POPUP, bx, by, br - bx, bar_h(), null_mut(), null_mut(), hi, null());
        create_host();
        // The bar may run elevated while apps and explorer do not; UIPI would drop their messages to us (appbar callbacks).
        ChangeWindowMessageFilterEx(hwnd, SH_MSG.get(), MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, CALLBACK, MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, TB_MSG.get(), MSGFLT_ALLOW, null_mut()); // explorer restarted (it runs unelevated)
        drop_target::install(hwnd); // OLE drops: a file on an app's button opens with it; WM_DROPFILES stays as well
        ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, null_mut());
        let fc = wide("topbar_trayfly");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fly_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: fc.as_ptr(), ..zeroed() });
        TRAYFLY.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, fc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let tipc = wide("topbar_tip");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tip_proc), hInstance: hi, lpszClassName: tipc.as_ptr(), ..zeroed() });
        TIPWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, tipc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let swc = wide("topbar_alttab");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(sw_proc), hInstance: hi, lpszClassName: swc.as_ptr(), ..zeroed() });
        SWWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, swc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let pvc = wide("topbar_preview");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(thumbs::pv_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: pvc.as_ptr(), ..zeroed() });
        thumbs::PVWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, pvc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        OLD_STATE.set(remember_taskbar_state());
        appbar_new(hwnd);
        // Without explorer nobody is the "taskman" window, so Windows treats minimized windows as loose icons and leaves
        // them as caption stubs on the desktop. Becoming that window (what explorer's taskbar does) makes them hide properly
        // and gets us HSHELL_GETMINRECT. Only when explorer's taskbar is absent: with it running its own registration stays.
        if find_other("Shell_TrayWnd").is_null() {
            if let Some(f) = GetProcAddress(GetModuleHandleW(wide("user32.dll").as_ptr()), b"SetTaskmanWindow\0".as_ptr()) {
                std::mem::transmute::<_, unsafe extern "system" fn(HWND) -> i32>(f)(hwnd);
            }
        }
        // window events for the shell (minimize target, HSHELL_FLASH): also next to explorer, whose taskbar we hide
        RegisterShellHookWindow(hwnd);
        hide_taskbar();
        lang::init(hwnd);
        refresh_lang();
        place(hwnd);
        refresh();
        update_remote_fg(GetForegroundWindow());
        quick::refresh();
        announce(); // apps already running re-add their icons to us
        SetTimer(hwnd, 1, 1000, None); // status poll; windows come from win_event
        SetTimer(hwnd, LANG_TIMER, 80, None); // Shift can change IME mode without changing the layout or focus
        BAR.store(hwnd as isize, Relaxed);
        touchpad::listen(hwnd); // three-finger swipe down: Explorer's own does nothing while its taskbar is hidden
        i18n::shortcuts::allow_broadcast(hwnd as _); // the bar may run elevated, rust-shortcuts does not
        shared::let_users_write();
        hist::init(hwnd);
        island::update(); // the Dynamic Island, when it is switched on
        bar_anim(hwnd); // the bar slides in (it starts hidden above the screen)
        mac::welcome(); // a first install of Oxid: its welcome page, once
        SetTimer(hwnd, 3, 250, None); // fullscreen watch
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(0x000A, 0x000B, null_mut(), Some(snap_proc), 0, 0, 0); // EVENT_SYSTEM_MOVESIZESTART..END
        // Foreground includes our own popups, so opening Start or another panel dismisses the tray.
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(0x0003, 0x0003, null_mut(), Some(win_event), 0, 0, 0);
        // Minimize start/end, create..hide, name, cloaked/uncloaked (2 = WINEVENT_SKIPOWNPROCESS). Not
        // LOCATIONCHANGE: it fires for every caret and cursor move; a fullscreen switch comes as ABN_FULLSCREENAPP and the 1 s tick
        for (a, b) in [(0x0016, 0x0017), (0x8000, 0x8003), (0x800C, 0x800C), (0x8017, 0x8018)] {
            windows_sys::Win32::UI::Accessibility::SetWinEventHook(a, b, null_mut(), Some(win_event), 0, 0, 2);
        }
        events::init_toast_hook();
        i18n::shortcuts::reload();
        let legacy_shot = opt(Opt::ShotKey);
        if legacy_shot != 0 {
            if i18n::shortcuts::get(i18n::shortcuts::Action::BarScreenshot) == i18n::shortcuts::Action::BarScreenshot.default() {
                let _ = i18n::shortcuts::set(i18n::shortcuts::Action::BarScreenshot, shotcfg::to_shortcut(legacy_shot));
            }
            set_opt(Opt::ShotKey, 0);
        }
        snip::watch_external_capture();
        thread::spawn(|| {
            // every key waits for this thread: a game using all cores must not delay it (#308)
            windows_sys::Win32::System::Threading::SetThreadPriority(windows_sys::Win32::System::Threading::GetCurrentThread(), 15); // THREAD_PRIORITY_TIME_CRITICAL
            let mut hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), GetModuleHandleW(null()), 0);
            // Windows silently drops a low-level hook that once answers too slowly (busy boot), leaving Win+R, Start and
            // Alt+Tab dead with no explorer to fall back on: set it again now and then. Callbacks run only inside
            // GetMessageW on this thread, so swapping here never delivers a key twice.
            SetTimer(null_mut(), 0, 30_000, None);
            let mut m: MSG = zeroed();
            while winrust_common::msg::next(&mut m) {
                if m.message == WM_TIMER {
                    if !REMOTE_FG.load(Relaxed) {
                        let new = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), GetModuleHandleW(null()), 0);
                        if !new.is_null() {
                            if !hook.is_null() {
                                UnhookWindowsHookEx(hook);
                            }
                            hook = new;
                        }
                    }
                }
            }
        });
        let mut m: MSG = zeroed();
        while winrust_common::msg::next(&mut m) {
            if fly::start_admin_key(&m) { continue; }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
