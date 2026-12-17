//! `start_on_boot` — Windows / OS autostart registration and reconciliation.
//!
//! Visibility is `pub(crate)` because `lib.rs` and `settings_store.rs` call in
//! across the module boundary.

use crate::*;
use tauri::AppHandle;

// ---------- start on boot ----------

#[cfg(windows)]
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

fn is_debug_target_exe(exe: &std::path::Path) -> bool {
    let mut prev_was_target = false;
    for comp in exe.components() {
        let std::path::Component::Normal(part) = comp else {
            prev_was_target = false;
            continue;
        };
        let Some(name) = part.to_str() else {
            prev_was_target = false;
            continue;
        };
        if prev_was_target && name.eq_ignore_ascii_case("debug") {
            return true;
        }
        prev_was_target = name.eq_ignore_ascii_case("target");
    }
    false
}

fn should_manage_autostart(
    is_debug_build: bool,
    has_data_dir_override: bool,
    exe: Option<&std::path::Path>,
) -> bool {
    if is_debug_build || has_data_dir_override {
        return false;
    }
    exe.is_some_and(|p| !is_debug_target_exe(p))
}

#[cfg(any(windows, test))]
fn format_run_value(exe: &std::path::Path) -> String {
    format!("\"{}\"", exe.display())
}

#[cfg(any(windows, test))]
fn run_value_matches_exe(stored: &str, exe: &std::path::Path) -> bool {
    stored.eq_ignore_ascii_case(&format_run_value(exe))
}

#[cfg(windows)]
mod win_reg {
    use super::RUN_SUBKEY;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
    };

    struct RegKeyGuard(HKEY);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn read_run_value(app_name: &str) -> Option<String> {
        let subkey = to_wide_nul(RUN_SUBKEY);
        let value_name = to_wide_nul(app_name);
        let mut bytes: u32 = 0;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS || bytes == 0 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let mut actual_bytes = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut actual_bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let unit_len = (actual_bytes as usize / 2).min(buf.len());
        let trimmed_len = buf[..unit_len]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(unit_len);
        Some(String::from_utf16_lossy(&buf[..trimmed_len]))
    }

    pub(super) fn write_run_value(app_name: &str, value: &str) -> Result<(), String> {
        let subkey = to_wide_nul(RUN_SUBKEY);
        let value_name = to_wide_nul(app_name);
        let mut raw_key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut raw_key,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed ({})", status.0));
        }
        let _guard = RegKeyGuard(raw_key);
        let wide = to_wide_nul(value);
        let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
        let status = unsafe {
            RegSetValueExW(
                raw_key,
                PCWSTR(value_name.as_ptr()),
                None,
                REG_SZ,
                Some(&bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed ({})", status.0));
        }
        Ok(())
    }
}

/// Make Windows start floaty when the user signs in — or stop doing that.
///
/// Uses `tauri-plugin-autostart` cleanly so only Floaty's own `HKCU\...\Run` value is
/// touched (never mutating Explorer's global `Serialize` keys or rewriting other apps'
/// `Run` entries). Skips debug builds and isolated `FLOATY_DATA_DIR` launches so tests
/// and dev sessions never overwrite the user's installed Run entry, and on Windows
/// verifies/repairs the exact quoted path in `HKCU\...\Run` for release launches.
pub(crate) fn set_start_on_boot(app: &AppHandle, on: bool) -> bool {
    use tauri_plugin_autostart::ManagerExt;

    let exe = std::env::current_exe().ok();
    let has_data_dir_override = std::env::var_os("FLOATY_DATA_DIR").is_some_and(|v| !v.is_empty());
    if !should_manage_autostart(
        cfg!(debug_assertions),
        has_data_dir_override,
        exe.as_deref(),
    ) {
        log_line(
            app,
            "autostart: skipped in debug/isolated launch (leaving Windows startup entry untouched)",
        );
        return true;
    }

    let manager = app.autolaunch();

    #[cfg(windows)]
    {
        let app_name = &app.package_info().name;
        if on {
            let already_enabled = manager.is_enabled().unwrap_or(false);
            let stored = win_reg::read_run_value(app_name);
            let path_ok = exe
                .as_deref()
                .zip(stored.as_deref())
                .is_some_and(|(e, s)| run_value_matches_exe(s, e));
            if already_enabled && path_ok {
                return true;
            }
            if let Err(e) = manager.enable() {
                log_line(app, &format!("autostart: FAILED to enable: {e}"));
                return false;
            }
            if let Some(exe) = exe.as_deref() {
                let desired = format_run_value(exe);
                if let Err(e) = win_reg::write_run_value(app_name, &desired) {
                    if !already_enabled {
                        let _ = manager.disable();
                    }
                    log_line(
                        app,
                        &format!("autostart: FAILED to write quoted Run entry: {e}"),
                    );
                    return false;
                }
            }
            if stored.is_some() && !path_ok {
                if let Some(exe) = exe.as_deref() {
                    log_line(
                        app,
                        &format!(
                            "autostart: repaired startup entry -> {}",
                            format_run_value(exe)
                        ),
                    );
                } else {
                    log_line(app, "autostart: floaty will start when you sign in");
                }
            } else {
                log_line(app, "autostart: floaty will start when you sign in");
            }
            true
        } else {
            if !manager.is_enabled().unwrap_or(false) && win_reg::read_run_value(app_name).is_none()
            {
                return true;
            }
            match manager.disable() {
                Ok(()) => {
                    log_line(app, "autostart: floaty will not start on its own");
                    true
                }
                Err(e) => {
                    log_line(app, &format!("autostart: FAILED to disable: {e}"));
                    false
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn autostart_is_skipped_for_debug_isolated_and_target_debug_launches() {
        let release_exe = Path::new(r"C:\Users\erict\AppData\Local\Floaty\floaty.exe");
        let debug_exe =
            Path::new(r"C:\Users\erict\OneDrive\Desktop\floaty\src-tauri\target\debug\floaty.exe");
        let uppercase_debug_exe = Path::new(r"C:\repo\TARGET\DEBUG\floaty.exe");

        assert!(!should_manage_autostart(true, false, Some(release_exe)));
        assert!(!should_manage_autostart(false, true, Some(release_exe)));
        assert!(!should_manage_autostart(false, false, Some(debug_exe)));
        assert!(!should_manage_autostart(
            false,
            false,
            Some(uppercase_debug_exe)
        ));
        assert!(!should_manage_autostart(false, false, None));
        assert!(should_manage_autostart(false, false, Some(release_exe)));
    }

    #[test]
    fn run_value_formatting_quotes_paths_and_rejects_stale_or_unquoted_entries() {
        let release_exe = Path::new(r"C:\Users\erict\AppData\Local\Floaty\floaty.exe");
        let spaced_exe = Path::new(r"C:\Program Files\Floaty App\floaty.exe");

        assert_eq!(
            format_run_value(release_exe),
            r#""C:\Users\erict\AppData\Local\Floaty\floaty.exe""#
        );
        assert_eq!(
            format_run_value(spaced_exe),
            r#""C:\Program Files\Floaty App\floaty.exe""#
        );

        assert!(run_value_matches_exe(
            r#""C:\Users\erict\AppData\Local\Floaty\floaty.exe""#,
            release_exe
        ));
        assert!(run_value_matches_exe(
            r#""c:\users\erict\appdata\local\floaty\floaty.exe""#,
            release_exe
        ));
        assert!(!run_value_matches_exe(
            r#"C:\Users\erict\AppData\Local\Floaty\floaty.exe "#,
            release_exe
        ));
        assert!(!run_value_matches_exe(
            r#"C:\Users\erict\OneDrive\Desktop\floaty\src-tauri\target\debug\floaty.exe "#,
            release_exe
        ));
        assert!(!run_value_matches_exe(
            r#""D:\Moved\Floaty\floaty.exe""#,
            release_exe
        ));
    }
}
