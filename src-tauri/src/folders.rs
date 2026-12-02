//! `folders` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use serde::{Deserialize, Serialize};

// ---------- folders ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FolderItem {
    pub(crate) name: String,
    pub(crate) target: String,
    #[serde(default)]
    pub(crate) icon: String,
    #[serde(default)]
    pub(crate) is_dir: bool,
}

pub(crate) fn folder_items(rec: &WidgetRecord) -> Vec<FolderItem> {
    rec.data
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn set_folder_items(rec: &mut WidgetRecord, items: &[FolderItem]) {
    if let Some(obj) = rec.data.as_object_mut() {
        obj.insert(
            "items".to_string(),
            serde_json::to_value(items).unwrap_or(serde_json::Value::Null),
        );
    }
}

/// The launch targets the desktop holds: the path of every floatie that launches one, and
/// the target of every item in a folder. A launch, or a folder taking an item, is honoured
/// only for one of these, so nothing can be launched or grouped that the desktop did not
/// take in itself.
pub(crate) fn held_targets<'a>(
    records: impl Iterator<Item = &'a WidgetRecord>,
) -> std::collections::HashSet<String> {
    let mut held = std::collections::HashSet::new();
    for rec in records {
        if is_path_kind(&rec.kind) {
            if let Some(target) = rec.data.get("target").and_then(|v| v.as_str()) {
                held.insert(target.to_string());
            }
        }
        for item in folder_items(rec) {
            held.insert(item.target);
        }
    }
    held
}

pub(crate) fn widget_as_folder_item(rec: &WidgetRecord) -> Option<FolderItem> {
    if is_path_kind(&rec.kind) {
        Some(FolderItem {
            name: rec
                .data
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("app")
                .to_string(),
            target: rec
                .data
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            icon: rec
                .data
                .get("icon")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            is_dir: false,
        })
    } else if rec.kind == "folder" {
        let path = rec.data.get("path").and_then(|v| v.as_str()).unwrap_or("");
        if path.is_empty() {
            return None;
        }
        Some(FolderItem {
            name: rec
                .data
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Folder")
                .to_string(),
            target: path.to_string(),
            icon: String::new(),
            is_dir: true,
        })
    } else {
        None
    }
}
