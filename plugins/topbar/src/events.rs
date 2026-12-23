//! topbar: window events and the keyboard hook helpers.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    pub(super) static APP_FG: Cell<HWND> = const { Cell::new(null_mut()) }; // last foreground window that is not ours: the language button acts on it
    static TOAST_HOOK: Cell<(u32, windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK)> = const { Cell::new((0, null_mut())) }; // LOCATIONCHANGE hook scoped to ShellExperienceHost.exe
    static LAST_TOAST_MOVE: Cell<(HWND, i32, i32, u64)> = const { Cell::new((null_mut(), 0, 0, 0)) }; // debounce back-to-back async moves
}

/// Computes a shifted top-left `(x, y)` that keeps a floating notification popup (`r`) out of the reserved bar
/// strip (`mon` minus `work`) without resizing it. Returns `None` when no shift is needed or the window is not a
/// small notification surface.
pub(super) fn toast_clear_pos(r: [i32; 4], mon: [i32; 4], work: [i32; 4]) -> Option<(i32, i32)> {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    let (mw, mh) = (mon[2] - mon[0], mon[3] - mon[1]);
    let (ww, wh) = (work[2] - work[0], work[3] - work[1]);
    if w <= 10 || h <= 10 || mw <= 0 || mh <= 0 || ww < w || wh < h || work == mon {
        return None;
    }
    if w > (mw * 3) / 4 || h > (mh * 3) / 4 {
        return None;
    }
    let mut x = r[0];
    let mut y = r[1];
    if work[3] < mon[3] && r[3] > work[3] {
        y = (work[3] - h).max(work[1]);
    } else if work[1] > mon[1] && r[1] < work[1] {
        y = work[1];
    }
    if work[2] < mon[2] && r[2] > work[2] {
        x = (work[2] - w).max(work[0]);
    } else if work[0] > mon[0] && r[0] < work[0] {
        x = work[0];
    }
    ((x, y) != (r[0], r[1])).then_some((x, y))
}

unsafe fn is_core_window(w: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32) as usize;
    const CORE: &[u16] = &[
        b'W' as u16, b'i' as u16, b'n' as u16, b'd' as u16, b'o' as u16, b'w' as u16, b's' as u16, b'.' as u16,
        b'U' as u16, b'I' as u16, b'.' as u16, b'C' as u16, b'o' as u16, b'r' as u16, b'e' as u16, b'.' as u16,
        b'C' as u16, b'o' as u16, b'r' as u16, b'e' as u16, b'W' as u16, b'i' as u16, b'n' as u16, b'd' as u16,
        b'o' as u16, b'w' as u16,
    ];
    n == CORE.len() && buf[..n] == *CORE
}

/// Keeps Windows' `ShellExperienceHost.exe` toast CoreWindow outside the bar's reserved work-area strip.
/// Without Explorer's XAML taskbar, Windows anchors toasts to the raw monitor bottom (covering the bar).
unsafe fn keep_toast_clear(w: HWND) {
    if IsWindowVisible(w) == 0 {
        return;
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(w, 14, &mut cloaked as *mut u32 as _, 4) == 0 && cloaked != 0 {
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(w, &mut r) == 0 {
        return;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let mon = [mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom];
    let work = [mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom];
    if let Some((nx, ny)) = toast_clear_pos([r.left, r.top, r.right, r.bottom], mon, work) {
        let now = now_ms();
        let (lw, lx, ly, lt) = LAST_TOAST_MOVE.get();
        if lw == w && lx == nx && ly == ny && now.saturating_sub(lt) < 50 {
            return;
        }
        LAST_TOAST_MOVE.set((w, nx, ny, now));
        // SWP_ASYNCWINDOWPOS is mandatory for cross-process windows: a synchronous SetWindowPos blocks the bar's
        // UI thread waiting on ShellExperienceHost and deadlocks (AppHangXProcB1) if it is querying Shell_TrayWnd.
        SetWindowPos(w, null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}

unsafe extern "system" fn toast_loc_event(
    _: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK,
    _: u32,
    w: HWND,
    id: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if id == 0 && child == 0 && !w.is_null() && is_core_window(w) {
        keep_toast_clear(w);
    }
}

unsafe fn ensure_toast_hook(pid: u32) {
    if pid == 0 {
        return;
    }
    let (cur_pid, cur_hook) = TOAST_HOOK.get();
    if cur_pid == pid && !cur_hook.is_null() {
        return;
    }
    if !cur_hook.is_null() {
        windows_sys::Win32::UI::Accessibility::UnhookWinEvent(cur_hook);
    }
    // Scoped strictly to ShellExperienceHost's PID: zero LOCATIONCHANGE traffic from the rest of the desktop.
    let hook = windows_sys::Win32::UI::Accessibility::SetWinEventHook(
        0x800B,
        0x800B,
        null_mut(),
        Some(toast_loc_event),
        pid,
        0,
        2,
    );
    TOAST_HOOK.set((if hook.is_null() { 0 } else { pid }, hook));
}

/// Attaches the toast location hook at startup if `ShellExperienceHost.exe` already owns a CoreWindow.
pub(super) unsafe fn init_toast_hook() {
    let cls = wide("Windows.UI.Core.CoreWindow");
    let mut h = null_mut();
    loop {
        h = FindWindowExW(null_mut(), h, cls.as_ptr(), null());
        if h.is_null() {
            break;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != 0 && i18n::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("shellexperiencehost.exe")) {
            ensure_toast_hook(pid);
            keep_toast_clear(h);
            break;
        }
    }
}

pub(super) unsafe fn unhook_toast() {
    let (_, hook) = TOAST_HOOK.replace((0, null_mut()));
    if !hook.is_null() {
        windows_sys::Win32::UI::Accessibility::UnhookWinEvent(hook);
    }
}

unsafe fn maybe_watch_toast(ev: u32, w: HWND) {
    if !matches!(ev, 0x8002 | 0x8018) || !is_core_window(w) {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    if pid != 0 && i18n::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("shellexperiencehost.exe")) {
        ensure_toast_hook(pid);
        keep_toast_clear(w);
    }
}

/// The app window the user is typing in: the foreground window, or, while our own bar / panel / menu holds the
/// foreground (after a right click, a closed Start...), the last app window that had it.
pub(super) unsafe fn app_window() -> HWND {
    let fg = GetForegroundWindow();
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if !fg.is_null() && pid != std::process::id() {
        APP_FG.set(fg);
        return fg;
    }
    let last = APP_FG.get();
    if IsWindow(last) != 0 { last } else { fg }
}

/// Repaints (GDI+, the costly part) only when something shown changed; `tick`: every 10th tick anyway as a safety net.
pub(super) unsafe fn repaint_if_changed(hwnd: HWND, tick: bool) {
    if tick && mac_dock() {
        mac::tick(hwnd);
    } else if tick {
        mac::corner_hide();
    }
    let (last, quiet) = SIG.get();
    let s = view_sig();
    if s != last || (tick && quiet >= 10) {
        SIG.set((s, 0));
        InvalidateRect(hwnd, null(), 0);
        second::invalidate();
    } else if tick {
        SIG.set((s, quiet + 1));
    }
}

/// Centers Windows' `OpenWith.exe` dialog once when it opens (it can spawn off-screen without Explorer as the shell).
/// If the user later drags the dialog, it stays where they put it until closed and reopened.
unsafe fn center_open_with_once(ev: u32, w: HWND) {
    use std::sync::atomic::AtomicUsize;
    static LAST_HWND: AtomicUsize = AtomicUsize::new(0);
    let key = w as usize;
    if ev == 0x8001 {
        if LAST_HWND.load(Relaxed) == key {
            LAST_HWND.store(0, Relaxed);
        }
        return;
    }
    if !matches!(ev, 0x0003 | 0x8002 | 0x8018) || LAST_HWND.load(Relaxed) == key || GetAncestor(w, GA_PARENT) != GetDesktopWindow() {
        return;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(w, &mut pid);
    if pid != 0 && i18n::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("openwith.exe")) && i18n::place::reposition_dialog(w as _, true) {
        LAST_HWND.store(key, Relaxed);
    }
}

/// Window events (WINEVENT_OUTOFCONTEXT: delivered on the bar's thread inside GetMessageW). Instead of enumerating every
/// window twice a second, the bar looks again ~30 ms after something that can change a button happened.
pub(super) unsafe extern "system" fn win_event(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    if id != 0 || child != 0 || w.is_null() {
        return; // only whole windows (not carets, cursors, parts of controls)
    }
    center_open_with_once(ev, w);
    maybe_watch_toast(ev, w);
    if ev == 0x8001 || (ev == 0x8003 && IsWindowVisible(w) == 0) {
        snap_group::remove_window(w);
        sw_remove_window(w); // EVENT_OBJECT_DESTROY / HIDE (including apps that close to the tray)
        drop_target::note_window(w, false); // gone or hidden: a drag can bring it no more
    }
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    let known = || BTNS.with_borrow(|b| b.iter().any(|b| b.wins.contains(&w)));
    let top = || GetAncestor(w, GA_PARENT) == GetDesktopWindow();
    let relevant = match ev {
        0x0003 => {
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            if w == GetForegroundWindow() {
                tray_foreground_changed(w, pid);
                update_remote_fg(w);
                touchpad::foreground(w); // Explorer's own switcher during a three-finger swipe that opened ours
                drop_target::note_window(w, true); // the activation history a drag's bring picks from
            }
            if pid == windows_sys::Win32::System::Threading::GetCurrentProcessId() { return; }
            if crate::run::suppressing_stock_start() && crate::run::is_stock_start(w) {
                let launcher = crate::run::launcher_hwnd();
                let prev = APP_FG.get();
                let valid_prev = !prev.is_null() && IsWindow(prev) != 0 && IsWindowVisible(prev) != 0 && !crate::run::is_stock_start(prev);
                let target = fly::current_hwnd()
                    .or_else(|| (!launcher.is_null() && IsWindowVisible(launcher) != 0).then_some(launcher))
                    .or_else(|| valid_prev.then_some(prev));
                if let Some(target) = target.filter(|&t| t != w) {
                    crate::run::allow_fg(target);
                    force_fg(target);
                }
            } else {
                APP_FG.set(w);
            }
            island::wake(); // back on top of the newly active app at once
            shelf::update(); // the dot under the app in front
            fs_update(bar); // EVENT_SYSTEM_FOREGROUND: the active button and fullscreen may change
            true
        }
        0x8001 => known(),                                                   // destroyed: it can no longer be asked anything, but it may be one of ours
        0x800C => (uncombine() && known()) || (!known() && top()),            // title set: update labels or add a newly titled window
        _ => top() || known(),       // created, shown, hidden, cloaked, uncloaked, minimized, restored
    };
    if relevant && !WIN_DIRTY.replace(true) {
        SetTimer(bar, 8, 30, None);
    }
}

/// Hash of the window buttons, tray icons and system status.
pub(super) unsafe fn view_sig() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    crate::devbat::list().hash(&mut h);
    BTNS.with_borrow(|b| b.iter().for_each(|b| (b.pin, b.icon as usize, &b.title, b.wins.iter().map(|&w| (w as usize, IsIconic(w))).collect::<Vec<_>>()).hash(&mut h)));
    (uncombine(), GetForegroundWindow() as usize, BAT.get(), (CHARGING.load(Relaxed), SAVER.load(Relaxed)), VOL.get(), WIFI.get(), INET.get(), EXPLORER_UP.load(Relaxed), clock_texts(), i18n::style::glass_cfg(), i18n::style::icon_size(), i18n::style::custom_colors()).hash(&mut h);
    PINS.with_borrow(|pins| pins.iter().for_each(|p| (p.icon as usize, p.file_manager).hash(&mut h)));
    TAPPS.with_borrow(|t| t.iter().for_each(|x| (x.hwnd as usize, x.uid, x.icon as usize, x.hidden, &x.tip).hash(&mut h)));
    h.finish()
}

/// Presses the keys in order, releases them in reverse (e.g. Win+A).
pub(super) unsafe fn keys(vks: &[u16]) {
    let send = |vk: u16, up: bool| {
        let mut i: INPUT = zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        SendInput(1, &i, size_of::<INPUT>() as i32);
    };
    vks.iter().for_each(|&v| send(v, false));
    vks.iter().rev().for_each(|&v| send(v, true));
}

#[cfg(test)]
mod toast_clear_tests {
    use super::toast_clear_pos;

    const MON: [i32; 4] = [0, 0, 3440, 1440];

    #[test]
    fn lifts_bottom_right_toast_above_bottom_bar() {
        let work = [0, 0, 3440, 1380];
        assert_eq!(toast_clear_pos([2945, 1250, 3440, 1440], MON, work), Some((2945, 1190)));
        // Once lifted above the bar, subsequent location events are a no-op (no feedback loop).
        assert_eq!(toast_clear_pos([2945, 1190, 3440, 1380], MON, work), None);
        // Stacked toasts that grow taller still sit flush on work.bottom.
        assert_eq!(toast_clear_pos([2945, 1060, 3440, 1440], MON, work), Some((2945, 1000)));
    }

    #[test]
    fn handles_top_right_left_bars_and_ignores_non_toasts() {
        // Right vertical bar shifts toast left.
        assert_eq!(toast_clear_pos([2945, 1250, 3440, 1440], MON, [0, 0, 3380, 1440]), Some((2885, 1250)));
        // Top bar does not move a bottom-right toast, but pushes a top-overlapping popup down.
        assert_eq!(toast_clear_pos([2945, 1250, 3440, 1440], MON, [0, 60, 3440, 1440]), None);
        assert_eq!(toast_clear_pos([2945, 0, 3440, 190], MON, [0, 60, 3440, 1440]), Some((2945, 60)));
        // Auto-hide / floating bar (no reserved work strip) changes nothing.
        assert_eq!(toast_clear_pos([2945, 1250, 3440, 1440], MON, MON), None);
        // Zero-height uncloak placeholder, 1x1 host window, and fullscreen surfaces are ignored.
        assert_eq!(toast_clear_pos([2945, 1440, 3440, 1440], MON, [0, 0, 3440, 1380]), None);
        assert_eq!(toast_clear_pos([0, 0, 1, 1], MON, [0, 0, 3440, 1380]), None);
        assert_eq!(toast_clear_pos([0, 0, 3440, 1440], MON, [0, 0, 3440, 1380]), None);
    }
}
