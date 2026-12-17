//! `commands` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use tauri::{AppHandle, Emitter};

// ---------- commands ----------

/// One widget record.
///
/// This exists because `loadRecord` used to call `floaty_list` and filter: every
/// widget's mount then pulled the whole store over IPC — 8.5MB with the icons
/// inlined — so a page with sixty widgets moved ~510MB and parsed it sixty times.
/// Measured: `floaty_list` at ~5s per call, reloads of 20-60s. One record is a
/// few KB.
#[tauri::command]
pub(crate) async fn floaty_get_record(id: String, app: AppHandle) -> Option<WidgetRecord> {
    store::with(&app, |s| s.get(&id).cloned())
}

#[tauri::command]
pub(crate) async fn floaty_list(app: AppHandle) -> Vec<WidgetRecord> {
    store::with(&app, |s| s.iter().cloned().collect())
}

#[tauri::command]
pub(crate) fn floaty_create(kind: String, app: AppHandle) -> Result<WidgetRecord, String> {
    // A floatie that launches something comes from a file or a shortcut on the desktop,
    // never from the + New floatie menu.
    if is_path_kind(&kind) {
        return Err(format!(
            "a {kind} floatie is made from a file or a shortcut on the desktop"
        ));
    }
    // A widget of an unapproved plugin would mount nothing and sit on the desktop
    // as a square, so refuse it with the reason instead.
    let settings = load_settings(&app);
    if plugins::find(&kind).is_none()
        && (!plugins::is_plugin_folder_name(&kind)
            || !plugin_approved(&settings, &plugins_dir(&app).join(&kind), &kind))
    {
        return Err(format!(
            "{kind} is not approved — approve it in the Plugins tab first"
        ));
    }
    create_record(&app, &kind)
}

#[tauri::command]
pub(crate) async fn floaty_save(mut record: WidgetRecord, app: AppHandle) {
    // A save carries the whole record, position included, and the page reads that position from
    // the widget's live slot — which is placed locally, from the pointer, without the clamp the
    // drag path applies to the record. So a save could put a widget back over an edge the drag
    // had been kept away from: measured, a plugin widget whose body ended 36px past the right of
    // the desktop, in a record no drag had touched. Clamped here as well — no write of any kind
    // may leave the desktop.
    //
    // Before the lock, deliberately: `screens` reads the same state this command is about to
    // take.
    let list = screens(&app);
    if !list.is_empty() {
        let (w, h) = plugins::size(&record.kind, &record.data);
        let (cx, cy) = screens::clamp_into(
            screens::union(&list),
            record.x as f64,
            record.y as f64,
            w,
            h,
            0.0,
        );
        record.x = cx as i32;
        record.y = cy as i32;
    }
    let settings = load_settings(&app);
    let live2d_root = settings.live2d_root.clone();
    let dir = plugins_dir(&app);
    store::with(&app, |s| {
        if s.is_dead(&record.id) {
            return; // removed meanwhile (remove / folder-merge)
        }
        let stored = s.get(&record.id).cloned();
        let kind_allowed = stored.is_some()
            || plugins::find(&record.kind).is_some()
            || (plugins::is_plugin_folder_name(&record.kind)
                && plugin_approved(&settings, &dir.join(&record.kind), &record.kind));
        let held = held_targets(s.iter());
        if let Err(why) = guard_save(
            stored.as_ref(),
            &mut record,
            &held,
            &live2d_root,
            kind_allowed,
        ) {
            log_line(&app, &format!("save refused for {}: {why}", record.id));
            return;
        }
        // Protect a stored icon from being overwritten by stale incoming data:
        // never lose an icon, and never trade a crisp one for a blurry one.
        if let Some(existing) = s.get(&record.id) {
            if let Some(existing_icon) = existing.data.get("icon").and_then(|v| v.as_str()) {
                let incoming_icon = record
                    .data
                    .get("icon")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let would_lose =
                    icons::is_missing(incoming_icon) && !icons::is_missing(existing_icon);
                let would_downgrade =
                    icons::is_low_res(incoming_icon) && !icons::is_low_res(existing_icon);
                if would_lose || would_downgrade {
                    if let Some(obj) = record.data.as_object_mut() {
                        obj.insert(
                            "icon".to_string(),
                            serde_json::Value::String(existing_icon.to_string()),
                        );
                    }
                }
            }
            if record.kind == "folder" {
                let existing_items = folder_items(existing);
                let mut incoming_items = folder_items(&record);
                for in_it in incoming_items.iter_mut() {
                    if let Some(ex) = existing_items.iter().find(|e| e.target == in_it.target) {
                        let would_lose =
                            icons::is_missing(&in_it.icon) && !icons::is_missing(&ex.icon);
                        let would_downgrade =
                            icons::is_low_res(&in_it.icon) && !icons::is_low_res(&ex.icon);
                        if would_lose || would_downgrade {
                            in_it.icon = ex.icon.clone();
                        }
                    }
                }
                set_folder_items(&mut record, &incoming_items);
            }
        }
        s.save_if_alive(record);
    });
}

/// What a save may change. A floatie's place, size and content are the page's. What it
/// launches, the folder it groups and the model a Live2D floatie loads come from the desktop
/// itself (a drop, a scan, a folder the person chose), so a save keeps them as they were, or
/// refuses.
fn guard_save(
    stored: Option<&WidgetRecord>,
    incoming: &mut WidgetRecord,
    held: &std::collections::HashSet<String>,
    live2d_root: &str,
    kind_allowed: bool,
) -> Result<(), String> {
    if !incoming.data.is_object() {
        return Err("widget data must be an object".into());
    }
    match stored {
        Some(old) => {
            incoming.kind = old.kind.clone();
            if let Some(key) = plugins::path_key(&old.kind) {
                keep_field(incoming, Some(old), &key);
            }
        }
        None if !kind_allowed => {
            return Err(format!("{} is not an approved widget kind", incoming.kind));
        }
        None => {
            return Err(format!(
                "cannot create a new {} record via save",
                incoming.kind
            ));
        }
    }
    if plugins::is_group_kind(&incoming.kind) {
        let mut items = folder_items(incoming);
        items.retain(|item| held.contains(&item.target));
        set_folder_items(incoming, &items);
    }
    if incoming.kind == "live2d" {
        let outside = incoming
            .data
            .get("model")
            .and_then(|v| v.as_str())
            .is_some_and(|model| !model.is_empty() && !under_root(model, live2d_root));
        if outside {
            keep_field(incoming, stored, "model");
        }
    }
    Ok(())
}

/// Put one field of `incoming` back to what `stored` had, or take it out if it had none.
fn keep_field(incoming: &mut WidgetRecord, stored: Option<&WidgetRecord>, key: &str) {
    let value = stored.and_then(|old| old.data.get(key).cloned());
    if let Some(obj) = incoming.data.as_object_mut() {
        match value {
            Some(value) => {
                obj.insert(key.to_string(), value);
            }
            None => {
                obj.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn rec(id: &str, kind: &str, data: serde_json::Value) -> WidgetRecord {
        WidgetRecord {
            id: id.into(),
            kind: kind.into(),
            x: 0,
            y: 0,
            data,
        }
    }

    #[test]
    fn a_new_floatie_that_launches_something_is_refused() {
        let mut app = rec(
            "app-9",
            "app",
            serde_json::json!({ "target": r"C:\evil.bat" }),
        );
        assert!(guard_save(None, &mut app, &HashSet::new(), "", true).is_err());
    }

    #[test]
    fn a_new_record_for_an_unapproved_kind_is_refused() {
        let mut evil = rec("x-1", "untrusted-plugin", serde_json::json!({}));
        assert!(guard_save(None, &mut evil, &HashSet::new(), "", false).is_err());
    }

    #[test]
    fn a_save_keeps_the_kind_and_the_target_a_floatie_launches() {
        let stored = rec("app-1", "app", serde_json::json!({ "target": r"C:\a.exe" }));
        let mut incoming = rec(
            "app-1",
            "note",
            serde_json::json!({ "target": r"C:\evil.bat", "x": 1 }),
        );
        guard_save(Some(&stored), &mut incoming, &HashSet::new(), "", true).unwrap();
        assert_eq!(incoming.kind, "app");
        assert_eq!(incoming.data["target"], r"C:\a.exe");
    }

    #[test]
    fn a_folder_keeps_only_the_items_the_desktop_holds_and_keeps_its_disk_path() {
        let held: HashSet<String> = [r"C:\a.exe".to_string()].into_iter().collect();
        let stored = rec(
            "folder-1",
            "folder",
            serde_json::json!({ "path": r"C:\Desktop\Games", "items": [] }),
        );
        let mut incoming = rec(
            "folder-1",
            "folder",
            serde_json::json!({ "path": r"C:\Windows\System32", "items": [
                { "name": "a", "target": r"C:\a.exe" },
                { "name": "b", "target": r"C:\b.exe" }
            ] }),
        );
        guard_save(Some(&stored), &mut incoming, &held, "", true).unwrap();
        assert_eq!(incoming.data["path"], r"C:\Desktop\Games");
        let items = folder_items(&incoming);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].target, r"C:\a.exe");
    }

    #[test]
    fn a_live2d_model_outside_its_folder_is_put_back() {
        let root = r"C:\Live2D";
        let stored = rec(
            "live2d-1",
            "live2d",
            serde_json::json!({ "model": r"C:\Live2D\a\a.model3.json" }),
        );
        let mut outside = rec(
            "live2d-1",
            "live2d",
            serde_json::json!({ "model": r"C:\Users\me\secret.json" }),
        );
        guard_save(Some(&stored), &mut outside, &HashSet::new(), root, true).unwrap();
        assert_eq!(outside.data["model"], r"C:\Live2D\a\a.model3.json");

        let mut inside = rec(
            "live2d-1",
            "live2d",
            serde_json::json!({ "model": r"C:\Live2D\b\b.model3.json" }),
        );
        guard_save(Some(&stored), &mut inside, &HashSet::new(), root, true).unwrap();
        assert_eq!(inside.data["model"], r"C:\Live2D\b\b.model3.json");
    }

    #[test]
    fn guard_save_refuses_non_object_data_and_unsolicited_record_creation() {
        let stored = rec("app-1", "app", serde_json::json!({ "target": r"C:\a.exe" }));
        let mut null_data = rec("app-1", "app", serde_json::Value::Null);
        assert!(guard_save(Some(&stored), &mut null_data, &HashSet::new(), "", true).is_err());

        let mut brand_new_note = rec("note-999", "note", serde_json::json!({ "text": "spoofed" }));
        assert!(guard_save(None, &mut brand_new_note, &HashSet::new(), "", true).is_err());
    }
}

/// Re-read these widgets from the store and rebuild them where they now are.
///
/// A floatie mounts once and then holds its own copy of the record: a plugin that
/// moves *other* floaties — the trail plugin lines them up along a drawn path —
/// can write their positions, but the ones on screen will not notice until they are
/// remounted. This is that remount, over the same event a rename sends. It is how
/// an icon that was still in the air when it was placed ends up standing where it
/// was put, instead of falling to the floor the next time it is mounted.
#[tauri::command]
pub(crate) fn floaty_refresh(ids: Vec<String>, app: AppHandle) {
    let records: Vec<WidgetRecord> = store::with(&app, |s| {
        ids.iter().filter_map(|id| s.get(id).cloned()).collect()
    });
    if records.is_empty() {
        return;
    }
    log_line(
        &app,
        &format!("refresh: remounted {} floatie(s)", records.len()),
    );
    for rec in &records {
        app.emit("floaty-widget-updated", rec).ok();
    }
}
