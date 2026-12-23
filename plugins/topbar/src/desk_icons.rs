//! Desktop icons under a top bar: Explorer's desktop icon list (SysListView32) lays its grid out over the whole
//! monitor unless it is told the work area, so a new file on the Desktop (a download) is put in the first grid slot
//! at the screen's top-left corner — behind the bar when the bar sits on the top edge. Explorer's own taskbar sets
//! the list's work area (LVM_SETWORKAREAS); this does the same for the strip a top bar reserves, so Explorer itself
//! keeps new icons below the bar.
//!
//! Scope: only a fixed bar on the top edge needs this. The list is given the work area while such a bar is in place.
//! When the bar is moved to another edge or auto-hide is switched on, the whole monitor is given back — the area
//! Explorer's desktop icon list lays its grid out in when WinRust never touched it (undoing our top-bar work area);
//! a list we never changed is left alone. Every other layout decision stays Explorer's.
//!
//! The list lays its icons out again when the work area changes. Positions already inside the work area are put back
//! as they were; icons that were inside the bar's strip are left in the slots the list picked inside the work area.

use super::*;
use windows_sys::Win32::System::{
    Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
    Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx},
};

const LVM_GETITEMCOUNT: u32 = 0x1004;
const LVM_GETITEMPOSITION: u32 = 0x1010;
const LVM_SETITEMPOSITION32: u32 = 0x1031;
const LVM_SETWORKAREAS: u32 = 0x1041;
const LV_MAX_WORKAREAS: usize = 16;
const LV_TIMEOUT_MS: u32 = 250;

/// Timeout-bounded cross-process message to Explorer's desktop `SysListView32`.
/// Uses `SMTO_ABORTIFHUNG` (without `SMTO_BLOCK`) so incoming sent messages to our `Shell_TrayWnd` are still
/// serviced while waiting and a busy/hung Explorer can never deadlock the bar (`AppHangXProcB1`).
unsafe fn send_lv(lv: HWND, msg: u32, wp: usize, lp: isize) -> Option<usize> {
    let mut res = 0usize;
    (SendMessageTimeoutW(lv, msg, wp, lp, SMTO_ABORTIFHUNG, LV_TIMEOUT_MS, &mut res) != 0).then_some(res)
}

thread_local! {
    static LIST: Cell<HWND> = const { Cell::new(null_mut()) }; // Explorer's desktop icon list
    static DONE: Cell<(HWND, [i32; 4])> = const { Cell::new((null_mut(), [i32::MIN; 4])) }; // list and work area it was really given
}

unsafe extern "system" fn find_view(top: HWND, _: LPARAM) -> i32 {
    let def = FindWindowExW(top, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
    if !def.is_null() {
        let lv = FindWindowExW(def, null_mut(), wide("SysListView32").as_ptr(), null());
        if !lv.is_null() {
            LIST.set(lv);
            return 0;
        }
    }
    1
}

/// Explorer's desktop icon list: under Progman usually, on Windows 11 sometimes under a WorkerW window.
unsafe fn desktop_list() -> HWND {
    let cached = LIST.get();
    if !cached.is_null() && IsWindow(cached) != 0 {
        return cached;
    }
    let mut found = null_mut();
    let prog = FindWindowW(wide("Progman").as_ptr(), null());
    if !prog.is_null() {
        let def = FindWindowExW(prog, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            found = FindWindowExW(def, null_mut(), wide("SysListView32").as_ptr(), null());
        }
    }
    if found.is_null() {
        LIST.set(null_mut());
        EnumWindows(Some(find_view), 0);
        found = LIST.get();
    }
    LIST.set(found);
    found
}

/// The process owning the list is explorer.exe (WinRust's own desktop draws its icons itself and already knows the
/// work area).
unsafe fn is_explorer(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return false;
    }
    let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if h.is_null() {
        return false;
    }
    let mut buf = [0u16; 520];
    let mut n = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
    CloseHandle(h);
    ok && String::from_utf16_lossy(&buf[..n as usize]).to_lowercase().ends_with("explorer.exe")
}

/// The work area the desktop icon list should have in screen coordinates: the one the bar reserves while a fixed bar
/// stands on the top edge, the whole primary monitor otherwise (undoing our top-bar work area after the bar went to
/// another edge or auto-hide was switched on).
fn list_area(work: RECT, full: RECT, top_bar: bool) -> Option<RECT> {
    (full.left <= work.left && work.left < work.right && work.right <= full.right
        && full.top <= work.top && work.top < work.bottom && work.bottom <= full.bottom)
        .then_some(if top_bar { work } else { full })
}

/// Converts a screen-space rectangle into `SysListView32` client coordinates.
/// On multi-monitor setups with a monitor above or to the left of the primary display, the desktop `SysListView32`
/// spans the entire virtual screen so its `(0, 0)` sits at `(lv_origin.0, lv_origin.1)` (negative screen coords),
/// NOT at `(0, 0)` of the primary monitor.
fn to_list_rect(r: RECT, lv_origin: (i32, i32)) -> RECT {
    RECT {
        left: r.left - lv_origin.0,
        top: r.top - lv_origin.1,
        right: r.right - lv_origin.0,
        bottom: r.bottom - lv_origin.1,
    }
}

/// True when an icon at `SysListView32` client position `(x, y)` sits inside the top-bar strip that was just reserved
/// (and therefore should stay in the new slot Explorer picked inside the work area instead of being put back under the bar).
fn in_reserved_strip(x: i32, y: i32, strip_lv: Option<RECT>) -> bool {
    strip_lv.is_some_and(|s| x >= s.left && x < s.right && y >= s.top && y < s.bottom)
}

unsafe extern "system" fn collect_other_monitors(mon: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
    let out = &mut *(lp as *mut Vec<RECT>);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) != 0 && (mi.dwFlags & 1) == 0 && out.len() < LV_MAX_WORKAREAS {
        out.push(mi.rcWork);
    }
    1
}

/// Tells Explorer's desktop icon list the work area for the bar's current placement (see `list_area`). Icons outside the
/// top bar's strip (including icons on secondary monitors) keep their places; ones that were inside the strip are left
/// in the slots the list picked inside the work area. Cached only after the list was really given the work area, so an
/// empty list, a process that could not be opened or an allocation that failed is tried again on the next tick.
pub(super) unsafe fn apply(work: RECT) {
    let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let full = RECT { left: 0, top: 0, right: cx, bottom: cy };
    let top_bar = at_top() && !i18n::style::autohide();
    let Some(want) = list_area(work, full, top_bar) else { return };
    let lv = desktop_list();
    if lv.is_null() {
        return;
    }
    let key = [want.left, want.top, want.right, want.bottom];
    let done = DONE.get();
    if done == (lv, key) {
        return;
    }
    // bar not on the top edge and this list was never changed by us: leave Explorer's own layout as it is
    let whole_screen = key == [full.left, full.top, full.right, full.bottom];
    if whole_screen && done.0 != lv {
        DONE.set((lv, key));
        return;
    }
    if !is_explorer(lv) {
        DONE.set((lv, key));
        return;
    }
    let mut lv_rc: RECT = zeroed();
    if GetWindowRect(lv, &mut lv_rc) == 0 {
        return;
    }
    let lv_origin = (lv_rc.left, lv_rc.top);
    let mut pid = 0u32;
    GetWindowThreadProcessId(lv, &mut pid);
    let h = OpenProcess(0x0008 | 0x0010 | 0x0020, 0, pid); // VM_OPERATION | VM_READ | VM_WRITE
    if h.is_null() {
        return; // not cached: the next tick tries again
    }
    let mem = VirtualAllocEx(h, null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if mem.is_null() {
        CloseHandle(h);
        return; // not cached: the next tick tries again
    }
    let Some(count_raw) = send_lv(lv, LVM_GETITEMCOUNT, 0, 0) else {
        VirtualFreeEx(h, mem, 0, MEM_RELEASE);
        CloseHandle(h);
        return; // Explorer busy/hung: retry on next tick
    };
    let count = count_raw as i32;
    let mut before: Vec<(i32, i32)> = Vec::new();
    if count > 0 && count <= 4096 {
        before.reserve(count as usize);
        let mut timeouts = 0u32;
        for i in 0..count {
            let mut pt: POINT = zeroed();
            match send_lv(lv, LVM_GETITEMPOSITION, i as usize, mem as isize) {
                Some(r) => {
                    timeouts = 0;
                    let ok = r != 0 && ReadProcessMemory(h, mem, &mut pt as *mut _ as *mut _, size_of::<POINT>(), null_mut()) != 0;
                    before.push(if ok { (pt.x, pt.y) } else { (i32::MIN, i32::MIN) });
                }
                None => {
                    timeouts += 1;
                    if timeouts >= 3 {
                        VirtualFreeEx(h, mem, 0, MEM_RELEASE);
                        CloseHandle(h);
                        return;
                    }
                    before.push((i32::MIN, i32::MIN));
                }
            }
        }
    }
    let set_ok = if whole_screen {
        // Hand work-area ownership back to Explorer across all monitors.
        send_lv(lv, LVM_SETWORKAREAS, 0, 0).is_some()
    } else {
        // Include secondary monitors' work areas too so icons placed on other monitors are never ejected onto primary.
        let mut screen_areas = Vec::with_capacity(LV_MAX_WORKAREAS);
        screen_areas.push(want);
        EnumDisplayMonitors(null_mut(), null(), Some(collect_other_monitors), &mut screen_areas as *mut Vec<RECT> as isize);
        let lv_areas: Vec<RECT> = screen_areas.into_iter().map(|r| to_list_rect(r, lv_origin)).collect();
        let rc_buf = mem.cast::<u8>().add(256);
        WriteProcessMemory(
            h,
            rc_buf as *mut core::ffi::c_void,
            lv_areas.as_ptr() as *const _,
            lv_areas.len() * size_of::<RECT>(),
            null_mut(),
        );
        // an empty list gets the work area too: the first icon created later then lands inside it
        send_lv(lv, LVM_SETWORKAREAS, lv_areas.len(), rc_buf as isize).is_some()
    };
    if !set_ok {
        VirtualFreeEx(h, mem, 0, MEM_RELEASE);
        CloseHandle(h);
        return;
    }
    let strip_lv = (top_bar && want.top > full.top).then(|| {
        to_list_rect(RECT { left: full.left, top: full.top, right: full.right, bottom: want.top }, lv_origin)
    });
    // the list has re-laid its icons: put every icon outside the reserved top strip back where it was
    let mut timeouts = 0u32;
    for (i, &(x, y)) in before.iter().enumerate() {
        if x == i32::MIN || in_reserved_strip(x, y, strip_lv) {
            continue;
        }
        let pt = POINT { x, y };
        if WriteProcessMemory(h, mem, &pt as *const POINT as *const _, size_of::<POINT>(), null_mut()) != 0 {
            if send_lv(lv, LVM_SETITEMPOSITION32, i, mem as isize).is_none() {
                timeouts += 1;
                if timeouts >= 3 {
                    break;
                }
            } else {
                timeouts = 0;
            }
        }
    }
    VirtualFreeEx(h, mem, 0, MEM_RELEASE);
    CloseHandle(h);
    DONE.set((lv, key)); // only after the list was really given the work area
}

/// Called once a second: re-applies the work area when Explorer's desktop icon list was created again (an Explorer
/// restart), since the list exists only after the shell came up.
pub(super) unsafe fn ensure() {
    let (left, top, right, bottom) = BAR_WORK.get();
    apply(RECT { left, top, right, bottom });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(r: RECT) -> (i32, i32, i32, i32) {
        (r.left, r.top, r.right, r.bottom)
    }

    #[test]
    fn a_top_bar_gets_its_work_area_and_anything_else_gets_the_whole_monitor_back() {
        let full = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let top = RECT { left: 0, top: 60, right: 1920, bottom: 1080 };
        let bottom = RECT { left: 0, top: 0, right: 1920, bottom: 1020 };
        let left = RECT { left: 60, top: 0, right: 1920, bottom: 1080 };
        for (x, y) in [(-1920, 0), (1920, 0), (0, -1080), (0, 1080)] {
            let other = RECT { left: x, top: y, right: x + 1920, bottom: y + 1080 };
            assert!(list_area(other, full, true).is_none());
        }
        assert_eq!(t(list_area(top, full, true).unwrap()), t(top)); // fixed top bar: the reserved strip
        assert_eq!(t(list_area(bottom, full, false).unwrap()), t(full)); // bar on another edge: undo the top-bar area
        assert_eq!(t(list_area(left, full, false).unwrap()), t(full)); // side bar: same
        assert_eq!(t(list_area(full, full, false).unwrap()), t(full)); // auto-hide switched on: same
    }

    #[test]
    fn converts_primary_work_area_to_listview_coords_with_monitor_above_or_left() {
        // Secondary monitor above primary: SysListView32 origin is (0, -1440), so primary (0, 60..1440)
        // must map to ListView (0, 1500..2880), NOT (0, 60..1440) which lands on the secondary monitor.
        let top = RECT { left: 0, top: 60, right: 3440, bottom: 1440 };
        assert_eq!(t(to_list_rect(top, (0, -1440))), (0, 1500, 3440, 2880));
        // Secondary monitor on the left: SysListView32 origin is (-1920, 0).
        assert_eq!(t(to_list_rect(top, (-1920, 0))), (1920, 60, 5360, 1440));
        // Icons on the secondary monitor or below the top bar on primary are preserved; only the strip moves.
        let strip = Some(to_list_rect(RECT { left: 0, top: 0, right: 3440, bottom: 60 }, (0, -1440)));
        assert!(in_reserved_strip(100, 1460, strip)); // inside primary top strip (screen y = 20)
        assert!(!in_reserved_strip(100, 1560, strip)); // primary below top bar (screen y = 120)
        assert!(!in_reserved_strip(100, 100, strip)); // secondary monitor above (screen y = -1340)
    }
}
