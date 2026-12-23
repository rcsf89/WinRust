//! topbar: main bar window procedure.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == SNIP && matches!(wp, 0 | 1 | 3 | 6) { clip::hint::dismiss(); }
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) { drop_target::bar_press(msg == WM_LBUTTONDOWN); } // a held click of our own is no file drag
    if msg == i18n::shortcuts::msg() {
        i18n::shortcuts::reload(); // the shortcut settings changed: the keyboard hook reads the cached table
        settings::invalidate();
        hist::invalidate();
        return 0;
    }
    if msg == WM_SETTINGCHANGE {
        clear_clock_date(); // regional formats can change during the day
        // Send the usual style notification once, so open plugins also rebuild their text fonts.
        if wp == SPI_SETNONCLIENTMETRICS as usize && BAR.load(Relaxed) == hwnd as isize {
            i18n::style::broadcast();
        }
    }
    if (msg == WM_THEMECHANGED || (msg == WM_SETTINGCHANGE && wp == 0)) && i18n::style::refresh_windows_look() {
        // A saved look can change the bar's shape and opacity too, not just its RGB palette.
        if BAR.load(Relaxed) != 0 { relook(true); }
        i18n::style::broadcast();
        fly::invalidate();
        for popup in [SWWND.get(), thumbs::PVWND.get(), TIPWND.get(), TRAYFLY.get()] {
            if !popup.is_null() && IsWindowVisible(popup) != 0 { InvalidateRect(popup, null(), 0); }
        }
    }
    // another program (Settings) changed the look: the bar moves, resizes and repaints at once
    if msg == i18n::style::msg() && BAR.load(Relaxed) == hwnd as isize {
        i18n::style::reload();
        reload_icons();
        relook(true);
        second::invalidate();
        fly::invalidate();
    }
    if msg != 0 && msg == SH_MSG.get() {
        if wp == 5 && lp != 0 {
            return min_rect(lp as usize, hwnd) as isize; // HSHELL_GETMINRECT
        }
        // Without Explorer, nobody handles shell-level APPCOMMANDs (media keys, Calculator, Mail, etc., #572).
        if wp == HSHELL_APPCOMMAND as usize && !EXPLORER_UP.load(Relaxed) {
            return handle_appcommand(hwnd, appcommand_of(lp)) as isize;
        }
        let w = lp as HWND;
        match wp {
            0x8006 => {
                FLASH.with_borrow_mut(|f| if !f.contains(&w) { f.push(w) }); // HSHELL_FLASH
            }
            4 | 0x8004 | 2 => FLASH.with_borrow_mut(|f| f.retain(|&x| x != w)), // activated (HSHELL_WINDOWACTIVATED / RUDEAPPACTIVATED), destroyed
            _ => return 0,
        }
        sync_attention(hwnd);
        return 0;
    }
    if msg != 0 && msg == TB_MSG.get() {
        // also our own announce(): act only when explorer's taskbar is a new window (explorer restarted / came back)
        let t = tray()[0];
        if !t.is_null() && t != EXP_TRAY.get() {
            appbar_new(hwnd);
            hide_taskbar();
            place(hwnd);
        }
        return 0;
    }
    match msg {
        WM_INPUT => {
            touchpad::input(lp);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        msg if msg == winrust_common::fg::WM_FORCE => {
            winrust_common::fg::take_foreground(hwnd);
            return 0;
        }
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        WM_TIMER => bar_timer::on_timer(hwnd, wp),
        EXPLORER_GONE => explorer_gone(hwnd),
        CLOSE_HOST => if wp == 0 { release_host(hwnd); } else { restore_host(); },
        ATTENTION_CHANGED => sync_attention(hwnd),
        LANG_READY => lang_ready(hwnd),
        START_CHANGED => {
            fs_update(hwnd);
            // a game can sit topmost over a bar that never hid: Start came up alone, without it. Raise the bar with Start
            if fly::is_open(fly::Kind::Start) {
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        WIN_START => fly::toggle(fly::Kind::Start),
        ALT_TAB => alt_tab(wp == 1),
        WIN_TAB => toggle_task_grid(),
        WIN_NUM => win_num(wp),
        WIN_ARROW => win_arrow(wp, lp == 1),
        WIN_MIN => min_windows(wp),
        WIN_X => start_menu(tip_cx(&bar_layout(hwnd), 0)),
        FOCUS_WIN if IsWindow(wp as HWND) != 0 => {
            bring(wp as HWND);
            SetForegroundWindow(wp as HWND);
        }
        WIN_V => {
            let (x, w) = bar_x_w();
            hist::show(hwnd, x + w / 2);
        }
        WIN_EMOJI => emoji::show(),
        0x031D => hist::on_update(hwnd), // WM_CLIPBOARDUPDATE
        hist::READ => hist::read_done(),
        NEXT_LANG => next_lang(hwnd, wp == 1),
        TILE_WINDOWS => tile_windows(),
        ALT_UP if wp == 2 => alt_close(SW.with_borrow(|(_, i)| *i)),
        ALT_UP => alt_done(wp == 1),
        TOAST => {
            let fresh: Vec<notif::Note> = notif::FRESH.lock().unwrap().drain(..).collect();
            if let Some(n) = fresh.last() {
                island::note(&n.app, &n.text);
            }
            let text = fresh.iter().map(|n| format!("{}\n{}", n.app, n.text)).collect::<Vec<_>>().join("\n\n");
            if !text.is_empty() && !fly::any_open() && show_tip(text, tip_cx(&bar_layout(hwnd), CLOCK), false) {
                SetTimer(hwnd, 6, 6000, None);
            }
        }
        SNIP if wp == 8 => clip::pin::global(lp as usize),
        SNIP if wp == 9 => say(hwnd, t!("Нет изображения или текста", "No image or text in the clipboard", ja: "クリップボードに画像もテキストもありません", pt: "Não há imagem nem texto na área de transferência", zh: "剪贴板中没有可贴出的图片或文字", cs: "Ve schránce není obrázek ani text", es: "No hay imágenes ni texto en el portapapeles", de: "Kein Bild oder Text in der Zwischenablage", fr: "Aucune image ni aucun texte dans le presse-papiers", tr: "Panoda görüntü veya metin yok", tw: "剪貼簿中沒有圖片或文字", ko: "클립보드에 이미지나 텍스트가 없습니다").into()),
        SNIP if wp == 10 => say(hwnd, t!("Вернуть мышь можно в настройках снимков", "Restore mouse input in Screenshots settings", ja: "スクリーンショット設定でマウス操作を元に戻せます", pt: "Reative o mouse nas configurações de captura de tela", zh: "可在截图设置中恢复贴图的鼠标操作", cs: "Ovládání myší obnovíte v nastavení snímků obrazovky", es: "Restablece el uso del ratón en los ajustes de capturas de pantalla", de: "Maussteuerung in den Screenshot-Einstellungen wieder aktivieren", fr: "Réactivez la souris dans les paramètres des captures d’écran", tr: "Ekran görüntüsü ayarlarından fare girişini geri yükleyin", tw: "可在螢幕擷取設定中還原滑鼠操作", ko: "스크린샷 설정에서 마우스 입력을 복원하세요").into()),
        SNIP if wp == 11 => clip::hint::show(hwnd, lp != 0),
        SNIP if wp == 1 && !prtsc_region() => screenshot_notice(hwnd, false),
        SNIP if wp == 3 => screenshot_notice(hwnd, true), // Alt: the window in front
        SNIP if wp == 4 => upload_notice(hwnd),
        SNIP if wp == 2 => clip_notice(hwnd),
        SNIP if wp == 5 => clip::text_notice(hwnd), // OCR of the selection: copied, or why not
        SNIP if wp == 7 => rec_notice(hwnd),
        SNIP if wp == 6 && rec::running() => rec::stop(), // Win+Shift+R again
        SNIP => {
            // the screen is copied as it is now: an open menu is in the picture, and the dimmed copy then covers
            // everything of ours (the desktop corner would take the selection's first click)
            mac::corner_hide();
            clip::start(wp == 6);
        }
        VOLKEY => {
            if wp == 2 { toggle_mute() } else { add_volume(if wp == 0 { 4 } else { -4 }) }
            KillTimer(hwnd, 2);
            if show_tip(vol_tip(), tip_cx(&bar_layout(hwnd), VOL_I), false) {
                SetTimer(hwnd, 6, 1200, None);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_DROPFILES => on_drop(hwnd, wp as HDROP),
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED => {
            bar_input::on_input(hwnd, msg, wp, lp);
        }
        CALLBACK => {
            if wp == ABN_FULLSCREENAPP as usize {
                fs_update(hwnd);
            } else if wp == ABN_POSCHANGED as usize && work_area_drifted() && may_fix_drift() {
                place(hwnd);
            }
        }
        WM_DPICHANGED => {
            // An auto-hidden bar waits past the edge of its monitor. With another monitor there at a different scale, every
            // slide crosses between them and sends this, though no display changed: closing the panels shut Start the moment
            // Win opened it. Only the scale of the bar's own monitor counts, not the one of the monitor it is passing over.
            let s = main_bar_scale();
            if (SCALE.get() - s).abs() < 0.001 {
                return 0;
            }
            fly::close_now();
            liquid::refresh(hwnd);
            reset_drift_gate();
            DISPLAY_AT.set(now_ms());
            barmon::apply();
            apply_main_scale(s);
            place(hwnd);
        }
        WM_DISPLAYCHANGE => {
            fly::close_now();
            liquid::refresh(hwnd);
            reset_drift_gate();
            DISPLAY_AT.set(now_ms());
            barmon::apply(); // the chosen monitor may have come, gone or moved
            if !apply_main_scale(main_bar_scale()) {
                second::clear_icons();
            }
            place(hwnd);
        }
        // the wallpaper changed: the glass shows the new one (a moment later, once it is on screen)
        WM_SETTINGCHANGE if wp == 0x14 && mac_dock() => {
            SetTimer(hwnd, 43, 700, None);
        }
        WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {
            if work_area_drifted() && may_fix_drift() { fix_work_area_drift(hwnd); }
        }
        WM_DESTROY => {
            events::unhook_toast();
            lang::stop();
            drop_target::uninstall(hwnd);
            let mut ab: APPBARDATA = zeroed();
            ab.cbSize = size_of::<APPBARDATA>() as u32;
            ab.hWnd = hwnd;
            SHAppBarMessage(ABM_REMOVE, &mut ab);
            let [l, t, r, b] = barmon::rect();
            set_work_area(RECT { left: l, top: t, right: r, bottom: b }); // ours: give the strip back
            second::release();
            release_host(hwnd);
            show_taskbar(OLD_STATE.get());
            forget_taskbar_state();
            rec::finish(); // a recording's file does not play until it is closed
            announce(); // icons go back to explorer's tray
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
