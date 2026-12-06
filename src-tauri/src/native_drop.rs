//! File drops from Explorer onto the overlays.
//!
//! wry registers its `IDropTarget` on the WebView2 child windows that exist when
//! the webview is built. The page itself is drawn in windows owned by the
//! msedgewebview2 *browser* process (`Chrome_WidgetWin_1`,
//! `Chrome_RenderWidgetHostHWND`), and OLE's drop hit test only walks up to a
//! registered ancestor within one process: a target on our `Chrome_WidgetWin_0`
//! is never reached, so every drop is refused. Chromium also keeps its own
//! target on its windows for a moment and then removes it once
//! `SetAllowExternalDrop(false)` lands, so the walk has to be repeated.
//!
//! Register our own target on every window under the overlay, cross-process
//! included, and emit the `tauri://drag-*` events the frontend already listens
//! for. Positions go out in screen pixels: that is what OLE hands a drop target
//! and what the page's screen mapping expects, while wry's own event is
//! window-relative and only lines up on the primary screen.

use tauri::AppHandle;

#[cfg(windows)]
pub(crate) fn install(app: &AppHandle, label: &str) {
    win::install(app, label);
}

#[cfg(not(windows))]
pub(crate) fn install(_app: &AppHandle, _label: &str) {}

/// Called by the overlay once its drop listener is up. `RegisterDragDrop` has to run
/// on the window's own (OLE-initialised) thread.
#[tauri::command]
pub(crate) fn floaty_install_drop_target(
    app: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    let label = window.label().to_string();
    let handle = app.clone();
    app.run_on_main_thread(move || install(&handle, &label))
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
mod win {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::ptr;
    use std::time::Duration;

    use tauri::{AppHandle, Emitter, EventTarget, Manager};
    use windows::core::{implement, w, Interface, Ref, Result as WinResult, BOOL};
    use windows::Win32::Foundation::{HWND, LPARAM, POINTL};
    use windows::Win32::System::Com::{
        IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Ole::{
        IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetClassNameW, GetPropW, GetWindowThreadProcessId, IsWindow,
    };

    use crate::log_line;

    /// Chromium removes its own target shortly after it is created; these retries
    /// catch the render window once that has happened, and a renderer that is
    /// replaced later in the session.
    const RETRY_MS: [u64; 5] = [120, 400, 1000, 3000, 8000];

    thread_local! {
        // OLE keeps a raw pointer to each target, so these must outlive the call.
        static HELD: RefCell<HashMap<isize, IDropTarget>> = RefCell::new(HashMap::new());
        // `RegisterDragDrop` on a browser-owned window is a cross-process call and
        // can pump messages, so a walk can be re-entered from inside itself.
        static WALKING: Cell<bool> = const { Cell::new(false) };
        static AGAIN: Cell<bool> = const { Cell::new(false) };
    }

    #[derive(Clone, serde::Serialize)]
    struct Position {
        x: i32,
        y: i32,
    }

    #[derive(Clone, serde::Serialize)]
    struct WithPaths {
        paths: Vec<String>,
        position: Position,
    }

    #[derive(Clone, serde::Serialize)]
    struct At {
        position: Position,
    }

    #[implement(IDropTarget)]
    struct OverlayDropTarget {
        app: AppHandle,
        label: String,
        effect: Cell<DROPEFFECT>,
        entered: Cell<bool>,
    }

    impl OverlayDropTarget {
        fn emit<S: serde::Serialize + Clone>(&self, event: &str, payload: S) {
            let _ = self
                .app
                .emit_to(EventTarget::labeled(self.label.as_str()), event, payload);
        }
    }

    impl IDropTarget_Impl for OverlayDropTarget_Impl {
        fn DragEnter(
            &self,
            data: Ref<'_, IDataObject>,
            _keys: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> WinResult<()> {
            let Some(data) = data.as_ref() else {
                return Ok(());
            };
            let mut paths = Vec::new();
            let got = unsafe { paths_of(data, |p| paths.push(p)) };
            if !got {
                self.entered.set(false);
                self.effect.set(DROPEFFECT_NONE);
                unsafe { *effect = DROPEFFECT_NONE };
                return Ok(());
            }
            self.entered.set(true);
            self.effect.set(DROPEFFECT_COPY);
            self.emit(
                "tauri://drag-enter",
                WithPaths {
                    paths,
                    position: Position { x: pt.x, y: pt.y },
                },
            );
            unsafe { *effect = DROPEFFECT_COPY };
            Ok(())
        }

        fn DragOver(
            &self,
            _keys: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> WinResult<()> {
            if self.entered.get() {
                self.emit(
                    "tauri://drag-over",
                    At {
                        position: Position { x: pt.x, y: pt.y },
                    },
                );
            }
            unsafe { *effect = self.effect.get() };
            Ok(())
        }

        fn DragLeave(&self) -> WinResult<()> {
            if self.entered.replace(false) {
                self.emit("tauri://drag-leave", ());
            }
            Ok(())
        }

        fn Drop(
            &self,
            data: Ref<'_, IDataObject>,
            _keys: MODIFIERKEYS_FLAGS,
            pt: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> WinResult<()> {
            if !self.entered.replace(false) {
                unsafe { *effect = DROPEFFECT_NONE };
                return Ok(());
            }
            let Some(data) = data.as_ref() else {
                return Ok(());
            };
            let mut paths = Vec::new();
            if unsafe { paths_of(data, |p| paths.push(p)) } {
                crate::remember_drop(
                    &paths
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect::<Vec<_>>(),
                );
                self.emit(
                    "tauri://drag-drop",
                    WithPaths {
                        paths,
                        position: Position { x: pt.x, y: pt.y },
                    },
                );
            }
            unsafe { *effect = DROPEFFECT_COPY };
            Ok(())
        }
    }

    struct StgMediumGuard(STGMEDIUM);
    impl Drop for StgMediumGuard {
        fn drop(&mut self) {
            unsafe { ReleaseStgMedium(&mut self.0) };
        }
    }

    /// The paths in a drag, or `false` when it is not a file drag.
    /// `STGMEDIUM` is always released via `ReleaseStgMedium` per OLE ownership rules.
    unsafe fn paths_of(data: &IDataObject, mut push: impl FnMut(String)) -> bool {
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let Ok(medium) = (unsafe { data.GetData(&format) }) else {
            return false;
        };
        let guard = StgMediumGuard(medium);
        let hdrop = HDROP(unsafe { guard.0.u.hGlobal }.0 as _);
        for i in 0..unsafe { DragQueryFileW(hdrop, u32::MAX, None) } {
            let len = unsafe { DragQueryFileW(hdrop, i, None) } as usize;
            let mut buf = vec![0u16; len + 1];
            unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
            push(
                PathBuf::from(OsString::from_wide(&buf[..len]))
                    .display()
                    .to_string(),
            );
        }
        true
    }

    /// Every window under `top`, at any depth, in one list.
    fn descendants(top: HWND) -> Vec<HWND> {
        unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
            unsafe { (*(found.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }
        let mut found: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumChildWindows(Some(top), Some(each), LPARAM(&mut found as *mut _ as isize));
        }
        found
    }

    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..len])
    }

    /// Walk the overlay's tree until a pass finds nothing new. The only thing in
    /// this module that registers anything.
    fn settle(app: &AppHandle, label: &str) {
        if WALKING.replace(true) {
            AGAIN.set(true);
            return;
        }
        loop {
            AGAIN.set(false);
            walk(app, label);
            if !AGAIN.get() {
                break;
            }
        }
        WALKING.set(false);
    }

    /// Give every window under the overlay our target, unless it already carries
    /// it. Somebody else's target — Chromium's on its widget window — comes off
    /// first, so exactly one implementation answers.
    fn walk(app: &AppHandle, label: &str) {
        // Prune targets for destroyed HWNDs so closed overlays do not retain IDropTargets.
        HELD.with(|h| {
            h.borrow_mut()
                .retain(|k, _| unsafe { IsWindow(Some(HWND(*k as *mut _))) }.as_bool());
        });

        let Some(window) = app.get_webview_window(label) else {
            return;
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let top = HWND(hwnd.0 as *mut _);
        let mut installed = Vec::new();
        let mut refused = Vec::new();

        for hwnd in descendants(top) {
            let key = hwnd.0 as isize;
            let current = unsafe { GetPropW(hwnd, w!("OleDropTargetInterface")) };
            if let Some(ours) = HELD.with(|h| h.borrow().get(&key).map(|t| t.as_raw())) {
                if current.0 == ours {
                    continue;
                }
            }
            if !current.is_invalid() {
                let _ = unsafe { RevokeDragDrop(hwnd) };
            }
            let target: IDropTarget = OverlayDropTarget {
                app: app.clone(),
                label: label.to_string(),
                effect: Cell::new(DROPEFFECT_NONE),
                entered: Cell::new(false),
            }
            .into();
            match unsafe { RegisterDragDrop(hwnd, &target) } {
                Ok(()) => {
                    installed.push(class_of(hwnd));
                    HELD.with(|h| {
                        h.borrow_mut().insert(key, target);
                    });
                }
                Err(e) => {
                    let mut pid = 0u32;
                    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                    refused.push(format!("{}({pid}): {e}", class_of(hwnd)));
                }
            }
        }
        if !installed.is_empty() {
            log_line(
                app,
                &format!("[drop] target on {label}: {}", installed.join(", ")),
            );
        }
        if !refused.is_empty() {
            log_line(
                app,
                &format!("[drop] still refused on {label}: {}", refused.join("; ")),
            );
        }
    }

    pub(super) fn install(app: &AppHandle, label: &str) {
        settle(app, label);

        // Chromium's own target is removed shortly after creation; retry briefly with
        // bounded backoff while the window remains alive.
        let app = app.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            let mut walks: Vec<u64> = RETRY_MS.to_vec();
            walks.extend([2000, 2000, 2000]);
            for delay in walks {
                std::thread::sleep(Duration::from_millis(delay));
                if app.get_webview_window(&label).is_none() {
                    break;
                }
                let handle = app.clone();
                let label = label.clone();
                let _ = app.run_on_main_thread(move || settle(&handle, &label));
            }
        });
    }
}
