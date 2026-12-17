//! Putting the desktop's items on disk in the folder they mirror: the root scan,
//! the reconcile, and the record counter that keeps ids from repeating.
//!
//! Three jobs that used to be scattered. **The root scan** is what the pointed
//! directory actually holds, read once per sync. **The reconcile** is the mirror
//! proper — add what is new, refresh what moved, and take off the desktop what
//! is no longer there, which is the half that makes it a mirror rather than an
//! importer. **The counter** is why `sync_root` may number a new record itself:
//! it reads the store's counter and moves it when it is done, instead of the
//! watcher and the drag path each inventing ids.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the
//! module boundary.

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use tauri::{AppHandle, Emitter, Manager};

/// One reconcile at a time. Two scans can otherwise see the same empty slot,
/// create two records for one file, or write their id counters over each other.
static SYNC_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---------- putting dragged items on disk ----------

/// Compare two paths as text, case-insensitively and with either separator.
/// Used only for removing mirror records after a root change; it never decides
/// whether a file may be deleted.
fn path_under_text(root: &str, path: &str) -> bool {
    let root = root
        .trim()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_ascii_lowercase();
    if root.is_empty() {
        return false;
    }
    let path = path.replace('/', "\\").to_ascii_lowercase();
    path == root || path.starts_with(&format!("{root}\\"))
}

/// Take off the desktop the mirror records that belonged to the old root and
/// are not under the new one. Their files are untouched.
pub(crate) fn purge_root_records(app: &AppHandle, old_root: &str, new_root: &str) -> usize {
    if old_root.trim().is_empty() {
        return 0;
    }
    let ids: Vec<String> = store::with(app, |s| {
        let doomed: Vec<String> = s
            .iter()
            .filter(|rec| {
                let Some(path) = record_path(rec) else {
                    return false;
                };
                let under_old = is_under_root(old_root, &path) || path_under_text(old_root, &path);
                let under_new = !new_root.trim().is_empty()
                    && (is_under_root(new_root, &path) || path_under_text(new_root, &path));
                under_old && !under_new
            })
            .map(|rec| rec.id.clone())
            .collect();
        for id in &doomed {
            s.remove(id);
        }
        doomed
    });
    for id in &ids {
        hide_widget(app, id);
    }
    if !ids.is_empty() {
        log_line(
            app,
            &format!(
                "root: took {} old-root floatie(s) off the desktop",
                ids.len()
            ),
        );
    }
    ids.len()
}

/// The pointed root: the directory the floaties mirror. `None` when nothing is
/// pointed at (or the pointer went stale), which is the callers' cue to keep
/// their no-directory behaviour instead of inventing a location.
pub(crate) fn files_root_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    let root = load_settings(app).files_root;
    let p = std::path::PathBuf::from(root.trim());
    if p.is_dir() {
        Some(p)
    } else {
        None
    }
}

/// A dragged item may only be *moved* into a folder when the root owns it.
/// Anything from outside — an app icon pointing into Program Files or at a Start
/// Menu shortcut — is carried in as a shortcut file instead: a plain move there
/// would take the program out of its install directory.
pub(crate) fn can_move_into_folder(root: Option<&std::path::Path>, src: &std::path::Path) -> bool {
    let Some(r) = root else {
        return false;
    };
    // A `..` component is outside the folder however the text starts.
    if src
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    // Real paths get the full check (symlinks and junctions included); the
    // lexical fallback keeps the pure callers and their fixture paths working.
    if let (Ok(root), Ok(src)) = (r.canonicalize(), src.canonicalize()) {
        return src != root && src.starts_with(root);
    }
    src.starts_with(r)
}

/// A usable file name for the shortcut built from an item's label.
pub(crate) fn shortcut_file_name(name: &str) -> String {
    let stem: String = name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let stem = stem.trim().trim_end_matches('.').trim();
    let stem = if stem.is_empty() { "Shortcut" } else { stem };
    if stem.to_ascii_lowercase().ends_with(".lnk") {
        stem.to_string()
    } else {
        format!("{stem}.lnk")
    }
}

/// Whether a path already *is* a shortcut, in which case the file can simply be
/// copied: that keeps its arguments, working directory and icon exactly.
pub(crate) fn is_lnk_path(p: &std::path::Path) -> bool {
    p.extension()
        .map(|e| e.eq_ignore_ascii_case("lnk"))
        .unwrap_or(false)
}

/// Write a Windows shortcut natively via Win32 COM (`IShellLinkW` + `IPersistFile`)
/// so arbitrary Unicode / smart-quote filenames work without spawning a shell.
pub(crate) fn create_lnk(lnk: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::{Interface, PCWSTR};
        use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }

        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = if hr == S_OK || hr == S_FALSE {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                hr.ok().map_err(|e| format!("COM init failed: {e}"))?;
                false
            };
            let _com = ComGuard(should_uninit);

            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("IShellLinkW create failed: {e}"))?;
            let target_w: Vec<u16> = target
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            link.SetPath(PCWSTR(target_w.as_ptr()))
                .map_err(|e| format!("IShellLinkW SetPath failed: {e}"))?;

            let persist: IPersistFile = link
                .cast()
                .map_err(|e| format!("IPersistFile query failed: {e}"))?;
            let lnk_w: Vec<u16> = lnk
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            persist
                .Save(PCWSTR(lnk_w.as_ptr()), true)
                .map_err(|e| format!("IPersistFile Save failed: {e}"))?;
        }
        if !lnk.exists() {
            return Err("the shortcut was not created".into());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (lnk, target);
        Err("shortcuts are windows-only".into())
    }
}

/// Put a dragged item inside `dest_dir` on disk: the file itself when the root
/// owns it, otherwise a shortcut file. Returns the item rewritten to its new
/// home plus the line to log, or the reason it stayed put.
///
/// No app handle: the disk effect is the whole contract, and this is what the
/// tests drive.
pub(crate) fn place_item_in_dir(
    dest_dir: &std::path::Path,
    item: &FolderItem,
    root: Option<&std::path::Path>,
) -> Result<(FolderItem, String), String> {
    let src = std::path::PathBuf::from(&item.target);
    if !src.exists() {
        return Err(format!("{} is gone; left alone", src.display()));
    }
    let mut out = item.clone();

    if can_move_into_folder(root, &src) {
        let file_name = src
            .file_name()
            .ok_or_else(|| format!("{} has no file name", src.display()))?
            .to_os_string();
        let dest = placement::place_into(&src, dest_dir, None)?;
        out.target = dest.to_string_lossy().to_string();
        out.name = dest
            .file_name()
            .unwrap_or(&file_name)
            .to_string_lossy()
            .to_string();
        out.is_dir = dest.is_dir();
        return Ok((
            out,
            format!("moved into folder: {} -> {}", src.display(), dest.display()),
        ));
    }

    // outside the root: the original stays where it is, a shortcut moves in
    let file_name = if is_lnk_path(&src) {
        src.file_name()
            .ok_or_else(|| format!("{} has no file name", src.display()))?
            .to_os_string()
    } else {
        std::ffi::OsString::from(shortcut_file_name(&item.name))
    };
    let dest = placement::free_name(dest_dir, &file_name)
        .map_err(|e| format!("shortcut for {} FAILED: {e}", src.display()))?;
    let made: Result<(), String> = if is_lnk_path(&src) {
        fs::copy(&src, &dest).map(|_| ()).map_err(|e| e.to_string())
    } else {
        create_lnk(&dest, &src)
    };
    made.map_err(|e| format!("shortcut for {} FAILED: {e}", src.display()))?;
    out.target = dest.to_string_lossy().to_string();
    out.name = dest
        .file_name()
        .unwrap_or(&file_name)
        .to_string_lossy()
        .to_string();
    out.is_dir = false;
    Ok((
        out,
        format!(
            "shortcut in folder: {} -> {}",
            src.display(),
            dest.display()
        ),
    ))
}

/// Write the app's shortcut into the root: a copy when the app is already
/// floated through one (that keeps its arguments, working directory and icon),
/// otherwise a fresh .lnk pointing at the program. Returns the launcher's new
/// name and path plus the line to log.
pub(crate) fn shortcut_into_root(
    root: &std::path::Path,
    name: &str,
    path: &str,
) -> Result<(String, String, String), String> {
    let src = std::path::Path::new(path);
    let file_name = src
        .file_name()
        .ok_or_else(|| format!("{path} has no file name"))?;
    let file_name = if is_lnk_path(src) {
        file_name.to_os_string()
    } else {
        std::ffi::OsString::from(shortcut_file_name(name))
    };
    let dest = placement::free_name(root, &file_name)
        .map_err(|e| format!("app shortcut for {} FAILED: {e}", src.display()))?;
    let made: Result<(), String> = if is_lnk_path(src) {
        fs::copy(src, &dest).map(|_| ()).map_err(|e| e.to_string())
    } else {
        create_lnk(&dest, src)
    };
    made.map_err(|e| format!("app shortcut for {} FAILED: {e}", src.display()))?;
    let nm = dest
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string());
    let log = format!(
        "app shortcut in root: {} -> {}",
        src.display(),
        dest.display()
    );
    Ok((nm, dest.to_string_lossy().to_string(), log))
}

/// Materialise an app launcher as a shortcut file in the pointed root, so app
/// icons are files there like everything else (and grouping can move them).
/// Falls back to pointing straight at the app when there is no root.
pub(crate) fn app_into_root(app: &AppHandle, name: &str, path: &str) -> (String, String) {
    let unchanged = || (name.to_string(), path.to_string());
    let Some(root) = files_root_dir(app) else {
        return unchanged();
    };
    let src = std::path::Path::new(path);
    if crate::is_under_root(&root.to_string_lossy(), path) || !src.exists() {
        return unchanged();
    }
    match shortcut_into_root(&root, name, path) {
        Ok((nm, dest, log)) => {
            log_line(app, &log);
            (nm, dest)
        }
        Err(msg) => {
            log_line(app, &msg);
            unchanged()
        }
    }
}

/// Keep the icons already resolved for the same paths. A rescan returns items
/// with empty icons, and dropping the stored ones (say, because they are only
/// 32px) is what made folder tiles flap between an icon and a blank tile on
/// every launch: most file types and every directory resolve to 32px.
pub(crate) fn carry_icons_by_target(old: &[FolderItem], items: &mut [FolderItem]) {
    for item in items.iter_mut() {
        if let Some(prev) = old.iter().find(|o| o.target == item.target) {
            if !prev.icon.is_empty() && prev.icon != "none" {
                item.icon = prev.icon.clone();
            }
        }
    }
}

/// Same, matched by name: for a rescan after the folder itself was renamed on
/// disk, where every target path moved but the items are the same files.
pub(crate) fn carry_icons_by_name(old: &[FolderItem], items: &mut [FolderItem]) {
    for item in items.iter_mut() {
        if let Some(prev) = old.iter().find(|o| o.name == item.name) {
            if !prev.icon.is_empty() && prev.icon != "none" {
                item.icon = prev.icon.clone();
            }
        }
    }
}

pub(crate) fn scan_folder_items(dir_path: &std::path::Path) -> Vec<FolderItem> {
    try_scan_folder_items(dir_path).unwrap_or_default()
}

/// The same scan, but a folder that could not be read is an error rather than
/// an empty folder. A transient lock must not be persisted as "no items".
pub(crate) fn try_scan_folder_items(dir_path: &std::path::Path) -> Result<Vec<FolderItem>, String> {
    if !dir_path.is_dir() {
        return Err(format!("{} is not a folder", dir_path.display()));
    }
    let mut items = Vec::new();
    let entries =
        std::fs::read_dir(dir_path).map_err(|e| format!("{}: {e}", dir_path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir_path.display()))?;
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.')
            || file_name.eq_ignore_ascii_case("desktop.ini")
            || file_name.eq_ignore_ascii_case("thumbs.db")
        {
            continue;
        }
        let is_dir = path.is_dir();
        let target = path.to_string_lossy().to_string();
        items.push(FolderItem {
            name: file_name,
            target,
            icon: String::new(),
            is_dir,
        });
    }
    items.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            b.is_dir.cmp(&a.is_dir)
        } else {
            a.name.to_lowercase().cmp(&b.name.to_lowercase())
        }
    });
    Ok(items)
}

/// Close a widget window off the command thread (same reason as creation).
pub(crate) fn close_widget_async(app: &AppHandle, id: &str) {
    if app.get_webview_window("desktop-overlay").is_some() {
        // the overlay draws it: tell the overlay to drop it
        app.emit("floaty-widget-removed", id).ok();
    }
    // A widget can have a window of its own *in overlay mode too* — a pinned one
    // does — and that window has to come down for real: leaving it up left a
    // second copy of the widget on the desktop (and the overlay was asked to
    // drop a widget it was not drawing).
    if app.get_webview_window(&widget_label(id)).is_none() {
        return;
    }
    let handle = app.clone();
    let owned = id.to_string();
    std::thread::spawn(move || {
        let h2 = handle.clone();
        let id2 = owned.clone();
        if let Err(e) = handle.run_on_main_thread(move || {
            if let Some(w) = h2.get_webview_window(&widget_label(&id2)) {
                if let Err(e) = w.close() {
                    log_line(&h2, &format!("close window FAILED for {id2}: {e}"));
                }
            }
        }) {
            log_line(
                &handle,
                &format!("main-thread dispatch FAILED for {owned}: {e}"),
            );
        }
    });
}

pub(crate) fn launch_target(app: &AppHandle, target: &str) -> Result<(), String> {
    log_line(app, &format!("launch -> {target}"));
    shell_ops::open_default(target)
}

#[tauri::command]
pub(crate) fn floaty_launch(id: String, app: AppHandle) -> Result<(), String> {
    let target = store::with(&app, |s| {
        s.get(&id)
            .filter(|r| is_path_kind(&r.kind))
            .and_then(record_path)
            .ok_or("launcher not found")
    })?;
    if target.trim().is_empty() {
        return Err("launcher has no target".into());
    }
    log_line(&app, &format!("launch {id} -> {target}"));
    launch_target(&app, &target)
}

#[tauri::command]
pub(crate) fn floaty_launch_target(target: String, app: AppHandle) -> Result<(), String> {
    if target.trim().is_empty() {
        return Err("empty target".into());
    }
    // A folder launches what the desktop holds, and nothing else.
    if !store::with(&app, |s| held_targets(s.iter()).contains(&target)) {
        return Err("that is not an item of the desktop".into());
    }
    log_line(&app, "launch target from folder");
    launch_target(&app, &target)
}

/// Called (fire-and-forget) when an app icon is dropped after a manual drag.
/// If the drop point lands on another icon/folder window, merge them.
/// Returns the folder id when a merge happened.
/// The page's "I let go here". The merge itself lives in `floaty_dropped_inner`.
///
/// This wrapper is where a *move* becomes undoable: a drop that merges takes its own
/// checkpoint inside (with the same remembered origin), and a drop that does not is still
/// a change to the desktop — the icon is somewhere new, and undoing that means putting it
/// back on the spot it came from.
#[tauri::command]
pub(crate) fn floaty_dropped(
    id: String,
    x: Option<i32>,
    y: Option<i32>,
    app: AppHandle,
) -> Option<String> {
    let origin = drag_origin(&id);
    let merged = floaty_dropped_inner(id.clone(), x, y, app.clone(), origin);
    // A page that announced a gesture has already been snapshotted at pointerdown, and
    // commits it at pointerup; recording a second step here would spend two Ctrl+Alt+Z
    // presses on one drag. A move that arrives without a gesture — a plugin, a script, a
    // probe — still gets its own step.
    if merged.is_none() && !undo::gesture_pending() {
        record_move(&app, &id, origin);
    }
    forget_drag_origin(&id);
    merged
}

pub(crate) fn floaty_dropped_inner(
    id: String,
    x: Option<i32>,
    y: Option<i32>,
    app: AppHandle,
    origin: Option<(i32, i32)>,
) -> Option<String> {
    // Where the drop is, as a point in record space.
    //
    // The page's coordinates are used *while they agree with the record about which
    // screen the floatie is on*. After a drag that crossed to another screen they do not:
    // the page clamps a drag to the screen it began on, so a drop onto the second screen
    // would be vetted against the tiles at the first screen's edge — merging a real file
    // with nothing on screen to explain it. The record is where the floatie actually is,
    // because the drag handed it over on the way.
    let list = screens(&app);
    let (w, h, stored) = store::with(&app, |s| {
        let rec = s.get(&id)?;
        let (w, h) = plugins::size(&rec.kind, &rec.data);
        Some((w as i32, h as i32, (rec.x, rec.y)))
    })?;
    let on_screen = |px: i32, py: i32| screens::screen_of(&list, px as f64, py as f64);
    let (cx, cy) = if let (Some(px), Some(py)) = (x, y) {
        let (px, py) = if on_screen(px, py) == on_screen(stored.0, stored.1) {
            (px, py)
        } else {
            stored
        };
        // Nothing is dropped where no window draws it: the band between two screens at
        // different scales belongs to none of them, so the floatie comes back first and
        // the drop is judged where it actually is.
        let (px, py) = if on_screen(px, py).is_none() {
            rehome_stranded(&app, "drop");
            store::with(&app, |s| s.get(&id).map(|rec| (rec.x, rec.y)))?
        } else {
            (px, py)
        };
        (px + w / 2, py + h / 2)
    } else {
        let me = app.get_webview_window(&widget_label(&id))?;
        let (mp, ms) = (me.outer_position().ok()?, me.inner_size().ok()?);
        (mp.x + ms.width as i32 / 2, mp.y + ms.height as i32 / 2)
    };

    // candidate targets (snapshot under the lock, probe windows after release)
    let mut cands: Vec<(String, String)> = store::with(&app, |s| {
        s.iter()
            .filter(|r| r.id != id && plugins::is_desktop_item(&r.kind))
            .map(|r| (r.id.clone(), r.kind.clone()))
            .collect()
    });
    // The preview sorts by id; the store is a HashMap, so iterating it here
    // would pick whichever overlapping tile happens to come first.
    cands.sort_by(|a, b| a.0.cmp(&b.0));
    let is_overlay = app.get_webview_window("desktop-overlay").is_some();
    let mut hit: Option<(String, String)> = None;
    for (oid, kind) in cands {
        // The slop belongs to `exchange::SLOP`, and the rule to `exchange::hits`:
        // this is the same "did I mean to drop on that" the paste path and the merge
        // preview ask, so the 12px is stated once and the rects below cannot drift
        // from it.
        let tile = if is_overlay {
            let Some(tile) = store::with(&app, |s| {
                s.get(&oid).map(|r| {
                    let (w, h) = plugins::size(&r.kind, &r.data);
                    exchange::Hit {
                        x: r.x as f64,
                        y: r.y as f64,
                        w,
                        h,
                    }
                })
            }) else {
                continue;
            };
            tile
        } else if let Some(w) = app.get_webview_window(&widget_label(&oid)) {
            if let (Ok(p), Ok(s)) = (w.outer_position(), w.inner_size()) {
                exchange::Hit {
                    x: p.x as f64,
                    y: p.y as f64,
                    w: s.width as f64,
                    h: s.height as f64,
                }
            } else {
                continue;
            }
        } else {
            continue;
        };
        if exchange::hits(&tile, cx as f64, cy as f64) {
            hit = Some((oid, kind));
            break;
        }
    }
    let (target_id, target_kind) = hit?;
    // Validate both the dragged item and the target before pushing an undo checkpoint
    // or mutating the store, so invalid/vanished items never delete records or clear redo.
    let mut dragged = store::with(&app, |s| {
        let rec = s.get(&id)?;
        let item = widget_as_folder_item(rec)?;
        if item.target.trim().is_empty() {
            return None;
        }
        s.get(&target_id)?;
        Some(item)
    })?;
    let target_item_opt = if target_kind != "folder" {
        Some(store::with(&app, |s| {
            widget_as_folder_item(s.get(&target_id)?)
        })?)
    } else {
        None
    };

    log_line(
        &app,
        &format!(
            "merge: {id} into {target_id} — dragged from {}",
            origin
                .map(|(x, y)| format!("{x},{y}"))
                .unwrap_or_else(|| "an unknown place".to_string())
        ),
    );
    let token = checkpoint_with_origin(
        &app,
        "merge",
        &[&id, &target_id],
        origin.map(|(x, y)| (id.as_str(), x, y)),
    );

    // the pointed root, read once — outside the widget lock (it comes from disk)
    let root = files_root_dir(&app);
    let root_str = root
        .as_ref()
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_default();

    if target_kind == "folder" {
        let folder_path = store::with(&app, |s| s.get(&target_id).and_then(record_path));
        // Run disk file moves, shortcut COM calls, and icon extraction outside the store lock
        // so other desktop reads/writes are never blocked behind Explorer/disk I/O.
        if let Some(ref fpath) = folder_path {
            let dest_dir = std::path::Path::new(fpath);
            let allowed_dest = !root_str.is_empty()
                && (same_path(fpath, &root_str) || is_under_root(&root_str, fpath));
            if allowed_dest && dest_dir.is_dir() {
                let moved_from = dragged.target.clone();
                let placed = match place_item_in_dir(dest_dir, &dragged, root.as_deref()) {
                    Ok((item, log)) => {
                        log_line(&app, &log);
                        Some(item)
                    }
                    Err(log) => {
                        log_line(&app, &log);
                        None
                    }
                };
                if let Some(placed) = placed {
                    dragged = placed;
                    if !std::path::Path::new(&moved_from).exists() {
                        undo::add_disk_for(
                            token,
                            undo::DiskOp::moved(&moved_from, &dragged.target),
                        );
                    } else if dragged.target != moved_from {
                        undo::add_disk_for(token, undo::DiskOp::discard(&dragged.target));
                    }
                }
            }
        }
        if dragged.icon.is_empty() && !dragged.is_dir {
            dragged.icon = resolve_icon_url(&dragged.target).unwrap_or_default();
        }
        // Atomically update folder and remove dragged item in one store lock.
        let merged = store::with(&app, |s| {
            s.edit(&target_id, |rec| {
                let mut items = folder_items(rec);
                if !items
                    .iter()
                    .any(|it| it.target.eq_ignore_ascii_case(&dragged.target))
                {
                    items.push(dragged);
                    set_folder_items(rec, &items);
                }
            })?;
            s.remove(&id);
            Some(())
        });
        merged?;
        close_widget_async(&app, &id);
        app.emit("floaty-folder-changed", &target_id).ok();
        log_line(&app, &format!("merged {id} into folder {target_id}"));
        return Some(target_id);
    }

    // target is an app/file icon: the two land in a *new folder in the pointed root*,
    // named the way Windows names one. The dragged files move into it; an app
    // icon, whose program lives outside the root, is carried in as a shortcut
    // file instead of being moved out of its install directory.
    let titem = target_item_opt?;

    if let Some(dir) = root
        .as_deref()
        .and_then(|r| match placement::create_new_folder(r) {
            Ok(d) => Some(d),
            Err(e) => {
                log_line(&app, &format!("new folder FAILED in {}: {e}", r.display()));
                None
            }
        })
    {
        // The folder is new on disk, so undoing this grouping has to take it
        // away again — after the items inside it have been moved back out.
        undo::add_disk_for(token, undo::DiskOp::discard_dir(&dir.to_string_lossy()));
        let sources = [titem.target.clone(), dragged.target.clone()];
        let mut placed: Vec<FolderItem> = Vec::new();
        let mut moved: Vec<(String, String)> = Vec::new();
        for (it, source) in [&titem, &dragged].into_iter().zip(sources.iter()) {
            match place_item_in_dir(&dir, it, root.as_deref()) {
                Ok((item, log)) => {
                    log_line(&app, &log);
                    moved.push((source.clone(), item.target.clone()));
                    placed.push(item);
                }
                Err(log) => log_line(&app, &log),
            }
        }
        // One op per item that landed: the file moved into the folder (undo
        // moves it back) or a shortcut was written because the original lives
        // outside the root (undo takes the new file away and leaves the original
        // alone). Which one happened is a question about the disk.
        for (source, target) in &moved {
            if !std::path::Path::new(source).exists() {
                undo::add_disk_for(token, undo::DiskOp::moved(source, target));
            } else if target != source {
                undo::add_disk_for(token, undo::DiskOp::discard(target));
            }
        }
        if !placed.is_empty() {
            let trec = store::with(&app, |s| {
                s.remove(&id);
                s.remove(&target_id)
            })?;
            let (tx, ty) = (trec.x, trec.y);
            close_widget_async(&app, &id);
            close_widget_async(&app, &target_id);

            // rescan the directory: items are files again (the shortcuts are new
            // on disk), so carry over the icons already resolved for them
            let mut items = scan_folder_items(&dir);
            carry_icons_by_name(&placed, &mut items);
            let name = dir
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_else(|| "Folder".to_string());
            let mut data = serde_json::json!({
                "name": name,
                "path": dir.to_string_lossy(),
                "items": items,
            });
            data["pinned"] = serde_json::Value::Bool(true);
            return match create_record_with(&app, "folder", data, Some((tx, ty))) {
                Ok(rec) => {
                    undo::add_created_for(token, &rec.id);
                    log_line(
                        &app,
                        &format!(
                            "grouped {id} + {target_id} into {} ({})",
                            rec.id,
                            dir.display()
                        ),
                    );
                    Some(rec.id)
                }
                Err(e) => {
                    log_line(&app, &format!("folder create FAILED: {e}"));
                    None
                }
            };
        }
        // nothing landed: don't leave an empty folder behind
        fs::remove_dir(&dir).ok();
    }

    // no pointed root (or the folder could not be made): fold both into an
    // in-app folder at the target's spot, as before
    let mut items = vec![titem, dragged];
    for it in items.iter_mut() {
        if it.icon.is_empty() && !it.is_dir {
            it.icon = resolve_icon_url(&it.target).unwrap_or_default();
        }
    }
    let trec = store::with(&app, |s| {
        s.remove(&id);
        s.remove(&target_id)
    })?;
    let (tx, ty) = (trec.x, trec.y);
    close_widget_async(&app, &id);
    close_widget_async(&app, &target_id);
    let data = serde_json::json!({ "name": "Folder", "items": items });
    match create_record_with(&app, "folder", data, Some((tx, ty))) {
        Ok(rec) => {
            undo::add_created_for(token, &rec.id);
            log_line(&app, &format!("grouped {id} + {target_id} into {}", rec.id));
            Some(rec.id)
        }
        Err(e) => {
            log_line(&app, &format!("folder create FAILED: {e}"));
            None
        }
    }
}

/// Where an item goes when it is pulled out of a folder.
///
/// Two shapes. A folder backed by a directory on disk holds its items *inside*
/// that directory, so an item comes out beside it (`<folder>/..`). A folder made
/// in-app by grouping has no directory at all — its record carries no `path` and
/// its items were never moved anywhere — so they stay exactly where they are,
/// which is what returning the item's own directory means to the caller (it skips
/// the move when the destination is not different).
///
/// That second case used to step two levels up from the item; for a desktop item
/// that is the parent of the *Desktop*, so ungrouping a folder of desktop icons
/// moved them out of the Desktop (two of the user's landed in the OneDrive root).
pub(crate) fn ungroup_dest_dir(
    folder_path: Option<&str>,
    src: &std::path::Path,
) -> Option<std::path::PathBuf> {
    match folder_path {
        Some(fp) => std::path::Path::new(fp).parent().map(|p| p.to_path_buf()),
        None => src.parent().map(|p| p.to_path_buf()),
    }
}

/// Pull one file/folder out of a folder: remove the item, move it out on disk
/// to the parent directory (relative path change), and float it as its own widget.
#[tauri::command]
pub(crate) fn floaty_ungroup(
    folder_id: String,
    index: usize,
    x: i32,
    y: i32,
    app: AppHandle,
) -> Result<WidgetRecord, String> {
    // Validate inputs and capture before-state before pushing an undo checkpoint so
    // an invalid call never wipes the redo stack.
    let (mut item, folder_path, before_json) = store::with(&app, |s| -> Result<_, String> {
        let rec = s.get(&folder_id).ok_or("folder not found")?;
        if rec.kind != "folder" {
            return Err("not a folder".into());
        }
        let before = serde_json::to_value(rec).ok();
        let folder_path = record_path(rec);
        let mut items = folder_items(rec);
        if index >= items.len() {
            return Err("bad index".into());
        }
        let item = items.remove(index);
        if item.target.trim().is_empty() {
            return Err("empty target".into());
        }
        if s.edit(&folder_id, |rec| set_folder_items(rec, &items))
            .is_none()
        {
            return Err("folder not found".into());
        }
        Ok((item, folder_path, before))
    })?;
    let (token, depth) = undo::push_token(
        "ungroup",
        vec![undo::Restore {
            id: folder_id.clone(),
            record: before_json,
        }],
    );
    log_line(
        &app,
        &format!("undo: 'ungroup' can be undone ({depth} on the stack)"),
    );
    app.emit("floaty-folder-changed", &folder_id).ok();

    // Move file/directory out on disk to the parent directory, strictly inside files_root
    let src_path = std::path::PathBuf::from(&item.target);
    let root_dir = files_root_dir(&app);
    if src_path.exists() {
        let dest_dir = ungroup_dest_dir(folder_path.as_deref(), &src_path);

        if let (Some(root_path), Some(dest_dir_path)) = (root_dir.as_ref(), dest_dir) {
            let root_str = root_path.to_string_lossy();
            let src_str = src_path.to_string_lossy();
            let dest_str = dest_dir_path.to_string_lossy();
            let src_in_root = is_under_root(&root_str, &src_str);
            let dest_in_root =
                same_path(&dest_str, &root_str) || is_under_root(&root_str, &dest_str);
            // One `if let` rather than a nested pair: this crate is edition 2021, where the
            // let-chain clippy would rather see is not available.
            let parent = src_path.parent().unwrap_or(&src_path);
            if let Some(file_name) = src_path.file_name().filter(|_| {
                src_in_root && dest_in_root && dest_dir_path.is_dir() && dest_dir_path != parent
            }) {
                // The move's own outcome is the condition: nothing to do when the path did
                // not change, and the log and the undo below only make sense if it moved.
                // A failed move leaves the item where it is, so it becomes a floatie below
                // all the same — only the reason is worth saying out loud.
                match placement::place_into(&src_path, &dest_dir_path, None) {
                    Ok(dest_path) if dest_path != src_path => {
                        log_line(
                            &app,
                            &format!(
                                "moved out of folder on disk: {} -> {}",
                                src_path.display(),
                                dest_path.display()
                            ),
                        );
                        undo::add_disk_for(
                            token,
                            undo::DiskOp::moved(
                                &src_path.to_string_lossy(),
                                &dest_path.to_string_lossy(),
                            ),
                        );
                        item.target = dest_path.to_string_lossy().to_string();
                        item.name = dest_path
                            .file_name()
                            .unwrap_or(file_name)
                            .to_string_lossy()
                            .to_string();
                        item.is_dir = dest_path.is_dir();
                    }
                    Ok(_) => {}
                    Err(e) => log_line(&app, &e),
                }
            }
        }
    }

    // Treat as new floatie: directory -> folder floatie, launchable -> app
    // launcher floatie, anything else -> file floatie
    let target_path = std::path::Path::new(&item.target).to_path_buf();
    let is_dir = item.is_dir || target_path.is_dir();
    let rec = if is_dir {
        let sub_items = scan_folder_items(&target_path);
        let mut data = serde_json::json!({
            "name": item.name,
            "path": item.target,
            "items": sub_items,
        });
        data["pinned"] = serde_json::Value::Bool(true);
        create_record_with(&app, "folder", data, Some((x, y)))?
    } else {
        let mut data = serde_json::json!({
            "name": item.name,
            "target": item.target,
            "icon": item.icon,
        });
        data["pinned"] = serde_json::Value::Bool(true);
        create_record_with(&app, kind_for_path(&target_path, false), data, Some((x, y)))?
    };

    // the record this made is the other half of the undo
    undo::add_created_for(token, &rec.id);
    log_line(
        &app,
        &format!(
            "ungrouped {} from {folder_id} as {} (kind: {})",
            item.name, rec.id, rec.kind
        ),
    );
    Ok(rec)
}

#[tauri::command]
pub(crate) fn floaty_rename_folder_dir(
    folder_id: String,
    new_name: String,
    app: AppHandle,
) -> Result<(), String> {
    let old_p = store::with(&app, |s| -> Result<Option<String>, String> {
        let rec = s.get(&folder_id).ok_or("folder not found")?;
        Ok(record_path(rec))
    })?;
    let Some(old_p) = old_p else {
        return Ok(());
    };
    if !is_desktop_item(&app, &old_p) {
        return Err("only desktop folders can be renamed on disk".into());
    }
    let p = std::path::PathBuf::from(&old_p);
    if !p.exists() {
        return Ok(());
    }
    placement::checked_name(&new_name)?;
    let token = checkpoint_token(&app, "rename", &[&folder_id]);
    let dest = placement::rename_in_place(&p, &new_name)?;
    if dest == p {
        return Ok(());
    }
    let new_p_str = dest.to_string_lossy().to_string();
    undo::add_disk_for(token, undo::DiskOp::moved(&old_p, &new_p_str));
    let rescanned = try_scan_folder_items(&dest);
    if let Err(ref e) = rescanned {
        log_line(&app, &format!("rename: folder not rescanned: {e}"));
    }
    store::with(&app, |s| {
        s.edit(&folder_id, |rec| {
            let path_key = plugins::path_key(&rec.kind).unwrap_or_else(|| "path".to_string());
            if let Some(obj) = rec.data.as_object_mut() {
                obj.insert(path_key, serde_json::Value::String(new_p_str.clone()));
                obj.insert(
                    "name".to_string(),
                    serde_json::Value::String(new_name.clone()),
                );
            }
            let old_items = folder_items(rec);
            if let Ok(mut items) = rescanned {
                carry_icons_by_name(&old_items, &mut items);
                set_folder_items(rec, &items);
            }
        });
    });
    let (old_path, new_path) = (old_p, new_p_str);
    app.emit("floaty-folder-changed", &folder_id).ok();
    log_line(
        &app,
        &format!("renamed folder dir on disk: {old_path} -> {new_path}"),
    );
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesSyncResult {
    pub files: usize,
    pub dirs: usize,
    pub total: usize,
    /// Whether this reconcile actually moved anything. The watcher fires it on
    /// any name change, and most of those turn out to be nothing.
    #[serde(default)]
    pub changed: bool,
}

#[tauri::command]
pub(crate) fn floaty_sync_files(
    root: Option<String>,
    app: AppHandle,
) -> Result<FilesSyncResult, String> {
    sync_root(root, app, false, None)
}

/// Did a watcher burst reach this folder? The names are relative to the root
/// (`Games`, `Games\new.lnk`), so a folder is affected when the first component
/// is its own name. Case-insensitive like every other path comparison here.
pub(crate) fn change_touches(dir: &std::path::Path, changed: &[String]) -> bool {
    let Some(name) = dir.file_name() else {
        return true;
    };
    let name = name.to_string_lossy().to_ascii_lowercase();
    changed.iter().any(|rel| {
        rel.split(['\\', '/'])
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case(&name))
    })
}

/// Mirror the pointed root: bring the desktop in step with what the folder
/// actually holds — add what is new, refresh what moved, and (the half that
/// makes this a mirror rather than an importer) take off the desktop what is no
/// longer there. `quiet` keeps the watcher's no-op passes out of the log, and
/// `changed` scopes a watcher pass to the folders its burst named.
pub(crate) fn sync_root(
    root: Option<String>,
    app: AppHandle,
    quiet: bool,
    changed: Option<&[String]>,
) -> Result<FilesSyncResult, String> {
    let _sync = SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let started = std::time::Instant::now();
    let previous_root = load_settings(&app).files_root;
    let target_root = match root {
        Some(r) if !r.trim().is_empty() => {
            if !is_files_root_allowed(&r, &previous_root) {
                return Err("choose the desktop's folder in the dialog first".into());
            }
            let mut s = load_settings(&app);
            s.files_root = r.trim().to_string();
            write_settings(&app, &s);
            s.files_root
        }
        _ => load_settings(&app).files_root,
    };

    if target_root.trim().is_empty() {
        // Nothing is pointed at: nothing to follow, mirror or watch.
        fs_watch::retarget(None, app.clone());
        return Ok(FilesSyncResult {
            files: 0,
            dirs: 0,
            total: 0,
            changed: false,
        });
    }

    let base_path = std::path::PathBuf::from(&target_root);
    if !base_path.is_dir() {
        // The root may be a removable/cloud folder that is not mounted yet. Arm
        // the watcher anyway; it waits and reconciles when the folder appears.
        fs_watch::retarget(Some(target_root.clone()), app.clone());
        return Err(format!("'{}' is not a valid directory", target_root));
    }
    if previous_root != target_root {
        purge_root_records(&app, &previous_root, &target_root);
    }
    allow_asset_path(&app, &target_root);

    let mut files_count = 0;
    let mut dirs_count = 0;

    let (mut occupied_positions, existing_map) = store::with(&app, |s| {
        let occupied: Vec<(i32, i32)> = s.iter().map(|w| (w.x, w.y)).collect();
        let mut map: HashMap<String, (String, String)> = HashMap::new();
        for w in s.iter() {
            if let Some(p) = record_path(w) {
                map.insert(
                    crate::asset_scope::path_key(&p),
                    (w.id.clone(), w.kind.clone()),
                );
            }
        }
        (occupied, map)
    });

    let mut min_x = 0.0;
    let mut min_y = 0.0;
    let mut max_x = 1440.0;
    let mut max_y = 960.0;
    if let Some(screen) = screens(&app).into_iter().find(|s| s.primary) {
        min_x = screen.logical.x;
        min_y = screen.logical.y;
        max_x = screen.logical.x + screen.logical.w;
        max_y = screen.logical.y + screen.logical.h;
    }
    let next_pos = |occupied: &mut Vec<(i32, i32)>| -> (i32, i32) {
        let left = (min_x + 80.0) as i32;
        let top = (min_y + 80.0) as i32;
        let right = (max_x - 100.0).max(left as f64) as i32;
        let bottom = (max_y - 120.0).max(top as f64) as i32;
        let mut cur_x = left;
        let mut cur_y = top;
        let mut tries = 0;
        loop {
            let collision = occupied
                .iter()
                .any(|(x, y)| (*x - cur_x).abs() < 50 && (*y - cur_y).abs() < 50);
            if !collision {
                occupied.push((cur_x, cur_y));
                return (cur_x, cur_y);
            }
            cur_y += 115;
            if cur_y > bottom {
                cur_y = top;
                cur_x += 105;
            }
            if cur_x > right {
                // A packed desktop cannot fit another non-overlapping tile. Put
                // it back at the start rather than off the screen; a later tidy
                // (or the user) can separate it.
                cur_x = left;
                cur_y = top;
            }
            tries += 1;
            if tries > 200 {
                return (cur_x, cur_y);
            }
        }
    };

    let mut updated_folders: Vec<(String, Vec<FolderItem>)> = Vec::new();
    let mut new_records: Vec<WidgetRecord> = Vec::new();
    // What the folder holds right now, lowercased: Windows compares paths
    // without case, so a record's stored path has to be matched the same way to
    // decide whether the thing it mirrors is still there.
    let mut on_disk: HashSet<String> = HashSet::new();
    // Only a listing that ran to the end can be read as "this is the folder":
    // a directory we could not open must never look like a directory that is not
    // there, or one permission problem would take every floatie off the desktop.
    let mut listing_complete = false;

    if let Ok(entries) = std::fs::read_dir(&base_path) {
        let mut unreadable = false;
        for entry in entries {
            let Ok(entry) = entry else {
                unreadable = true;
                continue;
            };
            let path = entry.path();
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.starts_with('.')
                || file_name.eq_ignore_ascii_case("desktop.ini")
                || file_name.eq_ignore_ascii_case("thumbs.db")
            {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let path_norm = crate::asset_scope::path_key(&path_str);
            on_disk.insert(path_norm.clone());
            if path.is_dir() {
                // A watcher burst names what changed, so only that folder's
                // items can be different. A full sync (`changed` is None) still
                // reads every folder — that is the sync button, a root change
                // and every recovery pass.
                let known_folder = existing_map
                    .get(&path_norm)
                    .is_some_and(|(_, kind)| kind == "folder");
                if known_folder && changed.is_some_and(|paths| !change_touches(&path, paths)) {
                    dirs_count += 1;
                    continue;
                }
                let Ok(mut items) = try_scan_folder_items(&path) else {
                    if !quiet {
                        log_line(
                            &app,
                            &format!(
                                "sync: {} could not be read; keeping its items",
                                path.display()
                            ),
                        );
                    }
                    continue;
                };
                match existing_map.get(&path_norm) {
                    Some((fid, kind)) if kind == "folder" => {
                        let mut refreshed = true;
                        // The outer code does not hold the store here, so this
                        // read can take the lock on its own.
                        let check = store::with(&app, |s| {
                            let w = s.get(fid)?;
                            let old_items = folder_items(w);
                            carry_icons_by_target(&old_items, &mut items);
                            // an external rename moved every target at once:
                            // the items are the same files under new paths
                            carry_icons_by_name(&old_items, &mut items);
                            // An idle folder must not look changed: the write
                            // below is what the store persist hangs on.
                            Some(old_items != items)
                        });
                        if let Some(was_changed) = check {
                            refreshed = was_changed;
                        }
                        if refreshed {
                            updated_folders.push((fid.clone(), items));
                        }
                    }
                    // already represented by a record of another kind: leave it
                    Some(_) => {}
                    None => {
                        let (px, py) = next_pos(&mut occupied_positions);
                        // Take the number from the store at the moment the record
                        // is made: a second create may have taken one since the
                        // scan began, and a local counter would hand it out twice.
                        let id = store::with(&app, |s| format!("folder-{}", s.next_number()));
                        let data = serde_json::json!({
                            "name": file_name,
                            "path": path_str,
                            "items": items,
                            "pinned": true,
                        });
                        new_records.push(WidgetRecord {
                            id,
                            kind: "folder".to_string(),
                            x: px,
                            y: py,
                            data,
                        });
                    }
                }
                dirs_count += 1;
            } else {
                if !existing_map.contains_key(&path_norm) {
                    let (px, py) = next_pos(&mut occupied_positions);
                    // launchable entries are apps, everything else is a file
                    let kind = kind_for_path(&path, false);
                    let id = store::with(&app, |s| format!("{kind}-{}", s.next_number()));
                    let mut data = serde_json::json!({
                        "name": file_name,
                        "target": path_str,
                        "icon": "",
                    });
                    data["pinned"] = serde_json::Value::Bool(true);
                    new_records.push(WidgetRecord {
                        id,
                        kind: kind.to_string(),
                        x: px,
                        y: py,
                        data,
                    });
                }
                files_count += 1;
            }
        }
        listing_complete = !unreadable;
    }

    // The other half of the mirror: a record for something that is no longer in
    // the folder comes off the desktop. Only records the folder owns are
    // eligible — a floatie pointing outside the root (an app floated from
    // Program Files, a file carried in from elsewhere) is not something this
    // folder's listing can answer for — and only when the listing itself is
    // trustworthy, because a half-read folder must not read as "gone".
    let mut vanished: Vec<String> = Vec::new();
    if !listing_complete {
        log_line(
            &app,
            &format!("synced files root '{}': listing incomplete — keeping every floatie it could not account for", target_root),
        );
    } else {
        vanished = store::with(&app, |s| -> Vec<String> {
            let mut vanished = Vec::new();
            for w in s.iter() {
                let Some(path) = record_path(w) else { continue };
                if !mirrors_root_entry(&target_root, &path) {
                    continue;
                }
                if on_disk.contains(&crate::asset_scope::path_key(&path)) {
                    continue;
                }
                vanished.push(w.id.clone());
            }
            vanished
        });
    }

    // A reconcile that found nothing must not rewrite the store: it is megabytes
    // with every icon inlined, and the watcher calls this on any name change —
    // including ones that turn out to be nothing, or a folder that is simply
    // idle while OneDrive touches its metadata. With all three lists empty
    // nothing here changes the store, so `with` writes nothing.
    let mut added_records: Vec<WidgetRecord> = Vec::new();
    let changed = store::with(&app, |s| {
        let mut changed = false;
        for (fid, items) in &updated_folders {
            if s.edit(fid, |w| set_folder_items(w, items)).is_some() {
                changed = true;
            }
        }
        // Re-check live paths under the store lock so a concurrent drop/create during
        // the directory scan cannot produce duplicate records for the same disk path.
        let mut live_paths: HashSet<String> = s
            .iter()
            .filter_map(record_path)
            .map(|p| crate::asset_scope::path_key(&p))
            .collect();
        for rec in &new_records {
            if let Some(p) = record_path(rec) {
                let key = crate::asset_scope::path_key(&p);
                if !live_paths.insert(key) {
                    continue;
                }
            }
            s.put(rec.clone());
            added_records.push(rec.clone());
            changed = true;
        }
        for id in &vanished {
            if s.get(id).is_some() {
                s.remove(id);
                changed = true;
            }
        }
        changed
    });
    let new_records = added_records;

    for (fid, _) in &updated_folders {
        app.emit("floaty-folder-changed", fid).ok();
    }
    for id in &vanished {
        hide_widget(&app, id);
    }

    if !new_records.is_empty() {
        if app.get_webview_window("desktop-overlay").is_some() {
            for rec in &new_records {
                app.emit("floaty-widget-added", rec).ok();
            }
        } else {
            let app_handle = app.clone();
            let to_spawn = new_records.clone();
            std::thread::spawn(move || {
                for rec in to_spawn {
                    let h = app_handle.clone();
                    let r = rec.clone();
                    let _ = app_handle.run_on_main_thread(move || {
                        let _ = spawn_widget(&h, &r);
                    });
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
            });
        }
    }

    if changed {
        let bg_app = app.clone();
        tauri::async_runtime::spawn(async move {
            upgrade_low_res_icons(&bg_app).await;
        });
        // The settings window lists the same floaties; tell it they moved.
        app.emit("floaty-widgets-changed", ()).ok();
    }

    // A root change can leave records at coordinates no screen covers; the
    // startup pass ran before the async sync, so run it again after new records
    // have been added.
    rehome_stranded(&app, "sync");

    // From here on the folder is followed rather than read once: the watcher
    // re-runs this reconcile whenever it changes. `retarget` no-ops when this is
    // already the watched root, so every sync can call it.
    fs_watch::retarget(Some(target_root.clone()), app.clone());

    // A watcher-driven pass that found nothing is not worth a line; a manual
    // sync always reports, since someone is waiting to read it.
    if !quiet || changed {
        log_line(
            &app,
            &format!(
                "synced files root '{}': {} files, {} dirs ({} new, {} gone, {} folders refreshed) in {}ms",
                target_root,
                files_count,
                dirs_count,
                new_records.len(),
                vanished.len(),
                updated_folders.len(),
                started.elapsed().as_millis()
            ),
        );
    }
    Ok(FilesSyncResult {
        files: files_count,
        dirs: dirs_count,
        total: files_count + dirs_count,
        changed,
    })
}

/// The path a record mirrors, when its kind stands for something on disk.
pub(crate) fn record_path(rec: &WidgetRecord) -> Option<String> {
    let key = plugins::path_key(&rec.kind)?;
    rec.data
        .get(key.as_str())
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Whether a record mirrors one of the *root's own entries* — a file or folder
/// the scan would list.
///
/// Deliberately not "anywhere under the root": the reconcile only lists the
/// root's top level, so a floatie pointing at something deeper (a file ungrouped
/// out of a folder that lives inside the root) is not something that listing can
/// account for, and reading its absence as "gone" would take it off the desktop.
/// Windows compares paths without case, and a stored path can disagree with the
/// root about it (a shortcut written by Explorer, a root typed by hand), so the
/// comparison folds case.
pub(crate) fn mirrors_root_entry(root: &str, path: &str) -> bool {
    let root = crate::asset_scope::path_key(root);
    if root.is_empty() {
        return false;
    }
    let path = crate::asset_scope::path_key(path);
    match path.rfind('\\') {
        Some(cut) => path[..cut] == root,
        None => false,
    }
}

/// Move floaties with their files.
///
/// An external rename arrives as a pair, and applying it here — rather than
/// letting the reconcile drop the old record and add a new one — is what keeps
/// the tile where the user put it, with its icon: the desktop follows the file
/// instead of shuffling around it.
pub(crate) fn apply_root_renames(app: &AppHandle, renames: &[(String, String)]) -> usize {
    if renames.is_empty() {
        return 0;
    }
    let moved = store::with(app, |s| {
        let mut moved: Vec<WidgetRecord> = Vec::new();
        for (old, new) in renames {
            let from = crate::asset_scope::path_key(old);
            let hit = s
                .iter()
                .find(|w| record_path(w).is_some_and(|p| crate::asset_scope::path_key(&p) == from))
                .map(|w| (w.id.clone(), plugins::path_key(&w.kind).unwrap_or_default()));
            let Some((id, key)) = hit else { continue };
            let label = std::path::Path::new(new)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let Some(moved_rec) = s.edit(&id, |w| {
                if let Some(obj) = w.data.as_object_mut() {
                    obj.insert(key, serde_json::Value::String(new.clone()));
                    // the label follows the file it points at
                    if !label.is_empty() && obj.contains_key("name") {
                        obj.insert("name".to_string(), serde_json::Value::String(label));
                    }
                }
                w.clone()
            }) else {
                continue;
            };
            moved.push(moved_rec);
        }
        moved
    });
    if moved.is_empty() {
        return 0;
    }
    for rec in &moved {
        // the event `floaty_rename` sends: the overlay remounts that slot
        app.emit("floaty-widget-updated", rec).ok();
    }
    log_line(
        app,
        &format!("watch: {} floatie(s) followed a rename", moved.len()),
    );
    moved.len()
}

/// The pointed root changed on disk: bring the desktop back in step.
///
/// Runs on the watcher thread, so it does the cheap thing and lets the reconcile
/// decide what actually changed: move the floaties whose files were renamed,
/// then re-run the mirror. `changed` is the burst's relative names when they can
/// be trusted; the reconcile then only reads the folders they name.
pub(crate) fn root_changed(
    app: &AppHandle,
    renames: &[(String, String)],
    changed: Option<&[String]>,
) {
    apply_root_renames(app, renames);
    // The reconcile reports for itself when it moved something, and
    // `apply_root_renames` reports the renames; what needs saying here is only
    // when the mirror could not run at all (a root gone read-only, a drive out).
    if let Err(err) = sync_root(None, app.clone(), true, changed) {
        log_line(app, &format!("watch: mirror failed: {err}"));
    }
}

#[cfg(all(test, windows))]
mod phase1_tests {
    use super::*;

    #[test]
    fn create_lnk_handles_curly_quotes_without_shell_injection() {
        let dir = tempfile::Builder::new()
            .prefix("floaty-lnk-test-")
            .tempdir()
            .unwrap();
        let target = dir.path().join("Bob\u{2019}s Notes; calc.txt");
        std::fs::write(&target, b"hello").unwrap();
        let lnk = dir.path().join("Bob\u{2019}s Notes.lnk");
        create_lnk(&lnk, &target).unwrap();
        assert!(lnk.is_file());
    }
}
