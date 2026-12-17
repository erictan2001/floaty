//! `desktop_actions` — a drop, a paste and a shortcut from outside the app.
//!
//! Files arriving from Explorer, the clipboard, the cut list, and the global keys
//! that act on them without the no-activate desktop ever taking focus.
//!
//! Moved out of `settings_sync.rs` verbatim.

use crate::*;
use tauri::{AppHandle, Emitter};

// ---------------------------------------------------------------------------------------
// Files arriving from outside: a drop from Explorer, or a paste.
// ---------------------------------------------------------------------------------------

/// The folder floatie under a point in record space, if any — the same 12px inflation
/// `floaty_dropped` uses, because a drop and the merge preview must agree.
pub(crate) fn folder_under(
    app: &AppHandle,
    x: f64,
    y: f64,
) -> Option<(String, std::path::PathBuf)> {
    store::with(app, |s| {
        let mut hit: Option<(String, std::path::PathBuf)> = None;
        for rec in s.iter() {
            if rec.kind != "folder" {
                continue;
            }
            let (w, h) = plugins::size(&rec.kind, &rec.data);
            let tile = exchange::Hit {
                x: rec.x as f64,
                y: rec.y as f64,
                w,
                h,
            };
            if !exchange::hits(&tile, x, y) {
                continue;
            }
            let Some(path) = record_path(rec) else {
                continue;
            };
            let dir = std::path::PathBuf::from(path);
            if dir.is_dir() {
                // serde keeps the map sorted, so two overlapping folders resolve the same way
                // here as they do in the drop rule
                hit = Some((rec.id.clone(), dir));
                break;
            }
        }
        hit
    })
}

/// How long the paths of a drop stay good for `floaty_drop_paths`. A drop is the person's act,
/// and the page has a moment to act on it; a path it names later is not one.
const DROP_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

/// The most drops remembered at once; the oldest is forgotten first.
const DROP_MEMORY: usize = 256;

/// The paths the person dropped or pasted, and when.
static DROPS: std::sync::Mutex<Vec<(std::time::Instant, std::path::PathBuf)>> =
    std::sync::Mutex::new(Vec::new());

/// Remember the paths of a drop (or a paste) the person just made.
pub(crate) fn remember_drop(paths: &[std::path::PathBuf]) {
    let now = std::time::Instant::now();
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    drops.retain(|(at, _)| now.duration_since(*at) < DROP_WINDOW);
    drops.extend(paths.iter().map(|p| (now, p.clone())));
    let excess = drops.len().saturating_sub(DROP_MEMORY);
    drops.drain(..excess);
}

/// The paths in `asked` that a recent drop named, spelled as the drop spelled them.
/// Consumes each matched entry so a drop cannot be replayed after it is handled.
fn taken_from_drop(asked: &[String]) -> Vec<String> {
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    take_matching_drops(&mut drops, std::time::Instant::now(), asked)
}

/// The rule behind `taken_from_drop`, with the clock and the memory handed in.
fn take_matching_drops(
    drops: &mut Vec<(std::time::Instant, std::path::PathBuf)>,
    now: std::time::Instant,
    asked: &[String],
) -> Vec<String> {
    drops.retain(|(at, _)| now.duration_since(*at) < DROP_WINDOW);
    let mut taken = Vec::new();
    for wanted in asked {
        let wanted_key = path_key(wanted);
        if let Some(pos) = drops
            .iter()
            .position(|(_, p)| path_key(&p.to_string_lossy()) == wanted_key)
        {
            let (_, path) = drops.remove(pos);
            taken.push(path.to_string_lossy().into_owned());
        }
    }
    taken
}

#[cfg(test)]
mod drop_memory_tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[test]
    fn only_a_recent_drop_can_be_taken_and_it_is_taken_as_dropped() {
        let now = Instant::now();
        let mut drops = vec![
            (
                now - Duration::from_secs(60),
                PathBuf::from(r"C:\Users\me\secret.txt"),
            ),
            (now, PathBuf::from(r"C:\Users\me\Desktop\Note.txt")),
        ];
        let asked = vec![
            r"c:/users/ME/desktop/note.txt".to_string(),
            r"C:\Users\me\secret.txt".to_string(),
            r"C:\Windows\System32\calc.exe".to_string(),
        ];
        assert_eq!(
            take_matching_drops(&mut drops, now, &asked),
            vec![r"C:\Users\me\Desktop\Note.txt".to_string()]
        );
        assert!(
            take_matching_drops(&mut drops, now, &asked).is_empty(),
            "a consumed drop cannot be replayed"
        );
    }
}

/// Files dropped onto the desktop from outside floaty — Explorer, another app, or a paste.
///
/// Where they land is where they were dropped: on a folder floatie means *into* that
/// folder, anywhere else means into the folder the desktop is showing. The same volume
/// moves and another volume copies, and a program from Program Files becomes a shortcut
/// rather than leaving its install directory — `place_item_in_dir` already decides all of
/// that for the two-floatie merge, so it decides it here too.
///
/// A path that is *already* on the desktop is not copied anywhere: it moves to where it
/// was dropped, which is what a cut-and-paste of your own file should do.
#[tauri::command]
pub(crate) fn floaty_drop_paths(
    paths: Vec<String>,
    x: i32,
    y: i32,
    app: AppHandle,
) -> Result<String, String> {
    drop_paths_inner(paths, x, y, app, false)
}

fn drop_paths_inner(
    paths: Vec<String>,
    x: i32,
    y: i32,
    app: AppHandle,
    force_copy: bool,
) -> Result<String, String> {
    let root = files_root_dir(&app).ok_or("no folder is being watched")?;
    // Only what the person dropped or pasted counts: a path the page merely names does not.
    let dropped = taken_from_drop(&paths);
    if dropped.is_empty() {
        return Err("nothing was dropped or pasted onto the desktop".into());
    }
    let incoming: Vec<std::path::PathBuf> = dropped
        .iter()
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists())
        .collect();
    if incoming.is_empty() {
        return Err("nothing that still exists was dropped".into());
    }
    let root_str = root.to_string_lossy().into_owned();
    let folder_hit = folder_under(&app, x as f64, y as f64)
        .filter(|(_, dir)| is_under_root(&root_str, &dir.to_string_lossy()));
    let dest_dir = folder_hit
        .as_ref()
        .map(|(_, dir)| dir.clone())
        .unwrap_or_else(|| root.clone());
    let into_a_folder = dest_dir != root;
    let folder_ids: Vec<&str> = folder_hit
        .as_ref()
        .map(|(id, _)| id.as_str())
        .filter(|id| !id.is_empty())
        .into_iter()
        .collect();
    let token = checkpoint_token(&app, if force_copy { "paste" } else { "drop" }, &folder_ids);
    let existing_before: std::collections::HashSet<String> = if !into_a_folder {
        store::with(&app, |s| s.iter().map(|r| r.id.clone()).collect())
    } else {
        std::collections::HashSet::new()
    };
    let mut landed: Vec<String> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for path in &incoming {
        let path_text = path.to_string_lossy();
        let inside = is_under_root(&root_str, &path_text);
        if inside && !into_a_folder {
            // already here: this drop is a move, not an import
            landed.push(path.to_string_lossy().into_owned());
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Clipboard paste (`Ctrl+C` -> `Ctrl+Alt+V`) copies external files rather than
        // cutting them out of their source folder; drag-and-drop uses Explorer's rule.
        let how = if force_copy && !inside && !exchange::is_program_dir(path) {
            exchange::Arrival::Copy
        } else {
            exchange::arrival(path, inside, &dest_dir)
        };
        match how {
            exchange::Arrival::Move | exchange::Arrival::Copy => {
                let copying = how == exchange::Arrival::Copy;
                // one name in one place: a collision is numbered (2), (3) … whichever way it
                // arrives, and a folder across volumes is not copied here (a recursive copy is
                // not a drop's job) — the failure is reported instead of a half-copied directory
                let result: Result<std::path::PathBuf, String> = if copying {
                    if path.is_dir() {
                        Err("a folder on another drive is left where it is".into())
                    } else {
                        match placement::free_name(&dest_dir, &name) {
                            Ok(dest) => std::fs::copy(path, &dest)
                                .map(|_| dest)
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e),
                        }
                    }
                } else {
                    placement::place_into(path, &dest_dir, None)
                };
                match result {
                    Ok(dest) => {
                        let dest_str = dest.to_string_lossy().into_owned();
                        if copying {
                            undo::add_disk_for(token, undo::DiskOp::discard(&dest_str));
                        } else {
                            undo::add_disk_for(
                                token,
                                undo::DiskOp::moved(&path.to_string_lossy(), &dest_str),
                            );
                        }
                        log_line(
                            &app,
                            &format!(
                                "{}: {} -> {}",
                                if copying {
                                    "copied onto the desktop"
                                } else {
                                    "moved onto the desktop"
                                },
                                path.display(),
                                dest.display()
                            ),
                        );
                        landed.push(dest_str);
                    }
                    Err(why) => refused.push(format!("{}: {why}", path.display())),
                }
            }
            exchange::Arrival::Shortcut => {
                let item = FolderItem {
                    name,
                    target: path.to_string_lossy().into_owned(),
                    icon: String::new(),
                    is_dir: path.is_dir(),
                };
                match place_item_in_dir(&dest_dir, &item, Some(&root)) {
                    Ok((placed, log)) => {
                        if !path.exists() {
                            undo::add_disk_for(
                                token,
                                undo::DiskOp::moved(&path.to_string_lossy(), &placed.target),
                            );
                        } else if placed.target != path.to_string_lossy().as_ref() {
                            undo::add_disk_for(token, undo::DiskOp::discard(&placed.target));
                        }
                        log_line(&app, &log);
                        landed.push(placed.target);
                    }
                    Err(why) => refused.push(why),
                }
            }
        }
    }
    if landed.is_empty() {
        return Err(refused.join("; "));
    }
    // The watcher's own pass: whatever arrived gets a record, the same way a file dropped
    // into the root from Explorer always has.
    let _ = sync_root(None, app.clone(), true, None);
    if !into_a_folder {
        let created_ids: Vec<String> = store::with(&app, |s| {
            s.iter()
                .filter(|r| !existing_before.contains(&r.id))
                .map(|r| r.id.clone())
                .collect()
        });
        for cid in created_ids {
            undo::add_created_for(token, &cid);
        }
    }
    // ...and then the records are placed where the pointer was, cascading so that five
    // files dropped together are not five floaties under one another.
    let placed = place_arrived(&app, &landed, x, y);
    let what = if into_a_folder {
        format!("into {}", dest_dir.display())
    } else {
        "onto the desktop".to_string()
    };
    let mut report = format!("{} item(s) {what}", landed.len());
    if placed > 0 {
        report.push_str(&format!(", {placed} placed at the drop"));
    }
    if !refused.is_empty() {
        report.push_str(&format!(" — refused: {}", refused.join("; ")));
    }
    Ok(report)
}

/// Put the records for these paths where the drop happened, spread out, and tell the
/// pages. Returns how many were placed.
pub(crate) fn place_arrived(app: &AppHandle, landed: &[String], x: i32, y: i32) -> usize {
    let list = screens(app);
    let mut placed = 0usize;
    let mut moved: Vec<WidgetRecord> = Vec::new();
    store::with(app, |s| {
        for (index, target) in landed.iter().enumerate() {
            // A record keeps its disk path under `plugins::path_key(kind)`.
            let Some(id) = s
                .iter()
                .find(|r| record_path(r).is_some_and(|p| p.eq_ignore_ascii_case(target)))
                .map(|r| r.id.clone())
            else {
                continue;
            };
            let step = index as i32 * 26;
            let (mut nx, mut ny) = (x + step, y + step);
            // a drop near an edge must not push the floatie off the screen
            let (w, h) = s
                .get(&id)
                .map(|r| plugins::size(&r.kind, &r.data))
                .unwrap_or((92.0, 112.0));
            if let Some(screen) = screens::screen_of(&list, nx as f64, ny as f64) {
                let area = &list[screen].logical;
                // clamp, with the upper bound never below the lower: a floatie wider than
                // the screen would otherwise panic here rather than sit at its corner
                let max_x = (area.x + area.w - w).max(area.x);
                let max_y = (area.y + area.h - h).max(area.y);
                nx = (nx as f64).clamp(area.x, max_x) as i32;
                ny = (ny as f64).clamp(area.y, max_y) as i32;
            }
            if s.edit(&id, |rec| {
                rec.x = nx;
                rec.y = ny;
                moved.push(rec.clone());
            })
            .is_some()
            {
                placed += 1;
            }
        }
    });
    for rec in moved {
        let _ = app.emit("floaty-widget-updated", rec);
    }
    placed
}

/// Paste onto the desktop from the Windows clipboard (internal hotkey path only).
pub(crate) fn clipboard_paste_at(x: i32, y: i32, app: AppHandle) -> Result<String, String> {
    let mut paths: Vec<std::path::PathBuf> = exchange::clipboard_files();
    let from = if paths.is_empty() {
        match exchange::clipboard_text() {
            Some(text) => {
                paths = exchange::paths_from_text(&text);
                "text"
            }
            None => "",
        }
    } else {
        "files"
    };
    if paths.is_empty() {
        return Err("the clipboard has no files (or a path) on it".into());
    }
    // The clipboard is the person's own: pasting is what they asked for, so its files count.
    remember_drop(&paths);
    let report = drop_paths_inner(
        paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        x,
        y,
        app.clone(),
        true,
    )?;
    log_line(&app, &format!("paste: {report} (clipboard held {from})"));
    Ok(report)
}

/// The key that pastes the clipboard onto the desktop, under the pointer.
///
/// Global rather than a page shortcut for the same reason the launcher has one: the
/// desktop window is deliberately no-activate, so it can never receive a keystroke.
pub(crate) const PASTE_ACCELERATOR: &str = "Ctrl+Alt+V";

/// The key that undoes the last change from anywhere.
///
/// Not a bare Ctrl+Z, and that is a trade worth naming: a *global* Ctrl+Z would take undo
/// away from every other application on the machine, which is not a price a desktop
/// decoration gets to charge. The desktop window is no-activate by design — it must never
/// take focus from what you are doing — so it cannot see a keystroke of its own; the
/// page's own Ctrl+Z handler only ever fires if focus lands there anyway. Hence a modified
/// global key, beside the launcher's and the paste key's.
pub(crate) const UNDO_ACCELERATOR: &str = "Ctrl+Alt+Z";

/// The key that replays an undone change. Same reasoning as the undo key, same modifier
/// family: a global shortcut has to be one no other application expects to keep.
pub(crate) const REDO_ACCELERATOR: &str = "Ctrl+Alt+Shift+Z";

/// Undo the last change, driven by the shortcut rather than a page.
pub(crate) fn undo_from_shortcut(app: &AppHandle) {
    match tauri::async_runtime::block_on(floaty_undo(app.clone())) {
        Ok(report) => log_line(
            app,
            &format!(
                "undo: '{}' ({} left to undo)",
                report.label, report.remaining
            ),
        ),
        Err(why) => log_line(app, &format!("undo: {why}")),
    }
}

/// Redo the last undone change, driven by the shortcut rather than a page.
pub(crate) fn redo_from_shortcut(app: &AppHandle) {
    match tauri::async_runtime::block_on(floaty_redo(app.clone())) {
        Ok(report) => log_line(
            app,
            &format!(
                "redo: '{}' ({} left to redo)",
                report.label, report.remaining
            ),
        ),
        Err(why) => log_line(app, &format!("redo: {why}")),
    }
}

/// Paste the clipboard onto the desktop where the pointer is.
pub(crate) fn paste_at_cursor(app: &AppHandle) -> Result<String, String> {
    let (px, py) = cursor_physical(app).ok_or("the pointer's place could not be read")?;
    // The numbers go in the message: this is the one place a scaled cursor reading turns
    // into a place on a screen, and when it goes wrong that is the only thing worth seeing.
    let (x, y) = virtual_at_physical(app, px, py)
        .ok_or_else(|| format!("no screen to paste onto (the pointer reads as {px},{py})"))?;
    clipboard_paste_at(x.round() as i32, y.round() as i32, app.clone())
}

/// Where the pointer is, in physical px.
///
/// `cursor_position()` answers in the *primary monitor's* logical units — measured on a
/// 2x/1.5x pair, a pointer physically at 4000,667 came back as 2000,333 — and everything
/// else here (window rects, monitor rects, record positions) is physical. Scaling it back
/// up is what makes a hotkey paste land under the pointer on either screen.
pub(crate) fn cursor_physical(app: &AppHandle) -> Option<(f64, f64)> {
    let cursor = app.cursor_position().ok()?;
    let list = screens(app);
    let on_a_screen = |x: f64, y: f64| {
        list.iter().any(|s| {
            x >= s.physical.x
                && x < s.physical.x + s.physical.w
                && y >= s.physical.y
                && y < s.physical.y + s.physical.h
        })
    };
    // `cursor_position()` has been measured in two spaces on this machine: physical, and
    // the *primary monitor's* logical units (a pointer physically at 4000,667 read as
    // 2000,333 when the reading came through a virtualised path). Rather than assume
    // which one this is, take the reading that actually lands on a screen — with two
    // monitors at different scales the arrangement decides, and either answer is right.
    if on_a_screen(cursor.x, cursor.y) {
        return Some((cursor.x, cursor.y));
    }
    let primary = list.iter().find(|s| s.primary)?;
    Some((cursor.x * primary.scale, cursor.y * primary.scale))
}

/// The record-space place a physical point is, for a hotkey with no page behind it.
pub(crate) fn virtual_at_physical(app: &AppHandle, px: f64, py: f64) -> Option<(f64, f64)> {
    let list = screens(app);
    let index = list
        .iter()
        .position(|s| {
            px >= s.physical.x
                && px < s.physical.x + s.physical.w
                && py >= s.physical.y
                && py < s.physical.y + s.physical.h
        })
        // A pointer the platform will not place (a scaled reading, a cursor parked off the
        // arrangement) still has to paste *somewhere*: the screen it is nearest to in y,
        // which is where a person would look for it.
        .or_else(|| {
            list.iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let da = (py - (a.physical.y + a.physical.h / 2.0)).abs();
                    let db = (py - (b.physical.y + b.physical.h / 2.0)).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i)
        })?;
    let screen = &list[index];
    Some((
        screen.logical.x + (px - screen.physical.x) / screen.scale,
        screen.logical.y + (py - screen.physical.y) / screen.scale,
    ))
}
