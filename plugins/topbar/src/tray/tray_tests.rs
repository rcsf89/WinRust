//! topbar: tray unit tests.

use super::*;

#[cfg(test)]
mod tray_cases {
    use super::*;
    use super::super::msg::*;
    use super::super::order::*;
    use super::super::proc::*;

    #[test]
    fn the_hide_list_matches_by_exe_name_or_guid() {
        let g = [1u8; 16];
        let hex: String = g.iter().map(|b| format!("{b:02x}")).collect();
        assert!(hidden_line("steam.exe", &[0; 16], "steam.exe"));
        assert!(hidden_line("STEAM.EXE", &[0; 16], "steam.exe"), "exe names compare case-insensitively");
        assert!(hidden_line(&format!("# mine\n{hex}\n"), &g, "other.exe"));
        assert!(!hidden_line("00000000000000000000000000000000", &[0; 16], "x.exe"), "a zero GUID is no identity");
        assert!(!hidden_line("# steam.exe\n", &[0; 16], "steam.exe"), "a comment hides nothing");
    }

    #[test]
    fn the_chevron_takes_a_slot_only_when_it_has_icons_to_show() {
        assert_eq!(tray_slot(0, true), 1); // chevron first, icon after it
        assert_eq!(tray_slot(0, false), 0); // nothing hidden: the first kept icon starts at the edge
        assert_eq!(tray_slot(2, false), 2);
    }

    #[test]
    fn single_kept_icon_without_hidden_icons_stays_inside_its_one_slot() {
        let prior_shown = SHOWN.replace(Some(vec!["deepseek.exe".into()]));
        let prior_apps = TAPPS.replace(vec![TIcon {
            hwnd: null_mut(),
            uid: 1,
            guid: [0; 16],
            pid: 0,
            icon: null_mut(),
            cb: 0,
            ver: 0,
            hidden: false,
            standard_tip: false,
            tip: "DeepSeek Harness".into(),
            key: "deepseek.exe".into(), overflow_key: "1:deepseek.exe".into(),
        }]);
        assert!(!chevron_shown());
        assert_eq!(tray_count(), 1);
        assert_eq!(tray_slot(0, chevron_shown()), 0);
        // Hit-testing maps slot 0 to TAPP + 1 when the chevron is absent; tip_cx must map it back to slot 0.
        assert_eq!((1 - i32::from(!chevron_shown())).max(0), 0);
        SHOWN.set(prior_shown);
        TAPPS.set(prior_apps);
    }

    #[test]
    fn the_notify_window_spans_the_tray_to_the_clock_across_the_bar() {
        let bar = RECT { left: 0, top: 0, right: 1920, bottom: 48 };
        let n = notify_rect((1500, 1900), bar, false);
        assert_eq!((n.left, n.top, n.right, n.bottom), (1500, 0, 1900, 48));
        let side = RECT { left: 0, top: 0, right: 56, bottom: 1080 }; // a bar on the left or right edge runs downwards
        let n = notify_rect((700, 1060), side, true);
        assert_eq!((n.left, n.top, n.right, n.bottom), (0, 700, 56, 1060));
    }

    #[test]
    fn a_dragged_icon_takes_the_targets_place() {
        let mut v: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        move_key(&mut v, "a", "c");
        assert_eq!(v, ["b", "c", "a"]);
        move_key(&mut v, "a", "b");
        assert_eq!(v, ["a", "b", "c"]);
        move_key(&mut v, "a", "gone");
        assert_eq!(v, ["a", "b", "c"]);
    }

    #[test]
    fn dropping_a_hidden_icon_moves_it_without_clicking_or_changing_visibility() {
        let path = std::env::temp_dir().join(format!("WinRust-overflow-test-{}.txt", std::process::id()));
        std::fs::write(&path, "offline").unwrap();
        let prior = OVER_ORDER.replace(OverflowOrder::read(path.clone()));
        let prior_all = TEST_SHOW_ALL.replace(Some(false));
        let shown = SHOWN.replace(None);
        unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(), WS_POPUP | WS_VISIBLE,
                -28000, -26000, 130, 96, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            let cb = WM_APP + 17;
            let add = |exe, uid, hwnd| TAPPS.with_borrow_mut(|icons| {
                let overflow_key = overflow_key(icons, exe, uid, [0; 16], hwnd);
                icons.push(TIcon { hwnd, uid, guid: [0; 16], pid: 0, icon: null_mut(), cb, ver: 0, hidden: false,
                    standard_tip: false, tip: String::new(), key: "app.exe".into(), overflow_key });
            });
            let apps = TAPPS.take();
            add(r"c:\a\app.exe", 1, w);
            let child = || CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_CHILD, 0, 0, 1, 1, w, null_mut(), GetModuleHandleW(null()), null());
            let (other, twin) = (child(), child());
            assert!(!other.is_null() && !twin.is_null());
            add(r"c:\b\app.exe", 1, other);
            let at = (fly_px(18) << 16 | fly_px(18)) as LPARAM;
            let dest = at + fly_px(FCELL) as LPARAM;
            fly_proc(w, WM_LBUTTONDOWN, 0, at);
            fly_proc(w, WM_MOUSEMOVE, 0, dest);
            fly_proc(w, WM_LBUTTONUP, 0, dest);
            assert_eq!(over_idx(), [1, 0]);
            assert_eq!(PeekMessageW(&mut MSG::default(), w, cb, cb, PM_REMOVE), 0);
            assert!(bar_idx().is_empty());
            add(r"c:\a\app.exe", 3, w);
            OVER_ORDER.set(OverflowOrder::read(path.clone()));
            assert_eq!(over_idx(), [1, 0, 2]);
            assert_eq!(OVER_ORDER.with_borrow(|o| o.keys.clone()), ["offline", r"1:c:\b\app.exe", r"1:c:\a\app.exe"]);
            add(r"c:\a\app.exe", 1, twin); // same path and uid as slot 1, different window
            fly_proc(w, WM_LBUTTONDOWN, 0, at + 3 * fly_px(FCELL) as LPARAM);
            fly_proc(w, WM_LBUTTONUP, 0, at);
            assert_eq!(over_idx(), [3, 1, 0, 2]); // one twin moved, not the whole group
            assert!(!std::fs::read_to_string(&path).unwrap().contains('\0'));
            fly_proc(w, WM_LBUTTONDOWN, 0, at);
            fly_proc(w, WM_CANCELMODE, 0, 0);
            fly_proc(w, WM_LBUTTONUP, 0, dest);
            assert_eq!(over_idx(), [3, 1, 0, 2]);
            TAPPS.with_borrow_mut(|icons| { icons.remove(3); icons.remove(0); }); // both twins exit, no reload or intervening drag
            add(r"c:\a\app.exe", 1, child());
            add(r"c:\a\app.exe", 1, child());
            assert_eq!(over_idx(), [2, 0, 1, 3]); // first new HWND takes the group's place, second appends
            TAPPS.set(Vec::new());
            add(r"c:\b\app.exe", 1, other);
            add(r"c:\a\app.exe", 1, w);
            OVER_ORDER.set(OverflowOrder::read(path.clone()));
            assert_eq!(over_idx(), [1, 0]); // the single returning twin retains the first slot
            assert_eq!(OVER_ORDER.with_borrow(|o| o.keys.clone()),
                ["offline", r"1:c:\a\app.exe", r"1:c:\b\app.exe", r"3:c:\a\app.exe"]);
            TAPPS.set(apps);
            DestroyWindow(w);
        }
        SHOWN.set(shown);
        TEST_SHOW_ALL.set(prior_all);
        OVER_ORDER.set(prior);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn flip_shown_adds_and_removes() {
        let mut v = vec!["a.exe".into(), "b.exe".into()];
        flip_shown(&mut v, "c.exe");
        assert_eq!(v, ["a.exe", "b.exe", "c.exe"]);
        flip_shown(&mut v, "b.exe");
        assert_eq!(v, ["a.exe", "c.exe"]);
        flip_shown(&mut v, "b.exe");
        assert_eq!(v, ["a.exe", "c.exe", "b.exe"]);
    }

    #[test]
    fn reads_an_icon_rect_query() {
        // captured from Windows 11 26300
        let mut d = vec![0x23, 0x34, 0x75, 0x34, 2, 0, 0, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0x10, 0x02, 0x36, 0, 7, 0, 0, 0];
        assert!(icon_query(&d).is_none());
        d.resize(40, 0);
        assert_eq!(icon_query(&d), Some((2, 0x360210, 7, [0; 16])));
    }

    #[test]
    fn an_icon_update_is_reported_so_the_bar_can_repaint() {
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
            let mut d = vec![0u8; TRAY_DATA];
            d[16..20].copy_from_slice(&7u32.to_le_bytes());
            let message = |op: u8, flags: u8, icon: isize| {
                let mut m = d.clone();
                m[4] = op;
                m[20] = flags;
                m[28..32].copy_from_slice(&(icon as i32).to_le_bytes());
                m
            };
            TAPPS.set(vec![TIcon { hwnd: null_mut(), uid: 7, guid: [0; 16], pid: 0, icon: null_mut(), cb: 0, ver: 0,
                hidden: false, standard_tip: false, tip: String::new(), key: "fixture".into(), overflow_key: "7:fixture".into() }]);
            assert_eq!(tray_msg(&message(1, 1, 0)), (true, false), "a callback-only modify changes nothing drawn");
            let icon = LoadIconW(null_mut(), IDI_APPLICATION) as isize;
            assert_eq!(tray_msg(&message(1, 2, icon)), (true, true), "a new icon must reach the bar at once");
            assert!(!TAPPS.with_borrow(|t| t[0].icon).is_null());
            let mut hidden = message(1, 9, 0);
            hidden[288..292].copy_from_slice(&1u32.to_le_bytes()); // NIS_HIDDEN
            hidden[292..296].copy_from_slice(&1u32.to_le_bytes()); // NIF_STATE
            assert_eq!(tray_msg(&hidden), (true, true), "showing or hiding an icon must reach the bar at once");
            assert!(TAPPS.with_borrow(|t| t[0].hidden));
            assert_eq!(tray_msg(&message(2, 0, 0)), (true, true), "removing an icon must reach the bar at once");
            assert!(TAPPS.with_borrow(|t| t.is_empty()));
            assert_eq!(tray_msg(&message(1, 2, icon)), (false, false), "modify of an icon we never saw must fail so the app adds it");
            TAPPS.set(Vec::new());
        }
    }

    #[test]
    fn a_modify_before_add_fails_and_delete_of_a_missing_icon_succeeds() {
        unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24700, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            let mut d = vec![0u8; TRAY_DATA];
            d[12..16].copy_from_slice(&(w as isize as i32).to_le_bytes());
            d[16..20].copy_from_slice(&5u32.to_le_bytes());
            TAPPS.set(Vec::new());
            // an app may modify first, add only when that fails
            let send = |op: u8, uid: u32| {
                let mut m = d.clone();
                m[4] = op;
                m[16..20].copy_from_slice(&uid.to_le_bytes());
                tray_msg(&m)
            };
            assert_eq!(send(1, 5), (false, false), "an unknown icon cannot be modified");
            assert_eq!(send(0, 5), (true, true));
            assert_eq!(send(1, 5), (true, false), "now the icon exists");
            assert_eq!(send(2, 6), (true, false), "deleting an icon that is not there is not an error");
            TAPPS.set(Vec::new());
            DestroyWindow(w);
        }
    }

    #[test]
    fn a_version_3_icon_gets_the_context_menu_message_too() {
        unsafe {
            let owner = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -25000, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!owner.is_null());
            const CB: u32 = WM_APP + 30;
            tray_click((owner, 9, CB, 3), false);
            let mut seen = Vec::new();
            let mut m = MSG::default();
            while PeekMessageW(&mut m, owner, CB, CB, PM_REMOVE) != 0 {
                seen.push((m.wParam, m.lParam));
            }
            assert_eq!(seen.len(), 3, "button down, button up, WM_CONTEXTMENU");
            assert_eq!(seen[0], (9, WM_RBUTTONDOWN as isize));
            assert_eq!(seen[1], (9, WM_RBUTTONUP as isize));
            assert_eq!(seen[2], (9, WM_CONTEXTMENU as isize));
            DestroyWindow(owner);
        }
    }

    #[test]
    fn finds_a_message_only_tray_owner_without_broadcasting() {
        unsafe {
            let owner = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0,
                0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null());
            assert!(!owner.is_null());
            let found = message_windows().any(|h| h == owner);
            DestroyWindow(owner);
            assert!(found);
        }
    }

    #[test]
    fn an_app_that_adds_its_icon_from_a_new_window_gets_one_icon() {
        unsafe {
            let make = || CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24900, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            let (a, b) = (make(), make());
            TAPPS.set(Vec::new());
            let add = |w: HWND, uid: u32| {
                let mut m = vec![0u8; TRAY_DATA];
                m[12..16].copy_from_slice(&(w as isize as i32).to_le_bytes());
                m[16..20].copy_from_slice(&uid.to_le_bytes());
                m
            };
            assert_eq!(tray_msg(&add(a, 3)), (true, true));
            // Retry reaches a second window of the same app without asking the first for another icon.
            let msg = WM_APP + 42;
            let mut m = MSG::default();
            ask_missing(a, msg as LPARAM);
            ask_missing(b, msg as LPARAM);
            assert_eq!(PeekMessageW(&mut m, a, msg, msg, PM_REMOVE), 0);
            assert_ne!(PeekMessageW(&mut m, b, msg, msg, PM_REMOVE), 0);
            tray_msg(&add(b, 3)); // same process and uid from a new window: the same icon
            assert_eq!(TAPPS.with_borrow(|t| (t.len(), t[0].hwnd)), (1, b));
            tray_msg(&add(a, 4)); // another uid is another icon
            assert_eq!(TAPPS.with_borrow(|t| t.len()), 2);
            TAPPS.set(Vec::new());
            DestroyWindow(a);
            DestroyWindow(b);
        }
    }

    #[test]
    fn intel_graphics_readds_its_icon_with_new_ids_on_the_same_window() {
        unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24900, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            EXE_CACHE.with_borrow_mut(|c| c.insert(w as usize, (window_pid(w), "intelgraphicssoftware.exe".into())));
            let mut m = [0u8; TRAY_DATA];
            m[12..16].copy_from_slice(&(w as i32).to_le_bytes());
            for uid in [1, 2, 4, 5, 7] {
                m[16] = uid;
                tray_msg(&m);
            }
            assert_eq!(TAPPS.with_borrow(|t| (t.len(), t[0].uid)), (1, 7));
            m[4] = 2; // a late delete for an old ID must leave the current icon alone
            m[16] = 5;
            assert!(!tray_msg(&m).1);
            m[16] = 7;
            assert!(tray_msg(&m).1);
            EXE_CACHE.with_borrow_mut(|c| c.remove(&(w as usize)));
            DestroyWindow(w);
        }
    }

    #[test]
    fn a_version_0_icon_gets_no_extra_messages() {
        unsafe {
            let owner = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24900, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!owner.is_null());
            const CB: u32 = WM_APP + 31;
            tray_click((owner, 9, CB, 0), false);
            let mut seen = Vec::new();
            let mut m = MSG::default();
            while PeekMessageW(&mut m, owner, CB, CB, PM_REMOVE) != 0 {
                seen.push((m.wParam, m.lParam));
            }
            assert_eq!(seen, [(9, WM_RBUTTONDOWN as isize), (9, WM_RBUTTONUP as isize)]);
            DestroyWindow(owner);
        }
    }

    #[test]
    fn a_guid_icon_is_found_by_its_guid_alone() {
        unsafe {
            let make = || CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24800, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            let (a, b) = (make(), make());
            assert!(!a.is_null() && !b.is_null());
            TAPPS.set(Vec::new());
            let guid = [7u8; 16];
            let mut d = vec![0u8; TRAY_DATA];
            d[944..960].copy_from_slice(&guid);
            let message = |window: HWND, op: u8, flags: u8| {
                let mut m = d.clone();
                m[4] = op;
                m[20] = flags;
                m[12..16].copy_from_slice(&(window as isize as i32).to_le_bytes());
                m
            };
            // NIM_ADD without a window is rejected
            assert_eq!(tray_msg(&message(null_mut(), 0, 0x20)), (false, false));
            assert!(TAPPS.with_borrow(|t| t.is_empty()));
            // NIM_ADD with NIF_GUID | NIF_STATE, hidden: hWnd and uID are stored
            let mut add = message(a, 0, 0x20 | 0x08);
            add[16..20].copy_from_slice(&7u32.to_le_bytes());
            add[288..292].copy_from_slice(&1u32.to_le_bytes()); // NIS_HIDDEN
            add[292..296].copy_from_slice(&1u32.to_le_bytes()); // mask
            assert_eq!(tray_msg(&add), (true, true));
            assert!(TAPPS.with_borrow(|t| t.len() == 1 && t[0].hidden && t[0].hwnd == a && t[0].uid == 7));
            // NIM_MODIFY with only the GUID (hWnd = 0, uID = 0) makes the icon visible
            let mut show = message(null_mut(), 1, 0x20 | 0x08);
            show[288..292].copy_from_slice(&0u32.to_le_bytes()); // NIS_VISIBLE
            show[292..296].copy_from_slice(&1u32.to_le_bytes()); // mask
            assert_eq!(tray_msg(&show), (true, true), "showing a GUID icon must reach the bar at once");
            assert!(!TAPPS.with_borrow(|t| t[0].hidden));
            // a message that names another process's window cannot re-add, modify or delete the icon
            TAPPS.with_borrow_mut(|t| t[0].pid = 0xFFFF_FFFF);
            let mut rebind = message(b, 0, 0x20);
            rebind[288..292].copy_from_slice(&0u32.to_le_bytes());
            rebind[292..296].copy_from_slice(&1u32.to_le_bytes());
            assert_eq!(tray_msg(&rebind), (false, false));
            let mut hide = message(b, 1, 0x20 | 0x08);
            hide[288..292].copy_from_slice(&1u32.to_le_bytes());
            assert_eq!(tray_msg(&hide), (false, false));
            assert_eq!(tray_msg(&message(b, 2, 0x20)), (false, false));
            assert!(TAPPS.with_borrow(|t| t.len() == 1 && t[0].hwnd == a && !t[0].hidden));
            // the owner adding its icon again from a new window refreshes hwnd and uid
            TAPPS.with_borrow_mut(|t| t[0].pid = window_pid(a));
            assert_eq!(tray_msg(&rebind), (true, false), "re-adding the same icon changes nothing drawn");
            assert!(TAPPS.with_borrow(|t| t.len() == 1 && t[0].hwnd == b));
            // NIM_MODIFY with a new window refreshes hwnd and uid too
            let mut moved = message(a, 1, 0x20);
            moved[16..20].copy_from_slice(&9u32.to_le_bytes());
            assert_eq!(tray_msg(&moved), (true, false));
            assert!(TAPPS.with_borrow(|t| t.len() == 1 && t[0].hwnd == a && t[0].uid == 9));
            // NIM_SETVERSION with only the GUID
            let mut ver = message(null_mut(), 4, 0x20);
            ver[808..812].copy_from_slice(&4u32.to_le_bytes());
            assert_eq!(tray_msg(&ver), (true, false));
            assert_eq!(TAPPS.with_borrow(|t| t[0].ver), 4);
            // NIM_DELETE with only the GUID (H.NotifyIcon sends hWnd = 0)
            assert_eq!(tray_msg(&message(null_mut(), 2, 0x20)), (true, true));
            assert!(TAPPS.with_borrow(|t| t.is_empty()));
            TAPPS.set(Vec::new());
            DestroyWindow(a);
            DestroyWindow(b);
        }
    }

    #[test]
    fn a_short_tray_message_is_dropped_not_a_crash() {
        // NIM_ADD with the icon flag set, cut short anywhere: nothing is read past the end, nothing is added
        let mut d = vec![0u8; TRAY_DATA];
        d[4] = 0; // NIM_ADD
        d[20] = 0x20; // NIF_GUID: the guid at 944..960 is read
        for n in [0, 4, 20, 300, 812, 950, TRAY_DATA - 1] {
            let (ok, changed) = unsafe { tray_msg(&d[..n]) };
            assert!(!ok && !changed);
        }
        assert!(TAPPS.with_borrow(|t| t.is_empty()));
    }

    #[test]
    fn icon_query_uses_the_drawn_slot_in_the_bar_or_overflow() {
        let prior_all = TEST_SHOW_ALL.replace(Some(false));
        unsafe {
            let make_window = |x, y| {
                CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                    WS_POPUP | WS_VISIBLE, x, y, 1000, 85, null_mut(), null_mut(), GetModuleHandleW(null()), null())
            };
            let bar = make_window(-28000, -26000);
            let overflow = make_window(-28000, -25000);
            assert!(!bar.is_null() && !overflow.is_null());
            let prior_bar = BAR.swap(bar as isize, Relaxed);
            let prior_fly = TRAYFLY.replace(overflow);
            TAPPS.set(vec![TIcon { hwnd: bar, uid: 7, guid: [0; 16], pid: 0, icon: null_mut(), cb: 0, ver: 0,
                hidden: false, standard_tip: false, tip: String::new(), key: "fixture".into(), overflow_key: "7:fixture".into() }]);
            let query = |op: u32| {
                let mut data = [0; 40];
                data[4..8].copy_from_slice(&op.to_le_bytes());
                data[16..20].copy_from_slice(&(bar as isize as i32).to_le_bytes());
                data[20..24].copy_from_slice(&7u32.to_le_bytes());
                icon_rect(&data).map(|value| ((value as u16 as i16) as i32, ((value >> 16) as u16 as i16) as i32))
            };
            SHOWN.set(Some(vec!["fixture".into()]));
            let client = client_bounds(bar).unwrap();
            let axis = if vert() { client.bottom } else { client.right };
            let pinned = main_icon_bounds(client, layout(axis).apps.0 + sc(24));
            let expected = screen_bounds(bar, pinned).unwrap();
            assert_eq!(query(1), Some((expected.left, expected.top)));
            assert_eq!(query(2), Some((pinned.right - pinned.left, pinned.bottom - pinned.top)));
            SHOWN.set(None);
            let expected = screen_bounds(overflow, overflow_icon_bounds(0, 1)).unwrap();
            assert_eq!(query(1), Some((expected.left, expected.top)));
            ShowWindow(overflow, SW_HIDE);
            let anchor = screen_bounds(bar, main_icon_bounds(client, layout(axis).apps.0)).unwrap();
            assert_eq!(query(1), Some((anchor.left, anchor.top)));
            TAPPS.with_borrow_mut(|icons| icons[0].hidden = true);
            assert_eq!(query(1), None);

            TAPPS.set(Vec::new());
            BAR.store(prior_bar, Relaxed);
            TRAYFLY.set(prior_fly);
            DestroyWindow(overflow);
            DestroyWindow(bar);
        }
        TEST_SHOW_ALL.set(prior_all);
    }

    #[test]
    fn reads_an_appbar_request_in_both_layouts() {
        let mut d = vec![0u8; 0x40];
        d[0x28..0x2C].copy_from_slice(&5u32.to_le_bytes()); // ABM_GETTASKBARPOS
        d[0x30..0x38].copy_from_slice(&0x1234_5678_9ABCu64.to_le_bytes());
        d[0x38..0x3C].copy_from_slice(&4242u32.to_le_bytes());
        assert_eq!(appbar_request(&d), Some((5, 0x1234_5678_9ABC, 4242)));
        // WoW64: 0x38 bytes, 4-byte handle at 0x2C, pid at 0x30
        let mut w = vec![0u8; 0x38];
        w[0x28..0x2C].copy_from_slice(&5u32.to_le_bytes());
        w[0x2C..0x30].copy_from_slice(&0x1ABCu32.to_le_bytes());
        w[0x30..0x34].copy_from_slice(&77u32.to_le_bytes());
        assert_eq!(appbar_request(&w), Some((5, 0x1ABC, 77)));
        assert!(appbar_request(&w[..0x30]).is_none());
    }

    #[test]
    fn answers_get_taskbar_pos_through_the_shared_copy() {
        unsafe {
            let lib = LoadLibraryW(wide("shlwapi.dll").as_ptr());
            assert!(!lib.is_null());
            let alloc = GetProcAddress(lib, c"SHAllocShared".as_ptr().cast()).expect("SHAllocShared");
            let free = GetProcAddress(lib, c"SHFreeShared".as_ptr().cast()).expect("SHFreeShared");
            let lock = GetProcAddress(lib, c"SHLockShared".as_ptr().cast()).expect("SHLockShared");
            let unlock = GetProcAddress(lib, c"SHUnlockShared".as_ptr().cast()).expect("SHUnlockShared");
            let alloc: unsafe extern "system" fn(*const core::ffi::c_void, u32, u32) -> HANDLE = std::mem::transmute(alloc);
            let free: unsafe extern "system" fn(HANDLE, u32) -> i32 = std::mem::transmute(free);
            let lock: unsafe extern "system" fn(HANDLE, u32) -> *mut core::ffi::c_void = std::mem::transmute(lock);
            let unlock: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32 = std::mem::transmute(unlock);
            let pid = std::process::id();
            let h = alloc(core::ptr::null(), 0x28, pid); // enhanced APPBARDATA
            assert!(!h.is_null());
            let mut d = vec![0u8; 0x40];
            d[0x28..0x2C].copy_from_slice(&5u32.to_le_bytes());
            d[0x30..0x38].copy_from_slice(&(h as usize as u64).to_le_bytes());
            d[0x38..0x3C].copy_from_slice(&pid.to_le_bytes());
            assert_eq!(appbar_answer(&d), 1);
            let p = lock(h, pid);
            assert!(!p.is_null());
            let b = p as *const u8;
            let edge = b.add(0x0C).cast::<u32>().read_unaligned();
            let left = b.add(0x10).cast::<i32>().read_unaligned();
            let top = b.add(0x14).cast::<i32>().read_unaligned();
            let right = b.add(0x18).cast::<i32>().read_unaligned();
            let bottom = b.add(0x1C).cast::<i32>().read_unaligned();
            let (want_edge, want) = taskbar_strip();
            assert_eq!(edge, want_edge);
            assert_eq!((left, top, right, bottom), (want.left, want.top, want.right, want.bottom));
            unlock(p);
            free(h, pid);
        }
    }

    #[test]
    fn answers_get_state_with_always_on_top() {
        let mut d = vec![0u8; 0x40];
        d[0x28..0x2C].copy_from_slice(&ABM_GETSTATE.to_le_bytes());
        d[0x38..0x3C].copy_from_slice(&1234u32.to_le_bytes());
        let state = unsafe { appbar_answer(&d) } as u32;
        assert_ne!(state & ABS_ALWAYSONTOP, 0);
    }

    #[test]
    fn delete_tab_hides_and_add_tab_brings_back() {
        let (a, b, gone) = (1 as HWND, 2 as HWND, 3 as HWND);
        let alive = |x: HWND| x != gone;
        let mut skip = vec![];
        assert!(taskband(&mut skip, 2, a, alive)); // DeleteTab
        assert!(!taskband(&mut skip, 2, a, alive)); // again (Tauri repeats it on TaskbarCreated): nothing new
        assert!(!taskband(&mut skip, 1, b, alive)); // AddTab of a window that kept its button
        assert!(!taskband(&mut skip, 2, gone, alive)); // a closed window
        assert!(!taskband(&mut skip, 4, a, alive)); // ActivateTab and the rest change nothing
        assert_eq!(skip, [a]);
        assert!(taskband(&mut skip, 1, a, alive)); // AddTab
        assert!(skip.is_empty());
        skip.push(gone);
        assert!(!taskband(&mut skip, 1, b, alive));
        assert!(skip.is_empty(), "closed windows are forgotten");
    }
}

