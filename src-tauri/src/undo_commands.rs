//! `undo` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use tauri::{AppHandle, Emitter};

// ---------- undo ----------

/// Remember the records an action is about to change, returning a step token so
/// `undo::add_disk_for` and `undo::add_created_for` attach to this exact step.
pub(crate) fn checkpoint_token(app: &AppHandle, label: &str, ids: &[&str]) -> u64 {
    let restore: Vec<undo::Restore> = store::with(app, |s| {
        ids.iter()
            .map(|id| undo::Restore {
                id: (*id).to_string(),
                record: s.get(id).and_then(|r| serde_json::to_value(r).ok()),
            })
            .collect()
    });
    let (token, depth) = undo::push_token(label, restore);
    log_line(
        app,
        &format!("undo: '{label}' can be undone ({depth} on the stack)"),
    );
    token
}

pub(crate) fn checkpoint(app: &AppHandle, label: &str, ids: &[&str]) {
    let _ = checkpoint_token(app, label, ids);
}

/// Would this step change anything?
///
/// A command that pushed a checkpoint and then refused before touching the store
/// leaves a step that would make the undo button look dead — it would be applied
/// and do nothing. Those are dropped instead, and the press moves on to the next
/// step, so "undo" never means "nothing happened".
pub(crate) fn step_changes_anything(guard: &StoreData, step: &undo::Step) -> bool {
    if !step.disk.is_empty() {
        return true;
    }
    step.restore.iter().any(|r| {
        let now = guard
            .get(&r.id)
            .and_then(|rec| serde_json::to_value(rec).ok());
        now != r.record
    })
}

/// Apply one thing an action did to the disk, *forward* — what a redo does.
///
/// The mirror of `reverse_disk`, and the two share their operations: a `Move` applies
/// `from` -> `to` here and `to` -> `from` there, so a step means the same thing in both
/// directions and only the way it is applied differs.
pub(crate) fn apply_disk(op: &undo::DiskOp) -> Result<String, String> {
    match op.action {
        undo::DiskAction::Unrecycle => {
            let path = std::path::Path::new(&op.from);
            if !path.exists() {
                return Err(format!("'{}' is not there to remove again", op.from));
            }
            match shell_ops::recycle_checked(path) {
                Ok(shell_ops::Recycled::ToBin) => Ok(format!("'{}' to the Recycle Bin", op.from)),
                // The shell silently hard-deletes where there is no usable bin, so say what
                // actually happened rather than claiming a bin move (see `shell_ops::recycle`).
                Ok(shell_ops::Recycled::Permanently) => Ok(format!(
                    "'{}' deleted again (this machine has no usable Recycle Bin)",
                    op.from
                )),
                Err(err) => Err(format!("'{}': {err}", op.from)),
            }
        }
        undo::DiskAction::Move => {
            let from = std::path::Path::new(&op.from);
            let to = std::path::Path::new(&op.to);
            if !from.exists() {
                return Err(format!("'{}' is not there to move", op.from));
            }
            if to.exists() {
                return Err(format!("'{}' is in the way", op.to));
            }
            placement::move_no_replace(from, to)
                .map_err(|e| format!("'{}' -> '{}': {e}", op.from, op.to))?;
            Ok(format!("'{}' -> '{}'", op.from, op.to))
        }
        undo::DiskAction::Discard => {
            // The action created this, so redo has to make it again. Only a directory can be
            // made again: a shortcut floaty wrote into a folder has no stored target, and
            // inventing one would put the wrong file on the desktop.
            let path = std::path::Path::new(&op.from);
            if path.exists() {
                return Ok(format!("'{}' is there again already", op.from));
            }
            if !op.dir {
                return Err(format!(
                    "'{}' cannot be made again: floaty wrote it as a shortcut or a copy, and only the folder a grouping makes can be rebuilt",
                    op.from
                ));
            }
            std::fs::create_dir_all(path).map_err(|e| format!("'{}': {e}", op.from))?;
            Ok(format!("'{}' made again", op.from))
        }
    }
}

/// Reverse one thing an action did to the disk.
pub(crate) fn reverse_disk(op: &undo::DiskOp) -> Result<String, String> {
    match op.action {
        undo::DiskAction::Unrecycle => {
            shell_ops::restore_from_bin(&op.from)?;
            Ok(format!("'{}' back from the Recycle Bin", op.from))
        }
        undo::DiskAction::Move => {
            let from = std::path::Path::new(&op.from);
            let to = std::path::Path::new(&op.to);
            if !to.exists() {
                return Err(format!("'{}' is not there to move back", op.to));
            }
            if from.exists() {
                return Err(format!("'{}' is in the way", op.from));
            }
            placement::move_no_replace(to, from)
                .map_err(|e| format!("'{}' -> '{}': {e}", op.to, op.from))?;
            Ok(format!("'{}' back to '{}'", op.to, op.from))
        }
        undo::DiskAction::Discard => {
            let path = std::path::Path::new(&op.from);
            if !path.exists() {
                return Ok(format!("'{}' was already gone", op.from));
            }
            if path.is_dir() {
                // Only if it is empty: an item that could not be moved back is a
                // reason to leave the folder alone, not to lose it.
                if std::fs::remove_dir(path).is_err() {
                    return Ok(format!("'{}' left in place (not empty)", op.from));
                }
            } else {
                // Recycle created files rather than permanently deleting them.
                shell_ops::recycle(path).map_err(|e| format!("'{}': {e}", op.from))?;
            }
            Ok(format!("'{}' taken away again", op.from))
        }
    }
}

/// The records a step names, as they are right now.
///
/// This is what the *other* direction has to restore: a step holds the state it goes to, so
/// the inverse of a step is the state it finds.
pub(crate) fn live_record(app: &AppHandle) -> impl Fn(&str) -> Option<serde_json::Value> + '_ {
    move |id: &str| {
        store::with(app, |s| {
            s.get(id).and_then(|rec| serde_json::to_value(rec).ok())
        })
    }
}

/// Put a step's records into the store: the ones it names come back, the ones it created go
/// away. Returns `(restored, removed, touched)` where each touched item tracks `(id, was_on_top)`
/// so layer transitions unmount from the old overlay before mounting in the new one.
pub(crate) fn apply_step_records(
    app: &AppHandle,
    step: &undo::Step,
) -> (usize, usize, Vec<(String, Option<bool>)>) {
    let mut restored = 0usize;
    let mut removed = 0usize;
    let mut touched: Vec<(String, Option<bool>)> = Vec::new();
    store::with(app, |s| {
        for entry in &step.restore {
            let was_on_top = s.get(&entry.id).map(wants_on_top);
            match &entry.record {
                Some(json) => match serde_json::from_value::<WidgetRecord>(json.clone()) {
                    Ok(rec) => {
                        // A restored record has to be allowed to live again: the tombstone
                        // is there to stop dying windows from resurrecting a removed
                        // widget, and this one is not dying, it is coming home.
                        s.put(rec);
                        restored += 1;
                        touched.push((entry.id.clone(), was_on_top));
                    }
                    Err(err) => log_line(
                        app,
                        &format!("step: {} could not be read back: {err}", entry.id),
                    ),
                },
                None => {
                    if s.remove(&entry.id).is_some() {
                        removed += 1;
                    }
                    touched.push((entry.id.clone(), was_on_top));
                }
            }
        }
    });
    (restored, removed, touched)
}

/// Rebuild exactly what changed, handling desktop <-> top-overlay layer switches cleanly
/// (unmount from old overlay -> reconcile top overlay -> mount in new overlay).
pub(crate) fn emit_step_changes(app: &AppHandle, touched: &[(String, Option<bool>)]) {
    let mut layer_changed: Vec<WidgetRecord> = Vec::new();
    let mut same_layer: Vec<WidgetRecord> = Vec::new();
    let mut now_gone: Vec<String> = Vec::new();

    store::with(app, |s| {
        for (id, was_on_top) in touched {
            match s.get(id).cloned() {
                Some(rec) => {
                    let now_on_top = wants_on_top(&rec);
                    if *was_on_top == Some(!now_on_top) {
                        layer_changed.push(rec);
                    } else {
                        same_layer.push(rec);
                    }
                }
                None => now_gone.push(id.clone()),
            }
        }
    });

    for id in &now_gone {
        hide_widget(app, id);
    }
    for rec in &layer_changed {
        app.emit("floaty-widget-removed", &rec.id).ok();
    }
    sync_top_overlay(app);
    raise_top_layer(app);
    for rec in &same_layer {
        app.emit("floaty-widget-updated", rec).ok();
    }
    for rec in &layer_changed {
        app.emit("floaty-widget-added", rec).ok();
    }
}

/// Can every disk op in this step be applied in the requested direction?
///
/// Checked before the first write so a merge with one obsolete move leaves the
/// whole step on the stack instead of half-applied.
fn preflight(step: &undo::Step, forward: bool) -> Result<(), String> {
    for op in &step.disk {
        match (op.action, forward) {
            (undo::DiskAction::Unrecycle, true) => {
                if !std::path::Path::new(&op.from).exists() {
                    return Err(format!("'{}' is not there to remove again", op.from));
                }
            }
            (undo::DiskAction::Unrecycle, false) => {
                if !shell_ops::in_recycle_bin(&op.from) {
                    return Err(format!("'{}' is not in the Recycle Bin", op.from));
                }
            }
            (undo::DiskAction::Move, true) => {
                if !std::path::Path::new(&op.from).exists() {
                    return Err(format!("'{}' is not there to move", op.from));
                }
                if std::path::Path::new(&op.to).exists() {
                    return Err(format!("'{}' is in the way", op.to));
                }
            }
            (undo::DiskAction::Move, false) => {
                if !std::path::Path::new(&op.to).exists() {
                    return Err(format!("'{}' is not there to move back", op.to));
                }
                if std::path::Path::new(&op.from).exists() {
                    return Err(format!("'{}' is in the way", op.from));
                }
            }
            (undo::DiskAction::Discard, true) => {
                // A removed shortcut has no stored source to make again; a
                // folder can be recreated, and an existing path is a no-op.
                if !std::path::Path::new(&op.from).exists() && !op.dir {
                    return Err(format!(
                        "'{}' cannot be made again: it was a shortcut or a copy",
                        op.from
                    ));
                }
            }
            (undo::DiskAction::Discard, false) => {}
        }
    }
    Ok(())
}

fn rollback_undo(applied: &[undo::DiskOp]) {
    for op in applied.iter().rev() {
        if op.action != undo::DiskAction::Discard {
            let _ = apply_disk(op);
        }
    }
}

fn rollback_redo(applied: &[undo::DiskOp]) {
    for op in applied.iter().rev() {
        let _ = reverse_disk(op);
    }
}

static UNDO_OP_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Undo the last change: the records, and the files they stand for.
///
/// Serialized by `UNDO_OP_LOCK` so rapid repeated presses cannot race disk ops, and blocking
/// disk I/O runs inside `spawn_blocking` off the Tokio worker threads. When a step fails
/// preflight permanently (missing source, target collision, or missing Recycle Bin entry),
/// it is dropped from the top rather than wedging the entire undo stack forever.
#[tauri::command]
pub(crate) async fn floaty_undo(app: AppHandle) -> Result<undo::UndoReport, String> {
    let _op_guard = UNDO_OP_LOCK.lock().await;
    tauri::async_runtime::spawn_blocking(move || floaty_undo_sync(&app))
        .await
        .map_err(|e| format!("undo task failed: {e}"))?
}

fn floaty_undo_sync(app: &AppHandle) -> Result<undo::UndoReport, String> {
    loop {
        let Some(step) = undo::pop() else {
            return Err("nothing left to undo".into());
        };
        if !store::with(app, |s| step_changes_anything(s, &step)) {
            log_line(
                app,
                &format!("undo: '{}' would change nothing; skipped", step.label),
            );
            continue;
        }

        // The state this undo is about to overwrite is the "after" of the action being
        // undone, and this is the only moment it exists: nothing recorded it when the action
        // ran. It becomes the step that redoes this one.
        let forward = undo::inverse_of(&step, &live_record(app));

        if let Err(err) = preflight(&step, false) {
            log_line(
                app,
                &format!(
                    "undo: '{}' could not be applied ({err}) — dropped from stack",
                    step.label
                ),
            );
            return Err(err);
        }

        let mut files: Vec<String> = Vec::new();
        let mut applied: Vec<undo::DiskOp> = Vec::new();
        for op in step.disk.iter().rev() {
            match reverse_disk(op) {
                Ok(what) => {
                    applied.push(op.clone());
                    files.push(what);
                }
                Err(err) => {
                    log_line(app, &format!("undo: '{}' FAILED: {err}", step.label));
                    rollback_undo(&applied);
                    undo::restore_top(step);
                    return Err(err);
                }
            }
        }

        let (restored, removed, touched) = apply_step_records(app, &step);
        emit_step_changes(app, &touched);
        // Only after the work succeeded: a redo that could not finish leaves the future
        // unreachable rather than half-applied.
        undo::push_redo(forward);

        let remaining = undo::depth();
        log_line(
            app,
            &format!(
                "undo: '{}' — {restored} record(s) back, {removed} removed, {} file move(s){}; {remaining} left to undo",
                step.label,
                files.len(),
                if files.is_empty() {
                    String::new()
                } else {
                    format!(": {}", files.join("; "))
                },
            ),
        );
        return Ok(undo::UndoReport {
            label: step.label,
            restored,
            removed,
            files,
            remaining,
        });
    }
}

/// What the next undo would reverse — and what the next redo would replay — for the
/// settings window's buttons.
#[tauri::command]
pub(crate) fn floaty_undo_state() -> undo::UndoState {
    undo::UndoState {
        depth: undo::depth(),
        label: undo::last_label(),
        redo_depth: undo::redo_depth(),
        redo_label: undo::redo_label(),
    }
}

/// Redo the last undone change: the files and the records, forward.
#[tauri::command]
pub(crate) async fn floaty_redo(app: AppHandle) -> Result<undo::UndoReport, String> {
    let _op_guard = UNDO_OP_LOCK.lock().await;
    tauri::async_runtime::spawn_blocking(move || floaty_redo_sync(&app))
        .await
        .map_err(|e| format!("redo task failed: {e}"))?
}

fn floaty_redo_sync(app: &AppHandle) -> Result<undo::UndoReport, String> {
    loop {
        let Some(step) = undo::pop_redo() else {
            return Err("nothing left to redo".into());
        };
        if !store::with(app, |s| step_changes_anything(s, &step)) {
            log_line(
                app,
                &format!("redo: '{}' would change nothing; skipped", step.label),
            );
            continue;
        }

        // What this redo overwrites is the "before" of the action, and it goes back on the
        // undo stack — the two keys trade the same step back and forth.
        let back = undo::inverse_of(&step, &live_record(app));

        if let Err(err) = preflight(&step, true) {
            log_line(
                app,
                &format!(
                    "redo: '{}' could not be applied ({err}) — dropped from stack",
                    step.label
                ),
            );
            return Err(err);
        }

        let mut files: Vec<String> = Vec::new();
        let mut applied: Vec<undo::DiskOp> = Vec::new();
        // Forward order, which is what the action did: the folder a grouping made is created
        // before the items move into it (the undo walks the same list backwards).
        for op in step.disk.iter() {
            match apply_disk(op) {
                Ok(what) => {
                    applied.push(op.clone());
                    files.push(what);
                }
                Err(err) => {
                    log_line(app, &format!("redo: '{}' FAILED: {err}", step.label));
                    rollback_redo(&applied);
                    undo::restore_redo_top(step);
                    return Err(err);
                }
            }
        }

        let (restored, removed, touched) = apply_step_records(app, &step);
        emit_step_changes(app, &touched);
        undo::push_from_redo(back);

        let remaining = undo::redo_depth();
        log_line(
            app,
            &format!(
                "redo: '{}' — {restored} record(s) back, {removed} removed, {} file move(s){}; {remaining} left to redo",
                step.label,
                files.len(),
                if files.is_empty() {
                    String::new()
                } else {
                    format!(": {}", files.join("; "))
                },
            ),
        );
        return Ok(undo::UndoReport {
            label: step.label,
            restored,
            removed,
            files,
            remaining,
        });
    }
}

/// Snapshot the current store records for `ids` as an undo checkpoint (for bulk
/// moves like "tidy"). Snapshot comes strictly from the backend store, never from IPC.
#[tauri::command]
pub(crate) fn floaty_undo_checkpoint(label: String, ids: Vec<String>, app: AppHandle) -> usize {
    let restore: Vec<undo::Restore> = store::with(&app, |s| {
        ids.iter()
            .filter_map(|id| {
                s.get(id).and_then(|rec| {
                    serde_json::to_value(rec).ok().map(|val| undo::Restore {
                        id: id.clone(),
                        record: Some(val),
                    })
                })
            })
            .collect()
    });
    if restore.is_empty() {
        return undo::depth();
    }
    let depth = undo::push(&label, restore);
    log_line(
        &app,
        &format!("undo: checkpoint '{label}' from the desktop ({depth} on the stack)"),
    );
    depth
}

#[tauri::command]
pub(crate) fn floaty_remove(id: String, app: AppHandle) {
    log_line(&app, &format!("remove {id}"));
    checkpoint(&app, "remove", &[&id]);
    store::with(&app, |s| {
        s.remove(&id);
    });
    close_widget_async(&app, &id);
    sync_top_overlay(&app);
}
