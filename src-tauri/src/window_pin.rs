//! `desktop_window_pinning_stay_on_desktop_win_d` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

// ---------- desktop window pinning (stay on desktop / Win+D) ----------

#[cfg(windows)]
pub(crate) mod desktop_pin {
    use std::sync::atomic::{AtomicBool, Ordering};

    pub static STAY_ON_DESKTOP_ACTIVE: AtomicBool = AtomicBool::new(true);

    pub fn set_stay_on_desktop_global(active: bool) {
        STAY_ON_DESKTOP_ACTIVE.store(active, Ordering::SeqCst);
    }

    const GWLP_HWNDPARENT: i32 = -8;
    const GWL_STYLE: i32 = -16;
    const GWL_EXSTYLE: i32 = -20;
    const WS_CAPTION: isize = 0x00C00000;
    const WS_THICKFRAME: isize = 0x00040000;
    const WS_BORDER: isize = 0x00800000;
    const WS_DLGFRAME: isize = 0x00400000;
    const WS_SYSMENU: isize = 0x00080000;
    const WS_MINIMIZEBOX: isize = 0x00020000;
    const WS_MAXIMIZEBOX: isize = 0x00010000;
    #[cfg(test)]
    const WS_CHILD: isize = 0x40000000;
    const WS_EX_TOPMOST: isize = 0x00000008;
    const WS_EX_TOOLWINDOW: isize = 0x00000080;
    const WS_EX_APPWINDOW: isize = 0x00040000;

    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WM_NCPAINT: u32 = 0x0085;
    const WM_NCACTIVATE: u32 = 0x0086;

    const DWMWA_NCRENDERING_POLICY: u32 = 2;
    const DWMNCRP_DISABLED: u32 = 1;

    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_HIDEWINDOW: u32 = 0x0080;
    const HWND_TOP: isize = 0;
    const HWND_TOPMOST: isize = -1;
    const HWND_BOTTOM: isize = 1;
    const GW_HWNDPREV: u32 = 3;
    const GW_OWNER: u32 = 4;
    const OFFSCREEN_MINIMIZED_COORD: i32 = -30_000;

    const SW_SHOWNOACTIVATE: i32 = 4;
    const SW_HIDE: i32 = 0;
    const WM_ACTIVATE: u32 = 0x0006;
    const WA_ACTIVE: usize = 1;
    const WA_CLICKACTIVE: usize = 2;
    /// Private message: lower the bottom overlay again after Windows has
    /// finished the z-order change that came with activation.
    const WM_APP_LOWER_BOTTOM: u32 = 0x8001;

    const WM_SYSCOMMAND: u32 = 0x0112;
    const SC_MINIMIZE: usize = 0xF020;
    const WM_WINDOWPOSCHANGING: u32 = 0x0046;
    const WM_SIZE: u32 = 0x0005;
    const SIZE_MINIMIZED: usize = 1;

    const SUBCLASS_ID: usize = 0x464C5459; // 'FLTY'

    // The Win32 struct, spelled as Win32 spells it: renaming it would make the mirror harder
    // to check against the header it was written from.
    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    struct WINDOWPOS {
        pub(crate) hwnd: isize,
        pub(crate) hwnd_insert_after: isize,
        pub(crate) x: i32,
        pub(crate) y: i32,
        pub(crate) cx: i32,
        pub(crate) cy: i32,
        pub(crate) flags: u32,
    }

    #[allow(non_snake_case)]
    #[repr(C)]
    struct ITaskbarListVtbl {
        pub QueryInterface: unsafe extern "system" fn(
            this: *mut std::ffi::c_void,
            riid: *const u8,
            ppv: *mut *mut std::ffi::c_void,
        ) -> i32,
        pub AddRef: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
        pub Release: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> u32,
        pub HrInit: unsafe extern "system" fn(this: *mut std::ffi::c_void) -> i32,
        pub AddTab: unsafe extern "system" fn(this: *mut std::ffi::c_void, hwnd: isize) -> i32,
        pub DeleteTab: unsafe extern "system" fn(this: *mut std::ffi::c_void, hwnd: isize) -> i32,
        pub ActivateTab: unsafe extern "system" fn(this: *mut std::ffi::c_void, hwnd: isize) -> i32,
        pub SetActiveAlt:
            unsafe extern "system" fn(this: *mut std::ffi::c_void, hwnd: isize) -> i32,
    }

    #[allow(non_snake_case)]
    #[repr(C)]
    struct ITaskbarList {
        pub lpVtbl: *const ITaskbarListVtbl,
    }

    #[allow(non_snake_case)]
    #[link(name = "user32")]
    #[link(name = "comctl32")]
    #[link(name = "ole32")]
    #[link(name = "kernel32")]
    #[link(name = "gdi32")]
    #[link(name = "dwmapi")]
    extern "system" {
        pub fn DwmSetWindowAttribute(
            hwnd: isize,
            dwAttribute: u32,
            pvAttribute: *const std::ffi::c_void,
            cbAttribute: u32,
        ) -> i32;
        pub fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> isize;
        pub fn FindWindowExW(
            hWndParent: isize,
            hWndChildAfter: isize,
            lpszClass: *const u16,
            lpszWindow: *const u16,
        ) -> isize;
        pub fn GetShellWindow() -> isize;
        pub fn GetWindow(hWnd: isize, uCmd: u32) -> isize;
        pub fn GetWindowLongPtrW(hWnd: isize, nIndex: i32) -> isize;
        pub fn SetWindowLongPtrW(hWnd: isize, nIndex: i32, dwNewLong: isize) -> isize;
        pub fn SetWindowPos(
            hWnd: isize,
            hWndInsertAfter: isize,
            X: i32,
            Y: i32,
            cx: i32,
            cy: i32,
            uFlags: u32,
        ) -> i32;
        pub fn ShowWindow(hWnd: isize, nCmdShow: i32) -> i32;
        pub fn PostMessageW(hWnd: isize, Msg: u32, wParam: usize, lParam: isize) -> i32;
        pub fn IsWindowVisible(hWnd: isize) -> i32;
        pub fn SetWindowSubclass(
            hWnd: isize,
            pfnSubclass: unsafe extern "system" fn(
                hWnd: isize,
                uMsg: u32,
                wParam: usize,
                lParam: isize,
                uIdSubclass: usize,
                dwRefData: usize,
            ) -> isize,
            uIdSubclass: usize,
            dwRefData: usize,
        ) -> i32;
        pub fn RemoveWindowSubclass(
            hWnd: isize,
            pfnSubclass: unsafe extern "system" fn(
                hWnd: isize,
                uMsg: u32,
                wParam: usize,
                lParam: isize,
                uIdSubclass: usize,
                dwRefData: usize,
            ) -> isize,
            uIdSubclass: usize,
        ) -> i32;
        pub fn DefSubclassProc(hWnd: isize, uMsg: u32, wParam: usize, lParam: isize) -> isize;
        pub fn OpenInputDesktop(dwFlags: u32, fInherit: i32, dwDesiredAccess: u32) -> isize;
        pub fn SetThreadDesktop(hDesktop: isize) -> i32;
        pub fn CloseDesktop(hDesktop: isize) -> i32;
        pub fn IsWindow(hWnd: isize) -> i32;
        pub fn CoInitializeEx(pvReserved: *mut std::ffi::c_void, dwCoInit: u32) -> i32;
        pub fn CoUninitialize();
        pub fn CoCreateInstance(
            rclsid: *const u8,
            pUnkOuter: *mut std::ffi::c_void,
            dwClsContext: u32,
            riid: *const u8,
            ppv: *mut *mut std::ffi::c_void,
        ) -> i32;
        pub fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> isize;
        pub fn CombineRgn(hrgnDst: isize, hrgnSrc1: isize, hrgnSrc2: isize, iMode: i32) -> i32;
        pub fn DeleteObject(ho: isize) -> i32;
        pub fn SetWindowRgn(hWnd: isize, hRgn: isize, bRedraw: i32) -> i32;

        pub fn InvalidateRect(hWnd: isize, lpRect: *const std::ffi::c_void, bErase: i32) -> i32;
        pub fn RedrawWindow(
            hWnd: isize,
            lprcUpdate: *const std::ffi::c_void,
            hrgnUpdate: isize,
            flags: u32,
        ) -> i32;
    }

    const RDW_INVALIDATE: u32 = 0x0001;
    const RDW_ALLCHILDREN: u32 = 0x0080;

    /// Make the window paint itself from scratch.
    ///
    /// A WebView2's first frame is white and Chromium only repaints the damage it
    /// knows about, so after a standby that white can survive in regions the page
    /// paints nothing into — it shows up as solid white bands through the
    /// translucent tiles sitting above it. Raw Win32, on purpose: this must not
    /// queue behind a wedged renderer.
    pub fn force_repaint(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            // No RDW_UPDATENOW on purpose: that waits for the paint to happen, and
            // the paint is what can be stuck. Invalidate and let it come back.
            RedrawWindow(hwnd, std::ptr::null(), 0, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn init_com_apartment() -> ComGuard {
        // S_OK = 0, S_FALSE = 1; RPC_E_CHANGED_MODE = 0x80010106 (-2147417850)
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2) };
        ComGuard(hr == 0 || hr == 1)
    }

    /// 4-byte-aligned Win32 `GUID` layout for `CoCreateInstance`.
    #[repr(C)]
    struct RawGuid(u32, u16, u16, [u8; 8]);

    // CLSID_TaskbarList {56FDF342-FD6D-11d0-958A-006097C9A090}
    const CLSID_TASKBAR_LIST: RawGuid = RawGuid(
        0x56FD_F342,
        0xFD6D,
        0x11d0,
        [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    );
    // IID_ITaskbarList {56FDF344-FD6D-11d0-958A-006097C9A090}
    const IID_ITASKBAR_LIST: RawGuid = RawGuid(
        0x56FD_F344,
        0xFD6D,
        0x11d0,
        [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    );

    pub fn delete_taskbar_tab(hwnd: isize) {
        let _com = init_com_apartment();
        unsafe {
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if CoCreateInstance(
                &CLSID_TASKBAR_LIST as *const RawGuid as *const u8,
                std::ptr::null_mut(),
                1,
                &IID_ITASKBAR_LIST as *const RawGuid as *const u8,
                &mut ptr,
            ) == 0
                && !ptr.is_null()
            {
                let tbl = ptr as *mut ITaskbarList;
                let vtbl = &*(*tbl).lpVtbl;
                if (vtbl.HrInit)(ptr) >= 0 {
                    let _ = (vtbl.DeleteTab)(ptr, hwnd);
                }
                let _ = (vtbl.Release)(ptr);
            }
        }
    }

    pub fn remove_from_taskbar(hwnd: isize) {
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let new_style = (ex_style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            delete_taskbar_tab(hwnd);
        }
    }

    /// The inverse of `delete_taskbar_tab`: put the window's taskbar button back.
    pub fn add_taskbar_tab(hwnd: isize) {
        let _com = init_com_apartment();
        unsafe {
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if CoCreateInstance(
                &CLSID_TASKBAR_LIST as *const RawGuid as *const u8,
                std::ptr::null_mut(),
                1,
                &IID_ITASKBAR_LIST as *const RawGuid as *const u8,
                &mut ptr,
            ) == 0
                && !ptr.is_null()
            {
                let tbl = ptr as *mut ITaskbarList;
                let vtbl = &*(*tbl).lpVtbl;
                if (vtbl.HrInit)(ptr) >= 0 {
                    let _ = (vtbl.AddTab)(ptr, hwnd);
                }
                let _ = (vtbl.Release)(ptr);
            }
        }
    }

    /// Hand a window back to the shell as an ordinary app window.
    ///
    /// `apply_desktop_pin` marks a window a tool window and deletes its taskbar
    /// tab, which is what the overlays and the one-window-per-widget floaties
    /// want, and exactly what breaks everything else the app opens: a tool
    /// window with no tab cannot be minimized and come back, never joins
    /// Alt-Tab, and — with the desktop shell as its owner — drags its own title
    /// bar around behind every other window. The settings window is an ordinary
    /// window, so any pass that walks *every* label has to give it back.
    ///
    /// Returns true when it actually changed something, so a caller can say so
    /// in the log instead of repairing silently.
    pub fn restore_ordinary_window(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        unsafe {
            let mut changed = false;
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let wanted = (ex_style & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW;
            if wanted != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted);
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                changed = true;
            }
            // no owner: an owned window follows its owner's z-order and cannot be
            // activated on its own
            if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
                changed = true;
            }
            // the tab comes back only for a window that is on screen, so the
            // hidden manager window never puts one up for nothing
            if changed && IsWindowVisible(hwnd) != 0 {
                add_taskbar_tab(hwnd);
            }
            changed
        }
    }

    pub fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn ensure_input_desktop() {
        unsafe {
            let dt = OpenInputDesktop(0, 0, 0x01FF);
            if dt != 0 {
                let _ = SetThreadDesktop(dt);
                let _ = CloseDesktop(dt);
            }
        }
    }

    pub fn get_desktop_shell_hwnd() -> isize {
        ensure_input_desktop();
        let progman_cls = to_wide("Progman");
        let defview_cls = to_wide("SHELLDLL_DefView");
        let workerw_cls = to_wide("WorkerW");

        // 1. Try finding SHELLDLL_DefView directly under Progman (Win 11 24H2+, etc.)
        let progman = unsafe { FindWindowW(progman_cls.as_ptr(), std::ptr::null()) };
        if progman != 0 {
            let defview =
                unsafe { FindWindowExW(progman, 0, defview_cls.as_ptr(), std::ptr::null()) };
            if defview != 0 {
                return defview;
            }
        }

        // 2. Try finding SHELLDLL_DefView under top-level WorkerW windows (Win 10 / earlier Win 11)
        let mut workerw = unsafe { FindWindowExW(0, 0, workerw_cls.as_ptr(), std::ptr::null()) };
        while workerw != 0 {
            let defview =
                unsafe { FindWindowExW(workerw, 0, defview_cls.as_ptr(), std::ptr::null()) };
            if defview != 0 {
                return defview;
            }
            workerw = unsafe { FindWindowExW(0, workerw, workerw_cls.as_ptr(), std::ptr::null()) };
        }

        // 3. Fallback to GetShellWindow() or Progman
        let shell = unsafe { GetShellWindow() };
        if shell != 0 {
            return shell;
        }
        progman
    }

    fn find_desktop_host_hwnd() -> isize {
        let progman_cls = to_wide("Progman");
        let defview_cls = to_wide("SHELLDLL_DefView");
        let workerw_cls = to_wide("WorkerW");

        // 1. Progman hosts SHELLDLL_DefView directly on Win 11 24H2+, etc.
        let progman = unsafe { FindWindowW(progman_cls.as_ptr(), std::ptr::null()) };
        if progman != 0 {
            let defview =
                unsafe { FindWindowExW(progman, 0, defview_cls.as_ptr(), std::ptr::null()) };
            if defview != 0 {
                return progman;
            }
        }

        // 2. Top-level WorkerW hosts SHELLDLL_DefView on Win 10 / earlier Win 11.
        let mut workerw = unsafe { FindWindowExW(0, 0, workerw_cls.as_ptr(), std::ptr::null()) };
        while workerw != 0 {
            let defview =
                unsafe { FindWindowExW(workerw, 0, defview_cls.as_ptr(), std::ptr::null()) };
            if defview != 0 {
                return workerw;
            }
            workerw = unsafe { FindWindowExW(0, workerw, workerw_cls.as_ptr(), std::ptr::null()) };
        }

        // 3. Fallback to GetShellWindow() or Progman.
        let shell = unsafe { GetShellWindow() };
        if shell != 0 {
            return shell;
        }
        progman
    }

    #[cfg(test)]
    pub fn get_desktop_host_hwnd() -> isize {
        ensure_input_desktop();
        find_desktop_host_hwnd()
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct ZOrderEntry {
        pub hwnd: isize,
        pub visible: bool,
        pub topmost: bool,
        pub skip: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum AnchorStep {
        Continue,
        AnchorAfter(isize),
    }

    fn step_anchor_above_host(entry: ZOrderEntry) -> AnchorStep {
        if entry.skip {
            return AnchorStep::Continue;
        }
        if entry.topmost {
            // Reached the topmost band above the desktop host (empty desktop or Show Desktop
            // / RaiseDesktop raised the host right below topmost). Anchoring at HWND_TOP places
            // the overlay at the top of the non-topmost band: below topmost windows and strictly
            // above the desktop host.
            return AnchorStep::AnchorAfter(HWND_TOP);
        }
        if entry.visible {
            return AnchorStep::AnchorAfter(entry.hwnd);
        }
        AnchorStep::Continue
    }

    #[cfg(test)]
    pub(crate) fn choose_anchor_above_host(
        _self_hwnd: isize,
        host_hwnd: isize,
        entries_above_host_closest_first: &[ZOrderEntry],
    ) -> isize {
        if host_hwnd == 0 {
            return HWND_BOTTOM;
        }
        for &entry in entries_above_host_closest_first {
            if let AnchorStep::AnchorAfter(after) = step_anchor_above_host(entry) {
                return after;
            }
        }
        HWND_TOP
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ReanchorStep {
        Continue,
        InBand,
        NeedsReanchor,
    }

    fn step_reanchor_check(self_hwnd: isize, entry: ZOrderEntry) -> ReanchorStep {
        if entry.hwnd == self_hwnd {
            return ReanchorStep::InBand;
        }
        if entry.skip {
            return ReanchorStep::Continue;
        }
        if entry.topmost || entry.visible {
            return ReanchorStep::NeedsReanchor;
        }
        ReanchorStep::Continue
    }

    #[cfg(test)]
    pub(crate) fn needs_reanchor_above_host(
        self_hwnd: isize,
        host_hwnd: isize,
        entries_above_host_closest_first: &[ZOrderEntry],
    ) -> bool {
        if self_hwnd == 0 || host_hwnd == 0 {
            return false;
        }
        for &entry in entries_above_host_closest_first {
            match step_reanchor_check(self_hwnd, entry) {
                ReanchorStep::Continue => continue,
                ReanchorStep::InBand => return false,
                ReanchorStep::NeedsReanchor => return true,
            }
        }
        true
    }

    /// Re-anchor a visible bottom overlay only if it has drifted out of the
    /// bottom band (either dropped behind the desktop host or above a visible
    /// ordinary app). Zero-cost no-op when already in band.
    pub fn ensure_anchored_above_desktop_host(hwnd: isize) {
        if hwnd == 0 || is_presence_hidden(hwnd) || unsafe { IsWindowVisible(hwnd) == 0 } {
            return;
        }
        let host = find_desktop_host_hwnd();
        if host == 0 {
            return;
        }
        let mut prev = unsafe { GetWindow(host, GW_HWNDPREV) };
        for _ in 0..2000 {
            if prev == 0 {
                break;
            }
            let entry = if prev == hwnd {
                ZOrderEntry {
                    hwnd: prev,
                    visible: true,
                    topmost: false,
                    skip: false,
                }
            } else {
                let skip = is_owned_by(prev, hwnd)
                    || is_owned_by(prev, host)
                    || is_other_bottom_overlay(prev, hwnd);
                if skip {
                    ZOrderEntry {
                        hwnd: prev,
                        visible: false,
                        topmost: false,
                        skip: true,
                    }
                } else {
                    let ex_style = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) };
                    let visible = unsafe { IsWindowVisible(prev) != 0 };
                    ZOrderEntry {
                        hwnd: prev,
                        visible,
                        topmost: (ex_style & WS_EX_TOPMOST) != 0,
                        skip: false,
                    }
                }
            };
            match step_reanchor_check(hwnd, entry) {
                ReanchorStep::Continue => {}
                ReanchorStep::InBand => return,
                ReanchorStep::NeedsReanchor => {
                    lower_to_bottom(hwnd);
                    return;
                }
            }
            prev = unsafe { GetWindow(prev, GW_HWNDPREV) };
        }
        lower_to_bottom(hwnd);
    }

    pub(crate) fn strip_overlay_frame_styles(style: isize) -> isize {
        style
            & !(WS_CAPTION
                | WS_THICKFRAME
                | WS_BORDER
                | WS_DLGFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX)
    }

    fn is_owned_by(hwnd: isize, root: isize) -> bool {
        if hwnd == 0 || root == 0 {
            return false;
        }
        let mut cur = hwnd;
        for _ in 0..8 {
            cur = unsafe { GetWindow(cur, GW_OWNER) };
            if cur == 0 {
                return false;
            }
            if cur == root {
                return true;
            }
        }
        false
    }

    fn is_other_bottom_overlay(hwnd: isize, self_hwnd: isize) -> bool {
        if hwnd == 0 || hwnd == self_hwnd {
            return false;
        }
        let Ok(guard) = OVERLAY_HWNDS.try_read() else {
            return false;
        };
        guard
            .iter()
            .any(|(label, h)| *h == hwnd && crate::is_desktop_overlay_label(label))
    }

    fn insert_after_above_desktop_host(self_hwnd: isize) -> isize {
        let host = find_desktop_host_hwnd();
        if host == 0 {
            return HWND_BOTTOM;
        }
        let mut prev = unsafe { GetWindow(host, GW_HWNDPREV) };
        for _ in 0..2000 {
            if prev == 0 {
                break;
            }
            let skip = prev == self_hwnd
                || is_owned_by(prev, self_hwnd)
                || is_owned_by(prev, host)
                || is_other_bottom_overlay(prev, self_hwnd);
            let entry = if skip {
                ZOrderEntry {
                    hwnd: prev,
                    visible: false,
                    topmost: false,
                    skip: true,
                }
            } else {
                let ex_style = unsafe { GetWindowLongPtrW(prev, GWL_EXSTYLE) };
                let visible = unsafe { IsWindowVisible(prev) != 0 };
                ZOrderEntry {
                    hwnd: prev,
                    visible,
                    topmost: (ex_style & WS_EX_TOPMOST) != 0,
                    skip: false,
                }
            };
            if let AnchorStep::AnchorAfter(after) = step_anchor_above_host(entry) {
                return after;
            }
            prev = unsafe { GetWindow(prev, GW_HWNDPREV) };
        }
        HWND_TOP
    }

    /// `ref_data` for windows the desktop-layer policy applies to. Ordinary
    /// windows get `0` and the policy leaves them alone.
    const DESKTOP_LAYER_REF: usize = 1;
    /// The bottom overlay also gets the z-order policy: activation must not
    /// leave it above ordinary windows.
    const BOTTOM_OVERLAY_REF: usize = 2;

    unsafe extern "system" fn widget_subclass_proc(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
        _id_subclass: usize,
        ref_data: usize,
    ) -> isize {
        // The desktop-layer policy lives in this one procedure, and it is only
        // meant for the windows that *are* the desktop. Applied to the settings
        // window it is the "settings is broken" bug: the first drag step stripped
        // its taskbar button (this runs on every WM_WINDOWPOSCHANGING, and a move
        // is a stream of them) and the minimize button did nothing.
        let desktop_layer = ref_data != 0;

        // Enforce WS_EX_TOOLWINDOW is preserved so taskbar never shows the window
        if desktop_layer && msg == WM_WINDOWPOSCHANGING {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if (ex_style & WS_EX_TOOLWINDOW) == 0 || (ex_style & WS_EX_APPWINDOW) != 0 {
                SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    (ex_style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW,
                );
            }
        }

        // Every z-order change for the bottom overlay is anchored strictly above
        // the top-level desktop host (Progman / WorkerW) and below any visible
        // ordinary window. Bare HWND_BOTTOM drops the overlay behind Progman on
        // Windows 11 and fights RaiseDesktop during Show Desktop. Clearing
        // SWP_NOZORDER also repairs a window that is already out of band.
        if ref_data == BOTTOM_OVERLAY_REF && msg == WM_WINDOWPOSCHANGING && lparam != 0 {
            let wp = &mut *(lparam as *mut WINDOWPOS);
            let hiding_for_presence = (wp.flags & SWP_HIDEWINDOW) != 0 && is_presence_hidden(hwnd);
            if !hiding_for_presence {
                wp.hwnd_insert_after = insert_after_above_desktop_host(hwnd);
                wp.flags &= !SWP_NOZORDER;
            }
        }
        // A click on the bottom layer activates it, and Windows raises an
        // activated window. Lower it now, and post one more for the raise that
        // may arrive after this message. Activation is what focuses the page
        // (typing keeps working), not what decides its band.
        if ref_data == BOTTOM_OVERLAY_REF
            && msg == WM_ACTIVATE
            && ((wparam & 0xFFFF) == WA_ACTIVE || (wparam & 0xFFFF) == WA_CLICKACTIVE)
        {
            lower_to_bottom(hwnd);
            // Activation can change the z-order after WM_ACTIVATE returns.
            unsafe {
                PostMessageW(hwnd, WM_APP_LOWER_BOTTOM, 0, 0);
            }
        }
        if ref_data == BOTTOM_OVERLAY_REF && msg == WM_APP_LOWER_BOTTOM {
            lower_to_bottom(hwnd);
            return 0;
        }

        // Sleep/resume lands here: the webview is never told, so the app has to
        // put itself back together. Two shapes: a resume code after a classic
        // sleep, or the display switching back on after Modern Standby (which
        // sends no resume at all).
        // A display was plugged in, unplugged or re-scaled. Nothing acted on this
        // before, so the overlay kept the size it was built with, the pages kept the
        // layout they had read at mount, and a floatie that had been dragged onto the
        // screen that just went away kept its coordinates — pinned, so nothing was
        // ever going to move it back. Every top-level window gets this message, and
        // the debounce inside treats one change as one job.
        if msg == crate::WM_DISPLAYCHANGE {
            std::thread::spawn(crate::display_arrangement_changed);
        }

        if msg == crate::WM_POWERBROADCAST {
            if wparam == crate::PBT_POWERSETTINGCHANGE && lparam != 0 {
                let setting = unsafe {
                    &*(lparam as *const windows::Win32::System::Power::POWERBROADCAST_SETTING)
                };
                if setting.PowerSetting
                    == windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE
                    && setting.DataLength >= 1
                    && setting.Data[0] == 1
                {
                    // Never do this work on the pumping thread: it touches the
                    // webview, the compositor and the disk, and a stall in any of
                    // them makes Windows mark the whole app "Not Responding".
                    std::thread::spawn(|| crate::recover_windows("display back on"));
                    return 1;
                }
            } else if wparam == crate::PBT_APMRESUMEAUTOMATIC
                || wparam == crate::PBT_APMRESUMESUSPEND
                || wparam == crate::PBT_APMRESUMECRITICAL
            {
                std::thread::spawn(|| crate::recover_windows("woke from sleep"));
                return 1;
            }
        }

        // Always clean up subclass & per-HWND bookkeeping on window destruction,
        // regardless of `stay_on_desktop` or `desktop_layer`.
        if msg == 0x0082
        /* WM_NCDESTROY */
        {
            set_presence_hidden(hwnd, false);
            forget_hwnd(hwnd);
            RemoveWindowSubclass(hwnd, widget_subclass_proc, SUBCLASS_ID);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }

        if desktop_layer && STAY_ON_DESKTOP_ACTIVE.load(Ordering::Relaxed) {
            // Block SC_MINIMIZE syscommand
            if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MINIMIZE {
                return 0;
            }
            // Strip SWP_HIDEWINDOW and minimize-to-offscreen moves when Windows tries
            // to hide/minimize windows on Win+D / Show Desktop, EXCEPT when presence
            // intentionally hid the window for a fullscreen app.
            if msg == WM_WINDOWPOSCHANGING && lparam != 0 && !is_presence_hidden(hwnd) {
                let wp = &mut *(lparam as *mut WINDOWPOS);
                if (wp.flags & SWP_HIDEWINDOW) != 0 {
                    wp.flags &= !SWP_HIDEWINDOW;
                }
                if (wp.flags & SWP_NOMOVE) == 0
                    && (wp.x <= OFFSCREEN_MINIMIZED_COORD || wp.y <= OFFSCREEN_MINIMIZED_COORD)
                {
                    wp.flags |= SWP_NOMOVE;
                }
            }
            // If window receives SIZE_MINIMIZED, restore without stealing focus or
            // dropping behind Progman.
            if msg == WM_SIZE && wparam == SIZE_MINIMIZED {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                if ref_data == BOTTOM_OVERLAY_REF {
                    lower_to_bottom(hwnd);
                }
                return 0;
            }
        }

        // Suppress non-client frame rendering & background erase. This prevents
        // Windows from drawing a default white title bar / caption strip along
        // the top edge of shaped window regions — but only for the windows that
        // have no frame to draw in the first place. Swallowing these on an
        // ordinary window is what made the settings window lose its title bar
        // the first time it was maximized: the frame is painted through
        // WM_NCPAINT, and nothing repaints it once the message is answered with
        // "nothing to do" (the initial frame is only visible because it was
        // painted at creation, before this procedure was armed).
        if desktop_layer {
            if msg == WM_NCCALCSIZE {
                return 0;
            }
            if msg == WM_NCPAINT {
                return 0;
            }
            if msg == WM_NCACTIVATE {
                return 1;
            }
            if msg == WM_ERASEBKGND {
                return 1;
            }
        }

        DefSubclassProc(hwnd, msg, wparam, lparam)
    }

    /// Install the window procedure that blocks minimize/show-desktop tricks,
    /// answers the sleep/resume messages, and keeps the bottom overlay in its
    /// band. Idempotent.
    ///
    /// Timing matters: a window's procedure can still be replaced while the
    /// webview is being created, which drops an earlier subclass out of the
    /// chain — and then the display-state notification is delivered into
    /// nothing. Installing it again once the window is up (the first heartbeat)
    /// is what makes the wake-up recovery reliable.
    ///
    /// The label decides which policy the procedure enforces: the bottom overlay
    /// also gets the z-order rule, every other desktop-layer window keeps the
    /// tool-window/minimize policy, and an ordinary window is left alone.
    pub fn install_subclass(hwnd: isize, label: &str) {
        if hwnd == 0 {
            return;
        }
        let ref_data = if crate::is_desktop_overlay_label(label) {
            BOTTOM_OVERLAY_REF
        } else if crate::is_desktop_layer_label(label) {
            DESKTOP_LAYER_REF
        } else {
            0
        };
        unsafe {
            SetWindowSubclass(hwnd, widget_subclass_proc, SUBCLASS_ID, ref_data);
        }
    }

    pub fn apply_desktop_pin(label: &str, hwnd: isize, stay_on_desktop: bool) {
        unsafe {
            remove_from_taskbar(hwnd);
            // one window takes the display-state notification for the process
            crate::watch_display_state(hwnd);

            // Register subclass (idempotent if already registered)
            install_subclass(hwnd, label);

            if stay_on_desktop {
                let desktop_hwnd = get_desktop_shell_hwnd();
                if desktop_hwnd != 0 {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, desktop_hwnd);
                }
            } else {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
            }
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct HitRect {
        pub id: String,
        pub x: i32,
        pub y: i32,
        pub w: i32,
        pub h: i32,
    }

    const RGN_OR: i32 = 2;
    const WS_EX_TRANSPARENT: isize = 0x00000020;

    /// The overlay windows and their click-through regions, keyed by window
    /// label: `desktop-overlay` is the desktop layer, `top-overlay` holds the
    /// widgets pinned above other windows. Each window keeps its own region — a
    /// region applied to the wrong window is either a window that swallows every
    /// click on the screen or one that cannot be clicked at all.
    static OVERLAY_HWNDS: std::sync::RwLock<Vec<(String, isize)>> =
        std::sync::RwLock::new(Vec::new());
    static OVERLAY_HIT_RECTS: std::sync::RwLock<Vec<(String, Vec<HitRect>)>> =
        std::sync::RwLock::new(Vec::new());
    /// Serializes `OVERLAY_HIT_RECTS` updates with `SetWindowRgn` calls so concurrent
    /// `floaty_update_hit_rects` invocations cannot apply regions out of order.
    /// Never acquired from `widget_subclass_proc` (which runs on the UI thread).
    static HIT_REGION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Remember `hwnd` for `label`. Returns `true` when `label` was bound to a different
    /// (or no) HWND so the caller knows to drop any stale cached hit rects.
    fn remember_hwnd(label: &str, hwnd: isize) -> bool {
        let mut changed = true;
        if let Ok(mut guard) = OVERLAY_HWNDS.write() {
            guard.retain(|(_, h)| *h != 0 && unsafe { IsWindow(*h) != 0 });
            match guard.iter_mut().find(|(l, _)| l == label) {
                Some(slot) => {
                    changed = slot.1 != hwnd;
                    slot.1 = hwnd;
                }
                None => guard.push((label.to_string(), hwnd)),
            }
        }
        changed
    }

    fn forget_hwnd(hwnd: isize) {
        let mut removed_labels: Vec<String> = Vec::new();
        if let Ok(mut guard) = OVERLAY_HWNDS.try_write() {
            guard.retain(|(l, h)| {
                if *h == hwnd {
                    removed_labels.push(l.clone());
                    false
                } else {
                    true
                }
            });
        }
        if !removed_labels.is_empty() {
            if let Ok(mut guard) = OVERLAY_HIT_RECTS.try_write() {
                guard.retain(|(l, _)| !removed_labels.contains(l));
            }
        }
    }

    fn hwnd_for(label: &str) -> isize {
        let hwnd = OVERLAY_HWNDS
            .read()
            .ok()
            .and_then(|g| g.iter().find(|(l, _)| l == label).map(|(_, h)| *h))
            .unwrap_or(0);
        if hwnd != 0 && unsafe { IsWindow(hwnd) == 0 } {
            0
        } else {
            hwnd
        }
    }

    pub fn apply_hit_regions(hwnd: isize, rects: &[HitRect]) {
        if hwnd == 0 || unsafe { IsWindow(hwnd) == 0 } {
            return;
        }
        unsafe {
            let valid: Vec<&HitRect> = rects.iter().filter(|r| r.w > 0 && r.h > 0).collect();
            if valid.is_empty() {
                // An empty region excludes the entire window from receiving clicks
                let empty = CreateRectRgn(0, 0, 0, 0);
                if empty != 0 && SetWindowRgn(hwnd, empty, 0) == 0 {
                    let _ = DeleteObject(empty);
                }
                return;
            }

            let first = valid[0];
            let combined = CreateRectRgn(first.x, first.y, first.x + first.w, first.y + first.h);
            for r in &valid[1..] {
                let item = CreateRectRgn(r.x, r.y, r.x + r.w, r.y + r.h);
                CombineRgn(combined, combined, item, RGN_OR);
                DeleteObject(item);
            }

            if combined != 0 && SetWindowRgn(hwnd, combined, 1) == 0 {
                let _ = DeleteObject(combined);
                return;
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }

    pub fn set_hit_rects(label: String, rects: Vec<HitRect>) {
        let _serial = HIT_REGION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let changed = if let Ok(mut guard) = OVERLAY_HIT_RECTS.write() {
            match guard.iter_mut().find(|(l, _)| *l == label) {
                Some(slot) => {
                    if slot.1 == rects {
                        false
                    } else {
                        slot.1 = rects.clone();
                        true
                    }
                }
                None => {
                    guard.push((label.clone(), rects.clone()));
                    true
                }
            }
        } else {
            false
        };
        let hwnd = hwnd_for(&label);
        // A drag updates the tile's rects on every move. Applying them keeps the
        // region on the tile while the pointer is captured; clearing the region
        // instead is what made the whole screen swallow clicks mid-drag.
        if changed && hwnd != 0 {
            apply_hit_regions(hwnd, &rects);
        }
    }

    pub fn raise_above_everything(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Put a bottom-layer overlay at the bottom of the normal band: strictly
    /// above the top-level desktop host (Progman / WorkerW) and strictly below
    /// every visible ordinary window.
    ///
    /// Anchoring immediately above the desktop host rather than passing bare
    /// `HWND_BOTTOM` keeps the overlay in front of the desktop wallpaper in both
    /// normal mode and Show Desktop (`RaiseDesktop`). When no visible
    /// non-topmost window sits above the host (empty desktop or Show Desktop),
    /// `HWND_TOP` places the non-topmost overlay at the top of the non-topmost
    /// band. `SWP_NOACTIVATE` keeps the user's focus and typing where they were.
    pub fn lower_to_bottom(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let after = insert_after_above_desktop_host(hwnd);
            SetWindowPos(
                hwnd,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Show a window without activating or raising it. `SW_SHOW` is what
    /// `show()` uses, and that activation is what put the bottom overlay back on
    /// top after a fullscreen app closed. A bottom overlay also returns to its
    /// band; the top layer is already there.
    /// HWNDs intentionally hidden by presence for a fullscreen app so `WM_WINDOWPOSCHANGING`
    /// only strips `SWP_HIDEWINDOW` for Show Desktop / minimize-all, never for presence.
    static PRESENCE_HIDDEN: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashSet<isize>>,
    > = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

    pub fn set_presence_hidden(hwnd: isize, hidden: bool) {
        if hwnd == 0 {
            return;
        }
        if let Ok(mut guard) = PRESENCE_HIDDEN.lock() {
            guard.retain(|&h| unsafe { IsWindow(h) != 0 });
            if hidden {
                guard.insert(hwnd);
            } else {
                guard.remove(&hwnd);
            }
        }
    }

    fn is_presence_hidden(hwnd: isize) -> bool {
        PRESENCE_HIDDEN
            .lock()
            .ok()
            .is_some_and(|guard| guard.contains(&hwnd))
    }

    pub fn show_without_activating(hwnd: isize, bottom: bool) {
        if hwnd == 0 {
            return;
        }
        set_presence_hidden(hwnd, false);
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if bottom {
            lower_to_bottom(hwnd);
        }
    }

    /// Hide a desktop-layer window with the same Win32 path that showed it.
    ///
    /// Using Tauri's `hide()` after a raw `ShowWindow` is what made the second
    /// fullscreen app fail to hide the overlay: Tauri's cached visible flag was
    /// still false, so it skipped the call.
    pub fn hide_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        set_presence_hidden(hwnd, true);
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }

    /// Style an overlay window and remember it under its label, so the regions
    /// its page sends land on the right window.
    pub fn apply_overlay_desktop_pin(label: &str, hwnd: isize, stay_on_desktop: bool) {
        apply_desktop_pin(label, hwnd, stay_on_desktop);
        let new_hwnd = remember_hwnd(label, hwnd);
        unsafe {
            // Remove WS_EX_TRANSPARENT so the shaped regions receive clicks normally
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !WS_EX_TRANSPARENT);

            // Strip frame/caption/minimize styles so overlays have no non-client frame and
            // do not match shell MinimizeAll heuristics.
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            SetWindowLongPtrW(hwnd, GWL_STYLE, strip_overlay_frame_styles(style));

            // Disable DWM non-client rendering policy (no caption, frame, or drop shadows)
            let policy: u32 = DWMNCRP_DISABLED;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY,
                &policy as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );

            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        {
            let _serial = HIT_REGION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let rects: Vec<HitRect> = if new_hwnd {
                // Fresh or recreated HWND: drop any stale rects from a previous window so
                // the new overlay starts fully click-through until its page syncs rects.
                if let Ok(mut guard) = OVERLAY_HIT_RECTS.write() {
                    guard.retain(|(l, _)| l != label);
                }
                Vec::new()
            } else {
                OVERLAY_HIT_RECTS
                    .read()
                    .ok()
                    .and_then(|guard| {
                        guard
                            .iter()
                            .find(|(l, _)| l == label)
                            .map(|(_, r)| r.clone())
                    })
                    .unwrap_or_default()
            };
            apply_hit_regions(hwnd, &rects);
        }
        if crate::is_desktop_overlay_label(label) {
            lower_to_bottom(hwnd);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const WS_VISIBLE: isize = 0x10000000;
        const WS_CLIPSIBLINGS: isize = 0x04000000;

        #[test]
        fn anchors_below_lowest_visible_normal_app_and_above_progman() {
            let entries = [
                ZOrderEntry {
                    hwnd: 101,
                    visible: false,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 102,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 103,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
            ];
            assert_eq!(choose_anchor_above_host(50, 999, &entries), 102);
        }

        #[test]
        fn skips_self_owned_ime_and_host_ime_and_other_bottom_overlays() {
            let entries = [
                ZOrderEntry {
                    hwnd: 50,
                    visible: true,
                    topmost: false,
                    skip: true,
                },
                ZOrderEntry {
                    hwnd: 51,
                    visible: false,
                    topmost: false,
                    skip: true,
                },
                ZOrderEntry {
                    hwnd: 52,
                    visible: true,
                    topmost: false,
                    skip: true,
                },
                ZOrderEntry {
                    hwnd: 201,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
            ];
            assert_eq!(choose_anchor_above_host(50, 999, &entries), 201);
        }

        #[test]
        fn show_desktop_raised_progman_anchors_at_top_of_normal_band() {
            let entries = [
                ZOrderEntry {
                    hwnd: 301,
                    visible: false,
                    topmost: false,
                    skip: true,
                },
                ZOrderEntry {
                    hwnd: 302,
                    visible: true,
                    topmost: true,
                    skip: false,
                },
            ];
            assert_eq!(choose_anchor_above_host(50, 999, &entries), HWND_TOP);
        }

        #[test]
        fn empty_desktop_with_only_hidden_windows_anchors_at_top_of_normal_band() {
            let entries = [
                ZOrderEntry {
                    hwnd: 401,
                    visible: false,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 402,
                    visible: false,
                    topmost: false,
                    skip: false,
                },
            ];
            assert_eq!(choose_anchor_above_host(50, 999, &entries), HWND_TOP);
        }

        #[test]
        fn headless_missing_host_falls_back_to_hwnd_bottom() {
            assert_eq!(choose_anchor_above_host(50, 0, &[]), HWND_BOTTOM);
        }

        #[test]
        fn strip_overlay_frame_styles_removes_minimize_maximize_and_caption_bits() {
            let original = WS_VISIBLE
                | WS_CLIPSIBLINGS
                | WS_CAPTION
                | WS_THICKFRAME
                | WS_BORDER
                | WS_DLGFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX;
            let stripped = strip_overlay_frame_styles(original);
            assert_eq!(stripped, WS_VISIBLE | WS_CLIPSIBLINGS);
        }

        #[test]
        fn desktop_host_handle_is_top_level_when_shell_exists() {
            let shell = get_desktop_shell_hwnd();
            if shell == 0 {
                return;
            }
            let host = get_desktop_host_hwnd();
            assert_ne!(host, 0, "top-level desktop host HWND should exist");
            let style = unsafe { GetWindowLongPtrW(host, GWL_STYLE) };
            assert_eq!(
                style & WS_CHILD,
                0,
                "desktop host must be top-level, not WS_CHILD"
            );
        }

        #[test]
        fn reanchor_not_needed_when_immediately_above_host_below_apps() {
            let entries = [
                ZOrderEntry {
                    hwnd: 51,
                    visible: false,
                    topmost: false,
                    skip: true,
                },
                ZOrderEntry {
                    hwnd: 50,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 201,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
            ];
            assert!(!needs_reanchor_above_host(50, 999, &entries));
        }

        #[test]
        fn reanchor_not_needed_when_above_raised_host_below_topmost() {
            let entries = [
                ZOrderEntry {
                    hwnd: 50,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 302,
                    visible: true,
                    topmost: true,
                    skip: false,
                },
            ];
            assert!(!needs_reanchor_above_host(50, 999, &entries));
        }

        #[test]
        fn reanchor_needed_when_normal_app_sits_between_host_and_overlay() {
            let entries = [
                ZOrderEntry {
                    hwnd: 201,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
                ZOrderEntry {
                    hwnd: 50,
                    visible: true,
                    topmost: false,
                    skip: false,
                },
            ];
            assert!(needs_reanchor_above_host(50, 999, &entries));
        }

        #[test]
        fn reanchor_needed_when_overlay_dropped_behind_host() {
            assert!(needs_reanchor_above_host(
                50,
                999,
                &[ZOrderEntry {
                    hwnd: 201,
                    visible: true,
                    topmost: false,
                    skip: false,
                }]
            ));
            assert!(needs_reanchor_above_host(
                50,
                999,
                &[ZOrderEntry {
                    hwnd: 302,
                    visible: true,
                    topmost: true,
                    skip: false,
                }]
            ));
            assert!(needs_reanchor_above_host(50, 999, &[]));
        }
    }
}
