//! Desktop scenes: named snapshots of floatie presentation, persistence, and application.
//!
//! A scene captures the presentation of live floaties (position, size, on_top layer,
//! and placement/motion flags). Applying a scene updates matching live records, clamps
//! them to the active display bounds, creates an undo checkpoint when layout changes,
//! and reconciles the top overlay layer.

use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Presentation summary of a saved scene.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneSummary {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub updated_at: u64,
}

/// Result report from applying a scene.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneApplyReport {
    pub id: String,
    pub name: String,
    pub applied: usize,
    pub missing: usize,
}

/// The presentation of one floatie in a saved scene.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneItem {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_top: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arranged: bool,
}

/// One named scene in durable storage.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneEntry {
    pub id: String,
    pub name: String,
    pub updated_at: u64,
    pub items: Vec<SceneItem>,
}

impl SceneEntry {
    pub fn summary(&self) -> SceneSummary {
        SceneSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            count: self.items.len(),
            updated_at: self.updated_at,
        }
    }
}

/// The versioned JSON document stored in `floaty-scenes.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneDocument {
    pub version: u32,
    pub next: u64,
    pub scenes: Vec<SceneEntry>,
}

impl Default for SceneDocument {
    fn default() -> Self {
        Self {
            version: 1,
            next: 1,
            scenes: Vec::new(),
        }
    }
}

/// Whole Unix seconds since the epoch.
pub fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Validate a scene name: trimmed, 1..=80 characters, unique case-insensitively.
pub fn validate_scene_name(
    name: &str,
    scenes: &[SceneEntry],
    updating_id: Option<&str>,
) -> Result<String, String> {
    let trimmed = name.trim();
    let char_count = trimmed.chars().count();
    if !(1..=80).contains(&char_count) {
        return Err("scene name must be between 1 and 80 characters".to_string());
    }

    for scene in scenes {
        if let Some(uid) = updating_id {
            if scene.id == uid {
                continue;
            }
        }
        if scene.name.trim().eq_ignore_ascii_case(trimmed) {
            return Err(format!("a scene named '{trimmed}' already exists"));
        }
    }

    Ok(trimmed.to_string())
}

/// Capture only presentation fields from live records:
/// id, x, y, optional w/h, on_top, pinned, arranged.
/// Never captures kind, content, targets, paths, icons, folder items, or plugin-specific fields.
pub fn capture_snapshot<'a>(records: impl IntoIterator<Item = &'a WidgetRecord>) -> Vec<SceneItem> {
    let mut items: Vec<SceneItem> = records
        .into_iter()
        .map(|rec| {
            let w = rec.data.get("w").and_then(|v| v.as_f64());
            let h = rec.data.get("h").and_then(|v| v.as_f64());
            let on_top = rec
                .data
                .get("on_top")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let pinned = rec
                .data
                .get("pinned")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let arranged = rec
                .data
                .get("arranged")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            SceneItem {
                id: rec.id.clone(),
                x: rec.x,
                y: rec.y,
                w,
                h,
                on_top,
                pinned,
                arranged,
            }
        })
        .collect();

    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

/// Planned changes for applying a scene.
#[derive(Debug, Clone)]
pub struct SceneApplyPlan {
    pub applied: usize,
    pub missing: usize,
    pub changes: Vec<WidgetRecord>,
}

/// Apply one captured size field. `None` means the scene captured no size, which
/// is not an instruction to remove the live one — the user may have sized the
/// floatie after the scene was saved.
fn apply_size_field(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: Option<f64>,
) {
    let Some(value) = value else {
        return;
    };
    if obj.get(key).and_then(|v| v.as_f64()) == Some(value) {
        return;
    }
    let number = if value.fract() == 0.0 && value >= i64::MIN as f64 && value <= i64::MAX as f64 {
        serde_json::Number::from(value as i64)
    } else if let Some(n) = serde_json::Number::from_f64(value) {
        n
    } else {
        return;
    };
    obj.insert(key.to_string(), serde_json::Value::Number(number));
}

/// Pure logic to plan a scene apply against current live records.
///
/// Updates only matching ids that still exist; skips missing ones without resurrecting.
/// Preserves all unrelated fields in data and the record's kind.
/// Clamps positions into screen bounds after applying size.
/// Detects exact no-ops when existing records already match the target layout.
pub fn plan_scene_apply(
    scene: &SceneEntry,
    live_records: &HashMap<String, WidgetRecord>,
    screen_union: Option<screens::Rect>,
) -> SceneApplyPlan {
    let mut missing = 0;
    let mut changes = Vec::new();

    for item in &scene.items {
        let Some(live) = live_records.get(&item.id) else {
            missing += 1;
            continue;
        };

        let mut candidate = live.clone();
        if let Some(obj) = candidate.data.as_object_mut() {
            apply_size_field(obj, "w", item.w);
            apply_size_field(obj, "h", item.h);

            // Apply on_top
            let existing_on_top = obj.get("on_top").and_then(|v| v.as_bool()).unwrap_or(false);
            if existing_on_top != item.on_top {
                obj.insert("on_top".to_string(), serde_json::Value::Bool(item.on_top));
            }

            // Apply pinned
            let existing_pinned = obj.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
            if existing_pinned != item.pinned {
                if item.pinned {
                    obj.insert("pinned".to_string(), serde_json::Value::Bool(true));
                } else {
                    obj.remove("pinned");
                }
            }

            // Apply arranged
            let existing_arranged = obj
                .get("arranged")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if existing_arranged != item.arranged {
                if item.arranged {
                    obj.insert("arranged".to_string(), serde_json::Value::Bool(true));
                } else {
                    obj.remove("arranged");
                }
            }
        }

        // Clamp positions to current screens after applying saved size
        let (w, h) = plugins::size(&candidate.kind, &candidate.data);
        let (cx, cy) = if let Some(union) = screen_union {
            screens::clamp_into(union, item.x as f64, item.y as f64, w, h, 0.0)
        } else {
            (item.x as f64, item.y as f64)
        };
        candidate.x = cx as i32;
        candidate.y = cy as i32;

        if candidate.x != live.x || candidate.y != live.y || candidate.data != live.data {
            changes.push(candidate);
        }
    }

    SceneApplyPlan {
        applied: changes.len(),
        missing,
        changes,
    }
}

/// Durable store for scenes.
pub(crate) struct SceneStore {
    pub(crate) path: PathBuf,
    pub(crate) document: SceneDocument,
    pub(crate) read_only: bool,
}

impl Default for SceneStore {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            document: SceneDocument::default(),
            read_only: false,
        }
    }
}

impl SceneStore {
    /// Test seam: load a store from a path without going through the app handle.
    #[cfg(test)]
    pub(crate) fn new(path: PathBuf) -> Self {
        Self::load_from_path(path)
    }

    /// Load scenes from disk using atomic-write / read-backup / quarantine conventions.
    /// Missing file means empty scenes.
    /// Recoverable damaged live file recovers from backup and quarantines live file.
    /// Unrecoverable live and backup preserves files and refuses writes (read_only).
    pub(crate) fn load_from_path(path: PathBuf) -> Self {
        let bak = path.with_extension("json.bak");
        if !path.exists() {
            if !bak.exists() {
                return Self {
                    path,
                    document: SceneDocument::default(),
                    read_only: false,
                };
            }
            if let Ok(text) = fs::read_to_string(&bak) {
                if let Ok(mut doc) = serde_json::from_str::<SceneDocument>(&text) {
                    let max_id = doc
                        .scenes
                        .iter()
                        .filter_map(|s| s.id.strip_prefix("scene-")?.parse::<u64>().ok())
                        .max()
                        .unwrap_or(0);
                    doc.next = doc.next.max(max_id + 1).max(1);
                    if let Ok(json) = serde_json::to_string_pretty(&doc) {
                        store::write_text_atomic(&path, &json);
                    }
                    return Self {
                        path,
                        document: doc,
                        read_only: false,
                    };
                }
            }
            return Self {
                path,
                document: SceneDocument::default(),
                read_only: true,
            };
        }

        let live_io_error = match fs::read_to_string(&path) {
            Ok(text) => {
                if let Ok(mut doc) = serde_json::from_str::<SceneDocument>(&text) {
                    let max_id = doc
                        .scenes
                        .iter()
                        .filter_map(|s| s.id.strip_prefix("scene-")?.parse::<u64>().ok())
                        .max()
                        .unwrap_or(0);
                    doc.next = doc.next.max(max_id + 1).max(1);
                    let _ = fs::copy(&path, &bak);
                    return Self {
                        path,
                        document: doc,
                        read_only: false,
                    };
                }
                false
            }
            Err(err) => err.kind() != std::io::ErrorKind::InvalidData,
        };

        if live_io_error {
            // The live file could not be read due to a lock or permission error:
            // never quarantine or overwrite it. Show the backup read-only if available.
            let doc = if bak.exists() {
                fs::read_to_string(&bak)
                    .ok()
                    .and_then(|text| serde_json::from_str::<SceneDocument>(&text).ok())
                    .unwrap_or_default()
            } else {
                SceneDocument::default()
            };
            return Self {
                path,
                document: doc,
                read_only: true,
            };
        }

        if bak.exists() {
            if let Ok(text) = fs::read_to_string(&bak) {
                if let Ok(mut doc) = serde_json::from_str::<SceneDocument>(&text) {
                    store::quarantine(&path);
                    let max_id = doc
                        .scenes
                        .iter()
                        .filter_map(|s| s.id.strip_prefix("scene-")?.parse::<u64>().ok())
                        .max()
                        .unwrap_or(0);
                    doc.next = doc.next.max(max_id + 1).max(1);
                    if let Ok(json) = serde_json::to_string_pretty(&doc) {
                        store::write_text_atomic(&path, &json);
                    }
                    return Self {
                        path,
                        document: doc,
                        read_only: false,
                    };
                }
            }
        }

        Self {
            path,
            document: SceneDocument::default(),
            read_only: true,
        }
    }

    pub fn list(&self) -> Vec<SceneSummary> {
        self.document.scenes.iter().map(|s| s.summary()).collect()
    }

    pub fn get(&self, id: &str) -> Option<&SceneEntry> {
        self.document.scenes.iter().find(|s| s.id == id)
    }

    pub fn save(&mut self, name: &str, records: &[WidgetRecord]) -> Result<SceneSummary, String> {
        if self.read_only {
            return Err("scenes file is damaged and unrecoverable; refusing writes to protect existing files".to_string());
        }
        if self.document.scenes.len() >= 100 {
            return Err("maximum of 100 scenes reached".to_string());
        }
        let trimmed_name = validate_scene_name(name, &self.document.scenes, None)?;
        let items = capture_snapshot(records);
        let id = format!("scene-{}", self.document.next);
        let entry = SceneEntry {
            id,
            name: trimmed_name,
            updated_at: current_unix_secs(),
            items,
        };

        let mut candidate_doc = self.document.clone();
        candidate_doc.next += 1;
        candidate_doc.scenes.push(entry.clone());

        self.persist_document(candidate_doc)?;
        Ok(entry.summary())
    }

    pub fn update(&mut self, id: &str, records: &[WidgetRecord]) -> Result<SceneSummary, String> {
        if self.read_only {
            return Err("scenes file is damaged and unrecoverable; refusing writes to protect existing files".to_string());
        }
        let items = capture_snapshot(records);
        let mut candidate_doc = self.document.clone();
        let entry = candidate_doc
            .scenes
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("scene '{id}' not found"))?;

        entry.items = items;
        entry.updated_at = current_unix_secs();
        let summary = entry.summary();

        self.persist_document(candidate_doc)?;
        Ok(summary)
    }

    pub fn rename(&mut self, id: &str, new_name: &str) -> Result<SceneSummary, String> {
        if self.read_only {
            return Err("scenes file is damaged and unrecoverable; refusing writes to protect existing files".to_string());
        }
        let trimmed_name = validate_scene_name(new_name, &self.document.scenes, Some(id))?;
        let mut candidate_doc = self.document.clone();
        let entry = candidate_doc
            .scenes
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("scene '{id}' not found"))?;

        entry.name = trimmed_name;
        entry.updated_at = current_unix_secs();
        let summary = entry.summary();

        self.persist_document(candidate_doc)?;
        Ok(summary)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        if self.read_only {
            return Err("scenes file is damaged and unrecoverable; refusing writes to protect existing files".to_string());
        }
        let mut candidate_doc = self.document.clone();
        let idx = candidate_doc
            .scenes
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| format!("scene '{id}' not found"))?;

        candidate_doc.scenes.remove(idx);
        self.persist_document(candidate_doc)?;
        Ok(())
    }

    fn persist_document(&mut self, new_doc: SceneDocument) -> Result<(), String> {
        if self.read_only {
            return Err("scenes file is damaged and unrecoverable; refusing writes to protect existing files".to_string());
        }
        if self.path.as_os_str().is_empty() {
            self.document = new_doc;
            return Ok(());
        }
        let json = serde_json::to_string_pretty(&new_doc)
            .map_err(|e| format!("failed to serialize scenes: {e}"))?;

        let bak = self.path.with_extension("json.bak");
        if self.path.exists() {
            let _ = fs::copy(&self.path, &bak);
        }

        if !store::write_text_atomic(&self.path, &json) {
            return Err("failed to write scenes file atomically".to_string());
        }

        self.document = new_doc;
        Ok(())
    }
}

/// Tauri managed state for scenes.
pub(crate) struct SceneState(pub(crate) Mutex<SceneStore>);

pub(crate) fn new_state() -> SceneState {
    SceneState(Mutex::new(SceneStore::default()))
}

pub(crate) fn scenes_file(app: &AppHandle) -> PathBuf {
    store::app_data_dir(app).join("floaty-scenes.json")
}

pub(crate) fn load_scenes(app: &AppHandle) {
    let path = scenes_file(app);
    let store = SceneStore::load_from_path(path);
    if let Some(state) = app.try_state::<SceneState>() {
        let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
        *guard = store;
    }
}

// ---------- commands ----------

#[tauri::command]
pub(crate) fn floaty_scene_list(app: AppHandle) -> Result<Vec<SceneSummary>, String> {
    let state = app.state::<SceneState>();
    let guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    Ok(guard.list())
}

#[tauri::command]
pub(crate) fn floaty_scene_save(name: String, app: AppHandle) -> Result<SceneSummary, String> {
    let records: Vec<WidgetRecord> = store::with(&app, |s| s.iter().cloned().collect());
    let state = app.state::<SceneState>();
    let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    let summary = guard.save(&name, &records)?;
    app.emit("floaty-scenes-changed", ()).ok();
    Ok(summary)
}

#[tauri::command]
pub(crate) fn floaty_scene_update(id: String, app: AppHandle) -> Result<SceneSummary, String> {
    let records: Vec<WidgetRecord> = store::with(&app, |s| s.iter().cloned().collect());
    let state = app.state::<SceneState>();
    let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    let summary = guard.update(&id, &records)?;
    app.emit("floaty-scenes-changed", ()).ok();
    Ok(summary)
}

#[tauri::command]
pub(crate) fn floaty_scene_rename(
    id: String,
    name: String,
    app: AppHandle,
) -> Result<SceneSummary, String> {
    let state = app.state::<SceneState>();
    let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    let summary = guard.rename(&id, &name)?;
    app.emit("floaty-scenes-changed", ()).ok();
    Ok(summary)
}

#[tauri::command]
pub(crate) fn floaty_scene_delete(id: String, app: AppHandle) -> Result<(), String> {
    let state = app.state::<SceneState>();
    let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    guard.delete(&id)?;
    app.emit("floaty-scenes-changed", ()).ok();
    Ok(())
}

#[tauri::command]
pub(crate) fn floaty_scene_apply(id: String, app: AppHandle) -> Result<SceneApplyReport, String> {
    let scene = {
        let state = app.state::<SceneState>();
        let guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("scene '{id}' not found"))?
    };

    let screen_list = screens(&app);
    let screen_union = if !screen_list.is_empty() {
        Some(screens::union(&screen_list))
    } else {
        None
    };

    // Plan, snapshot for undo, and apply presentation-only fields atomically under one
    // store lock so concurrent saves cannot be clobbered and deleted records cannot be
    // resurrected.
    let (applied_count, missing_count, before_restore, layer_changed, same_layer) =
        store::with(&app, |s| {
            let live_records: HashMap<String, WidgetRecord> =
                s.iter().map(|r| (r.id.clone(), r.clone())).collect();
            let plan = plan_scene_apply(&scene, &live_records, screen_union);
            let mut before_restore: Vec<undo::Restore> = Vec::new();
            let mut layer_changed: Vec<WidgetRecord> = Vec::new();
            let mut same_layer: Vec<WidgetRecord> = Vec::new();

            for planned in &plan.changes {
                let Some(prev) = live_records.get(&planned.id) else {
                    continue;
                };
                if let Ok(prev_val) = serde_json::to_value(prev) {
                    before_restore.push(undo::Restore {
                        id: planned.id.clone(),
                        record: Some(prev_val),
                    });
                }
                let was_on_top = wants_on_top(prev);
                let now_on_top = wants_on_top(planned);
                if let Some(updated) = s.edit(&planned.id, |rec| {
                    rec.x = planned.x;
                    rec.y = planned.y;
                    if let (Some(dst), Some(src)) =
                        (rec.data.as_object_mut(), planned.data.as_object())
                    {
                        for key in ["w", "h", "on_top", "pinned", "arranged"] {
                            match src.get(key) {
                                Some(v) => {
                                    dst.insert(key.to_string(), v.clone());
                                }
                                None => {
                                    dst.remove(key);
                                }
                            }
                        }
                    }
                    rec.clone()
                }) {
                    if was_on_top != now_on_top {
                        layer_changed.push(updated);
                    } else {
                        same_layer.push(updated);
                    }
                }
            }
            let applied = layer_changed.len() + same_layer.len();
            debug_assert_eq!(applied, plan.applied);
            (
                applied,
                plan.missing,
                before_restore,
                layer_changed,
                same_layer,
            )
        });

    if !before_restore.is_empty() {
        let label = format!("scene {}", scene.name);
        let depth = undo::push(&label, before_restore);
        log_line(
            &app,
            &format!("undo: '{label}' can be undone ({depth} on the stack)"),
        );

        // Reconcile top overlay layer once for the batch
        sync_top_overlay(&app);
        raise_top_layer(&app);

        // Ordered emissions so layer changes unmount from old layer before mounting in new layer:
        // 1. removed for layer changes (unmounts from previous overlay window)
        for rec in &layer_changed {
            app.emit("floaty-widget-removed", &rec.id).ok();
        }

        // 2. updated for records staying within their existing overlay window
        for rec in &same_layer {
            app.emit("floaty-widget-updated", rec).ok();
        }

        // 3. added for layer changes (mounts in target overlay window)
        for rec in &layer_changed {
            app.emit("floaty-widget-added", rec).ok();
        }
    }

    Ok(SceneApplyReport {
        id: scene.id,
        name: scene.name,
        applied: applied_count,
        missing: missing_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rec(id: &str, x: i32, y: i32, data: serde_json::Value) -> WidgetRecord {
        WidgetRecord {
            id: id.to_string(),
            kind: "note".to_string(),
            x,
            y,
            data,
        }
    }

    #[test]
    fn name_validation_rejects_empty_whitespace_and_excessive_length() {
        let scenes = vec![SceneEntry {
            id: "scene-1".into(),
            name: "Work".into(),
            updated_at: 100,
            items: Vec::new(),
        }];

        assert!(validate_scene_name("", &scenes, None).is_err());
        assert!(validate_scene_name("   ", &scenes, None).is_err());

        let eighty_chars = "a".repeat(80);
        assert_eq!(
            validate_scene_name(&eighty_chars, &scenes, None).unwrap(),
            eighty_chars
        );

        let eighty_one_chars = "a".repeat(81);
        assert!(validate_scene_name(&eighty_one_chars, &scenes, None).is_err());

        // Trimming
        assert_eq!(
            validate_scene_name("  Study Room  ", &scenes, None).unwrap(),
            "Study Room"
        );
    }

    #[test]
    fn duplicate_name_rejection_is_case_insensitive() {
        let scenes = vec![SceneEntry {
            id: "scene-1".into(),
            name: "Work Layout".into(),
            updated_at: 100,
            items: Vec::new(),
        }];

        // Exact match
        assert!(validate_scene_name("Work Layout", &scenes, None).is_err());
        // Case-insensitive
        assert!(validate_scene_name("work layout", &scenes, None).is_err());
        assert!(validate_scene_name("  WORK LAYOUT  ", &scenes, None).is_err());

        // Same scene renaming to same name (or case change) is allowed
        assert_eq!(
            validate_scene_name("Work Layout", &scenes, Some("scene-1")).unwrap(),
            "Work Layout"
        );
        assert_eq!(
            validate_scene_name("work layout", &scenes, Some("scene-1")).unwrap(),
            "work layout"
        );

        // Different scene cannot conflict
        assert!(validate_scene_name("work layout", &scenes, Some("scene-2")).is_err());
    }

    #[test]
    fn maximum_100_scenes_is_enforced() {
        let mut store = SceneStore::default();
        for i in 1..=100 {
            store.document.scenes.push(SceneEntry {
                id: format!("scene-{i}"),
                name: format!("Scene {i}"),
                updated_at: 100,
                items: Vec::new(),
            });
        }
        let recs = vec![sample_rec("note-1", 10, 20, serde_json::json!({}))];
        let res = store.save("Scene 101", &recs);
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("maximum of 100"));
    }

    #[test]
    fn snapshot_captures_only_presentation_fields() {
        let recs = vec![
            WidgetRecord {
                id: "note-1".to_string(),
                kind: "note".to_string(),
                x: 150,
                y: 250,
                data: serde_json::json!({
                    "text": "secret personal note",
                    "w": 320.0,
                    "h": 220.0,
                    "on_top": true,
                    "pinned": true,
                    "arranged": true,
                    "custom_plugin_secret": "do not leak"
                }),
            },
            WidgetRecord {
                id: "app-2".to_string(),
                kind: "app".to_string(),
                x: 30,
                y: 40,
                data: serde_json::json!({
                    "target": "C:\\Windows\\notepad.exe",
                    "name": "Notepad",
                    "icon": "data:image/png;base64,...",
                    "items": ["item1", "item2"]
                }),
            },
        ];

        let snapshot = capture_snapshot(&recs);
        assert_eq!(snapshot.len(), 2);

        // First item (app-2 sorted first alphabetically)
        let app = &snapshot[0];
        assert_eq!(app.id, "app-2");
        assert_eq!(app.x, 30);
        assert_eq!(app.y, 40);
        assert_eq!(app.w, None);
        assert_eq!(app.h, None);
        assert!(!app.on_top);
        assert!(!app.pinned);
        assert!(!app.arranged);

        // Second item (note-1)
        let note = &snapshot[1];
        assert_eq!(note.id, "note-1");
        assert_eq!(note.x, 150);
        assert_eq!(note.y, 250);
        assert_eq!(note.w, Some(320.0));
        assert_eq!(note.h, Some(220.0));
        assert!(note.on_top);
        assert!(note.pinned);
        assert!(note.arranged);

        // Serializing to JSON must omit text, targets, models, kinds
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(!json.contains("secret personal note"));
        assert!(!json.contains("notepad.exe"));
        assert!(!json.contains("custom_plugin_secret"));
        assert!(!json.contains("kind"));
    }

    #[test]
    fn persistence_round_trip_and_atomic_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("floaty-scenes.json");

        let recs = vec![sample_rec(
            "note-1",
            100,
            200,
            serde_json::json!({ "text": "hello", "w": 250.0, "h": 150.0, "pinned": true }),
        )];

        let mut store = SceneStore::new(path.clone());
        assert_eq!(store.list().len(), 0);

        let summary = store.save("Morning Setup", &recs).unwrap();
        assert_eq!(summary.id, "scene-1");
        assert_eq!(summary.name, "Morning Setup");
        assert_eq!(summary.count, 1);

        // Save second scene to verify next counter
        let summary2 = store.save("Evening Setup", &recs).unwrap();
        assert_eq!(summary2.id, "scene-2");
        assert_eq!(summary2.name, "Evening Setup");

        // Reload from disk
        let reloaded = SceneStore::load_from_path(path.clone());
        assert_eq!(reloaded.list().len(), 2);
        assert_eq!(reloaded.document.next, 3);
        assert_eq!(reloaded.get("scene-1").unwrap().name, "Morning Setup");
        assert_eq!(reloaded.get("scene-2").unwrap().name, "Evening Setup");

        // Backup file exists with repository naming convention (.json.bak)
        let bak = path.with_extension("json.bak");
        assert!(bak.exists());
        assert_eq!(bak.file_name().unwrap(), "floaty-scenes.json.bak");

        // Test recovery from backup: corrupt the live file
        fs::write(&path, "{ corrupt json !!!").unwrap();
        let recovered = SceneStore::load_from_path(path.clone());
        assert!(!recovered.read_only);
        assert_eq!(recovered.list().len(), 2);
        assert_eq!(recovered.get("scene-1").unwrap().name, "Morning Setup");

        // Corrupt file was quarantined
        assert!(path.with_extension("corrupt").exists());
    }

    #[test]
    fn corrupt_live_and_backup_refuses_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("floaty-scenes.json");
        let bak = path.with_extension("json.bak");

        // Corrupt both live and backup
        fs::write(&path, "corrupt live data").unwrap();
        fs::write(&bak, "corrupt backup data").unwrap();

        let mut store = SceneStore::load_from_path(path.clone());
        assert!(store.read_only);
        assert_eq!(store.list().len(), 0);

        // Corrupt live file must NOT have been overwritten or deleted
        assert_eq!(fs::read_to_string(&path).unwrap(), "corrupt live data");

        // Mutations must be refused
        let recs = vec![sample_rec("note-1", 10, 20, serde_json::json!({}))];
        let save_res = store.save("Test", &recs);
        assert!(save_res.is_err());
        assert!(save_res.unwrap_err().contains("refusing writes"));

        let update_res = store.update("scene-1", &recs);
        assert!(update_res.is_err());

        let rename_res = store.rename("scene-1", "New");
        assert!(rename_res.is_err());

        let delete_res = store.delete("scene-1");
        assert!(delete_res.is_err());
    }

    #[test]
    fn write_failure_preserves_prior_in_memory_document() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("floaty-scenes.json");

        let recs = vec![sample_rec(
            "note-1",
            100,
            200,
            serde_json::json!({ "w": 250.0, "h": 150.0 }),
        )];

        let mut store = SceneStore::new(path.clone());
        let summary = store.save("First Scene", &recs).unwrap();
        assert_eq!(summary.id, "scene-1");
        assert_eq!(store.list().len(), 1);

        // Block future atomic writes by creating a directory where the .tmp file would be written
        let tmp = path.with_extension("tmp");
        fs::create_dir(&tmp).unwrap();

        // Attempt to save a second scene
        let res = store.save("Second Scene", &recs);
        assert!(res.is_err());
        assert!(res
            .unwrap_err()
            .contains("failed to write scenes file atomically"));

        // Prior document in-memory is completely preserved
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get("scene-1").unwrap().name, "First Scene");
        assert_eq!(store.document.next, 2);
    }

    #[test]
    fn damaged_live_without_backup_preserves_file_and_refuses_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("floaty-scenes.json");
        fs::write(&path, "damaged unreadable text").unwrap();

        let mut store = SceneStore::load_from_path(path.clone());
        assert!(store.read_only);
        assert_eq!(store.list().len(), 0);

        // File on disk must be preserved, not overwritten or deleted
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "damaged unreadable text"
        );

        let recs = vec![sample_rec("note-1", 10, 20, serde_json::json!({}))];
        assert!(store.save("Test", &recs).is_err());
    }

    #[test]
    fn change_planning_handles_missing_ids_and_preserves_new_and_unrelated_data() {
        let scene = SceneEntry {
            id: "scene-1".into(),
            name: "Focus".into(),
            updated_at: 100,
            items: vec![
                SceneItem {
                    id: "note-surviving".into(),
                    x: 50,
                    y: 60,
                    w: Some(400.0),
                    h: Some(300.0),
                    on_top: true,
                    pinned: true,
                    arranged: false,
                },
                SceneItem {
                    id: "note-deleted".into(),
                    x: 500,
                    y: 600,
                    w: None,
                    h: None,
                    on_top: false,
                    pinned: false,
                    arranged: false,
                },
            ],
        };

        let mut live = HashMap::new();
        live.insert(
            "note-surviving".to_string(),
            sample_rec(
                "note-surviving",
                10,
                20,
                serde_json::json!({
                    "text": "my important notes",
                    "w": 200,
                    "h": 150,
                    "on_top": false,
                    "pinned": false,
                    "unrelated_setting": 42
                }),
            ),
        );
        live.insert(
            "note-newly-created".to_string(),
            sample_rec(
                "note-newly-created",
                800,
                900,
                serde_json::json!({ "text": "do not touch me" }),
            ),
        );

        let plan = plan_scene_apply(&scene, &live, None);

        // 1 surviving applied, 1 deleted missing
        assert_eq!(plan.applied, 1);
        assert_eq!(plan.missing, 1);

        // Changes only contain the surviving record that changed
        assert_eq!(plan.changes.len(), 1);
        let updated = &plan.changes[0];
        assert_eq!(updated.id, "note-surviving");
        assert_eq!(updated.x, 50);
        assert_eq!(updated.y, 60);

        // Unrelated data fields are preserved
        assert_eq!(updated.data["text"], "my important notes");
        assert_eq!(updated.data["unrelated_setting"], 42);

        // Presentation fields updated
        assert_eq!(updated.data["w"], 400);
        assert_eq!(updated.data["h"], 300);
        assert_eq!(updated.data["on_top"], true);
        assert_eq!(updated.data["pinned"], true);
        assert_eq!(updated.data.get("arranged"), None);

        // Newly created note is untouched
        assert!(!plan.changes.iter().any(|c| c.id == "note-newly-created"));
        // Deleted note was never resurrected
        assert!(!plan.changes.iter().any(|c| c.id == "note-deleted"));
    }

    #[test]
    fn change_planning_detects_no_op_when_layout_matches() {
        let scene = SceneEntry {
            id: "scene-1".into(),
            name: "Work".into(),
            updated_at: 100,
            items: vec![SceneItem {
                id: "note-1".into(),
                x: 100,
                y: 200,
                w: Some(300.0),
                h: Some(250.0),
                on_top: false,
                pinned: true,
                arranged: false,
            }],
        };

        let mut live = HashMap::new();
        live.insert(
            "note-1".to_string(),
            sample_rec(
                "note-1",
                100,
                200,
                serde_json::json!({
                    "text": "unchanged",
                    "w": 300,
                    "h": 250,
                    "on_top": false,
                    "pinned": true
                }),
            ),
        );

        let plan = plan_scene_apply(&scene, &live, None);
        assert_eq!(plan.applied, 0);
        assert_eq!(plan.missing, 0);
        // Zero changes because layout already matches exactly
        assert_eq!(plan.changes.len(), 0);
    }

    #[test]
    fn change_planning_partial_matches_and_missing_counts() {
        let scene = SceneEntry {
            id: "scene-1".into(),
            name: "Mixed".into(),
            updated_at: 100,
            items: vec![
                // Item 1: layout already matches (no-op)
                SceneItem {
                    id: "note-matching".into(),
                    x: 100,
                    y: 200,
                    w: Some(300.0),
                    h: Some(250.0),
                    on_top: false,
                    pinned: true,
                    arranged: false,
                },
                // Item 2: layout changed (applied change)
                SceneItem {
                    id: "note-moved".into(),
                    x: 400,
                    y: 500,
                    w: Some(300.0),
                    h: Some(250.0),
                    on_top: true,
                    pinned: false,
                    arranged: false,
                },
                // Item 3: missing from live records (skipped)
                SceneItem {
                    id: "note-gone".into(),
                    x: 700,
                    y: 800,
                    w: None,
                    h: None,
                    on_top: false,
                    pinned: false,
                    arranged: false,
                },
            ],
        };

        let mut live = HashMap::new();
        live.insert(
            "note-matching".to_string(),
            sample_rec(
                "note-matching",
                100,
                200,
                serde_json::json!({
                    "w": 300,
                    "h": 250,
                    "pinned": true
                }),
            ),
        );
        live.insert(
            "note-moved".to_string(),
            sample_rec(
                "note-moved",
                10,
                20,
                serde_json::json!({
                    "w": 100,
                    "h": 100,
                    "on_top": false
                }),
            ),
        );

        let plan = plan_scene_apply(&scene, &live, None);
        // Only actual changed records count as applied: exactly 1 changed
        assert_eq!(plan.applied, 1);
        // Missing scene entry count: exactly 1 missing
        assert_eq!(plan.missing, 1);
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(plan.changes[0].id, "note-moved");
    }

    #[test]
    fn change_planning_clamps_coordinates_to_screen() {
        let screen = screens::Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let scene = SceneEntry {
            id: "scene-1".into(),
            name: "Work".into(),
            updated_at: 100,
            items: vec![SceneItem {
                id: "note-1".into(),
                x: 3000, // outside screen
                y: 2000, // outside screen
                w: Some(300.0),
                h: Some(200.0),
                on_top: false,
                pinned: false,
                arranged: false,
            }],
        };

        let mut live = HashMap::new();
        live.insert(
            "note-1".to_string(),
            sample_rec("note-1", 100, 100, serde_json::json!({})),
        );

        let plan = plan_scene_apply(&scene, &live, Some(screen));
        assert_eq!(plan.applied, 1);
        assert_eq!(plan.changes.len(), 1);

        let clamped = &plan.changes[0];
        assert_eq!(clamped.x, 1620); // 1920 - 300
        assert_eq!(clamped.y, 880); // 1080 - 200
    }

    #[test]
    fn a_scene_without_a_captured_size_keeps_the_live_size() {
        // Saved before this floatie had ever been resized, so the scene holds no
        // w/h at all. Applying it must not delete the size the user set since.
        let scene = SceneEntry {
            id: "scene-1".into(),
            name: "Early".into(),
            updated_at: 100,
            items: vec![SceneItem {
                id: "note-1".into(),
                x: 100,
                y: 200,
                w: None,
                h: None,
                on_top: false,
                pinned: false,
                arranged: false,
            }],
        };

        let mut live = HashMap::new();
        live.insert(
            "note-1".to_string(),
            sample_rec(
                "note-1",
                100,
                200,
                serde_json::json!({ "text": "kept", "w": 420, "h": 260 }),
            ),
        );

        let plan = plan_scene_apply(&scene, &live, None);
        assert_eq!(plan.applied, 0);
        assert!(plan.changes.is_empty());
    }
}
