//! `real_file_operations_desktop_parity` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use tauri::{AppHandle, Emitter};

// ---------- real file operations (desktop parity) ----------

/// The on-disk path a widget points at, with its kind. Folders keep theirs in
/// `path`, files and launchable items in `target`.
pub(crate) fn widget_path(app: &AppHandle, id: &str) -> Result<(String, String), String> {
    store::with(app, |s| -> Result<(String, String), String> {
        let rec = s.get(id).ok_or("widget not found")?;
        let key = plugins::path_key(&rec.kind);
        let path = key
            .and_then(|k| rec.data.get(k))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if path.trim().is_empty() {
            return Err(format!("this {} has no path", rec.kind));
        }
        Ok((rec.kind.clone(), path))
    })
}

/// True when `path` is a real descendant of `root`, after resolving `..`,
/// symlinks and junctions. A lexical `starts_with` is not enough: a record or a
/// drop can say `C:\root\..\Users\me\secret`, which is outside the root but
/// still starts with its text.
pub(crate) fn is_under_root(root: &str, path: &str) -> bool {
    let (Ok(root), Ok(path)) = (std::fs::canonicalize(root), std::fs::canonicalize(path)) else {
        return false;
    };
    if path == root {
        return false;
    }
    let root = root
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    let path = path.to_string_lossy().to_ascii_lowercase();
    path.starts_with(&format!("{root}\\")) || path.starts_with(&format!("{root}/"))
}

/// Resolve the user's real Windows Desktop directory via `FOLDERID_Desktop`
/// (which handles OneDrive Desktop redirection), falling back to `%USERPROFILE%\Desktop`.
pub(crate) fn windows_desktop_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

        if let Ok(pwstr) = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }
        {
            let mut len = 0usize;
            unsafe {
                while *pwstr.0.add(len) != 0 {
                    len += 1;
                }
                let path = std::path::PathBuf::from(OsString::from_wide(
                    std::slice::from_raw_parts(pwstr.0, len),
                ));
                CoTaskMemFree(Some(pwstr.0 as *const _));
                if !path.as_os_str().is_empty() {
                    return Some(path);
                }
            }
        }
    }
    std::env::var("USERPROFILE")
        .ok()
        .map(|home| std::path::Path::new(&home).join("Desktop"))
}

/// True when the path is one this app manages (a desktop item under the configured
/// `files_root`), i.e. deleting or renaming the floatie may touch the file on disk.
/// Anything outside `files_root` is left alone so Floaty never mutates the real Windows
/// Desktop when `files_root` is unset, isolated, or pointed elsewhere.
pub(crate) fn is_desktop_item(app: &AppHandle, path: &str) -> bool {
    let root = load_settings(app).files_root;
    !root.trim().is_empty() && is_under_root(&root, path)
}

/// Delete a floatie the way the desktop would: a file or folder that lives on
/// the desktop goes to the Recycle Bin, so deleting the widget is a real
/// delete. Paths outside the desktop only lose their floatie.
#[tauri::command]
pub(crate) fn floaty_delete(id: String, app: AppHandle) -> Result<String, String> {
    let (kind, path) = widget_path(&app, &id)?;
    let managed = is_desktop_item(&app, &path) && plugins::is_desktop_item(&kind);
    let token = checkpoint_token(&app, "delete", &[&id]);
    let note = if managed {
        // Where the file went is *reported*, not assumed: `FOF_ALLOWUNDO` asks for the
        // bin, and a volume whose bin is disabled (or too small for the file) deletes
        // outright. The undo entry is only honest when it really is in the bin.
        match shell_ops::recycle_checked(std::path::Path::new(&path))? {
            shell_ops::Recycled::ToBin => {
                // one press puts the file back out of the bin and the floatie with it
                undo::add_disk_for(token, undo::DiskOp::recycled(&path));
                format!("moved '{}' to the recycle bin", path)
            }
            shell_ops::Recycled::Permanently => {
                // No disk entry: an "unrecycle" that cannot work is worse than no undo at
                // all, and the message is the only honest thing left to give.
                format!(
                    "deleted '{}' for good — this drive's Recycle Bin would not take it",
                    path
                )
            }
        }
    } else {
        format!("removed the floatie; '{}' stays on disk", path)
    };
    store::with(&app, |s| {
        s.remove(&id);
    });
    close_widget_async(&app, &id);
    sync_top_overlay(&app);
    app.emit("floaty-widget-removed", &id).ok();
    log_line(&app, &format!("delete {id}: {note}"));
    Ok(note)
}

/// The shell's own "Open with" picker.
#[tauri::command]
pub(crate) fn floaty_open_with(id: String, app: AppHandle) -> Result<(), String> {
    let (_, path) = widget_path(&app, &id)?;
    shell_ops::open_with(&path)
}

/// Show the item selected in File Explorer.
#[tauri::command]
pub(crate) fn floaty_reveal(id: String, app: AppHandle) -> Result<(), String> {
    let (_, path) = widget_path(&app, &id)?;
    shell_ops::reveal(&path)
}

/// The real Windows property sheet.
#[tauri::command]
pub(crate) fn floaty_properties(id: String, app: AppHandle) -> Result<(), String> {
    let (_, path) = widget_path(&app, &id)?;
    shell_ops::properties(&path)
}

/// Rename on disk, keeping the widget's label, target and folder path (plus nested
/// folder item targets) in step, and recording an undoable step.
#[tauri::command]
pub(crate) fn floaty_rename(
    id: String,
    name: String,
    app: AppHandle,
) -> Result<WidgetRecord, String> {
    let (kind, path) = widget_path(&app, &id)?;
    if !is_desktop_item(&app, &path) {
        return Err("only items on the desktop can be renamed on disk".into());
    }
    placement::checked_name(&name)?;
    let token = checkpoint_token(&app, "rename", &[&id]);
    let old = std::path::PathBuf::from(&path);
    let new_path = placement::rename_in_place(&old, &name)?;
    let old_str = old.to_string_lossy().to_string();
    let new_str = new_path.to_string_lossy().to_string();
    undo::add_disk_for(token, undo::DiskOp::moved(&old_str, &new_str));
    let new_name = new_path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| name.clone());
    let old_key = crate::asset_scope::path_key(&old_str);
    let old_prefix = format!("{old_key}\\");
    let rec = store::with(&app, |s| -> Result<WidgetRecord, String> {
        s.edit(&id, |r| {
            if let Some(obj) = r.data.as_object_mut() {
                obj.insert("name".to_string(), serde_json::Value::String(new_name));
                let path_field = plugins::path_key(&kind).unwrap_or_else(|| {
                    if kind == "folder" {
                        "path".to_string()
                    } else {
                        "target".to_string()
                    }
                });
                obj.insert(path_field, serde_json::Value::String(new_str.clone()));
                if plugins::is_group_kind(&kind) {
                    if let Some(serde_json::Value::Array(items)) = obj.get_mut("items") {
                        for item in items.iter_mut() {
                            if let Some(target_str) = item.get("target").and_then(|v| v.as_str()) {
                                let item_key = crate::asset_scope::path_key(target_str);
                                if let Some(rel) = item_key.strip_prefix(&old_prefix) {
                                    let updated = new_path.join(rel);
                                    if let Some(item_obj) = item.as_object_mut() {
                                        item_obj.insert(
                                            "target".to_string(),
                                            serde_json::Value::String(
                                                updated.to_string_lossy().into_owned(),
                                            ),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            r.clone()
        })
        .ok_or_else(|| "widget not found".to_string())
    })?;
    app.emit("floaty-widget-updated", &rec).ok();
    if kind == "folder" {
        app.emit("floaty-folder-changed", &id).ok();
    }
    log_line(
        &app,
        &format!("renamed {id}: {} -> {new_str}", old.display()),
    );

    // A rename can change the icon (x.txt -> x.png): re-resolve in the background
    // and push it, so the tile never keeps the icon of its old name.
    let old_ext = old.extension().map(|e| e.to_string_lossy().to_lowercase());
    let new_ext = new_path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    if old_ext != new_ext {
        let handle = app.clone();
        let target = new_str.clone();
        let widget_id = id.clone();
        tauri::async_runtime::spawn(async move {
            let resolved = {
                let t = target.clone();
                tauri::async_runtime::spawn_blocking(move || resolve_icon_url(&t))
                    .await
                    .ok()
                    .flatten()
            };
            let Some(icon) = resolved else { return };
            store::with(&handle, |s| {
                s.edit(&widget_id, |r| {
                    if let Some(obj) = r.data.as_object_mut() {
                        obj.insert("icon".to_string(), serde_json::Value::String(icon));
                    }
                });
            });
            handle.emit("floaty-icon-refreshed", &widget_id).ok();
            log_line(
                &handle,
                &format!("icon re-resolved after renaming {widget_id}"),
            );
        });
    }
    Ok(rec)
}

#[tauri::command]
pub(crate) fn floaty_quit(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_settings_window(&window)?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub(crate) async fn floaty_log(msg: String, app: AppHandle) {
    const MAX_WEBVIEW_LOG_CHARS: usize = 4096;
    let sanitized: String = msg
        .chars()
        .take(MAX_WEBVIEW_LOG_CHARS)
        .map(|c| match c {
            '\r' | '\n' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    log_line(&app, &format!("webview: {sanitized}"));
}

#[tauri::command]
pub(crate) fn floaty_desktop_rect(app: AppHandle) -> screens::Rect {
    let (x, y, w, h) = overlay_rect(&app);
    screens::Rect::new(x, y, w, h)
}

#[tauri::command]
pub(crate) fn floaty_monitors(app: AppHandle) -> Vec<screens::Rect> {
    screens(&app).iter().map(|s| s.logical).collect()
}
