//! `start_on_boot` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use tauri::AppHandle;

// ---------- start on boot ----------

/// Make Windows start floaty when the user signs in — or stop doing that.
///
/// Uses `tauri-plugin-autostart` cleanly so only Floaty's own `HKCU\...\Run` value is
/// touched (never mutating Explorer's global `Serialize` keys or rewriting other apps'
/// `Run` entries).
pub(crate) fn set_start_on_boot(app: &AppHandle, on: bool) -> bool {
    use tauri_plugin_autostart::ManagerExt;

    let manager = app.autolaunch();

    // `is_enabled` reads the entry back, so this is a no-op when it already says
    // what we want (a launch, or a save that did not touch the setting).
    if manager.is_enabled().unwrap_or(false) == on {
        return true;
    }

    match if on {
        manager.enable()
    } else {
        manager.disable()
    } {
        Ok(()) => {
            log_line(
                app,
                if on {
                    "autostart: floaty will start when you sign in"
                } else {
                    "autostart: floaty will not start on its own"
                },
            );
            true
        }
        Err(e) => {
            let what = if on { "enable" } else { "disable" };
            log_line(app, &format!("autostart: FAILED to {what}: {e}"));
            false
        }
    }
}
