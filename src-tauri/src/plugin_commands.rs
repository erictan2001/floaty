//! The plugins folder as floaty sees it: the commands, the trust model, and the
//! install path.
//!
//! Two things live here that did not before, and both are about *whose code runs*:
//! the manifest listing is parameterised by trust (it takes the approval as an
//! argument rather than assuming one), and approving is `remember_approval` —
//! recording the fingerprint of the files the user read, which the Plugins tab,
//! an install and the migration for pre-approval plugins all go through. The
//! install path was rewritten around an archive report, so what is offered and
//! what lands are the same code.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the
//! module boundary.

use crate::*;
use plugins::PluginInfo;
use tauri::{AppHandle, Emitter, Manager};

// ---------- plugins ----------

pub(crate) fn set_plugin_enabled(app: &AppHandle, id: &str, enabled: bool) {
    let mut s = load_settings(app);
    if enabled {
        s.disabled.retain(|d| d != id);
    } else if !s.disabled.iter().any(|d| d == id) {
        s.disabled.push(id.to_string());
    }
    write_settings(app, &s);
    app.emit("floaty-plugins-changed", &plugin_listing(app))
        .ok();
}

#[tauri::command]
pub(crate) fn floaty_plugins(app: AppHandle) -> Vec<PluginInfo> {
    plugin_listing(&app)
}

/// The plugin list as the windows see it, approval included.
///
/// The one producer: the settings page and both `floaty-plugins-changed` emit sites hand
/// out this list and no other, so a payload cannot claim that the user approved code they
/// never read. Built-ins are floaty's own code and always approved; an installed plugin is
/// approved by *fingerprint*, meaning the files on disk are the ones the user read.
pub(crate) fn plugin_listing(app: &AppHandle) -> Vec<PluginInfo> {
    let settings = load_settings(app);
    let dir = plugins_dir(app);
    plugins::manifest(&settings.disabled, |id| {
        // The name rule, again, on the way to `dir.join(id)`: a manifest's id has
        // already been through the grammar, so nothing unapproved is being read
        // today — but the answer to "is this approved" is a *path*, and a path
        // assembled from a name is only as safe as the check above it.
        plugins::is_plugin_folder_name(id) && plugin_approved(&settings, &dir.join(id), id)
    })
}

/// Approve what was already on the desktop before approvals existed (one-shot upgrade).
pub(crate) fn migrate_plugin_trust(app: &AppHandle) {
    let mut settings = load_settings(app);
    if settings.plugin_trust_migrated {
        return;
    }
    let dir = plugins_dir(app);
    let (installed, _) = plugins::install_from(&dir);
    let mut changed = false;
    if !installed.is_empty() {
        let kinds: std::collections::HashSet<String> =
            store::with(app, |s| s.iter().map(|rec| rec.kind.clone()).collect());
        for plugin in installed {
            let id = plugin.id.clone();
            if settings.plugin_trust.contains_key(&id) || !kinds.contains(&id) {
                continue;
            }
            if remember_approval(&mut settings, &dir.join(&id), &id) {
                changed = true;
                log_line(
                    app,
                    &format!("plugins: approved {id} by migration — it was already on the desktop"),
                );
            }
        }
    }
    settings.plugin_trust_migrated = true;
    write_settings(app, &settings);
    let _ = changed;
}

/// Is this plugin's *current* code the code the user approved?
pub(crate) fn plugin_approved(settings: &FloatSettings, dir: &std::path::Path, id: &str) -> bool {
    let Some(approved) = settings.plugin_trust.get(id) else {
        return false;
    };
    // A folder that cannot be read is not approved: failing open here would mean a
    // plugin whose files were replaced by something unreadable still runs.
    plugin_install::folder_fingerprint(dir)
        .map(|now| now == *approved)
        .unwrap_or(false)
}

/// Record that this folder, as it stands now, is approved — and say whether it could be
/// read at all.
///
/// Approving *is* recording the fingerprint of the files the user read, so the rule lives
/// here once: the Plugins tab, an install, and the migration for plugins that predate
/// approvals all say what they mean by approving through this. A folder that cannot be
/// read records nothing, and is left unapproved rather than approved on a guess.
fn remember_approval(settings: &mut FloatSettings, dir: &std::path::Path, id: &str) -> bool {
    match plugin_install::folder_fingerprint(dir) {
        Ok(fingerprint) => {
            settings.plugin_trust.insert(id.to_string(), fingerprint);
            true
        }
        Err(_) => false,
    }
}

fn set_approval(app: &AppHandle, id: &str, fingerprint: Option<&str>) -> Result<(), String> {
    let mut settings = load_settings(app);
    match fingerprint {
        Some(fp) => {
            settings.plugin_trust.insert(id.to_string(), fp.to_string());
        }
        None => {
            settings.plugin_trust.remove(id);
        }
    }
    write_settings(app, &settings);
    Ok(())
}

/// Approve an installed plugin, or take the approval back.
///
/// Withdrawing only forgets the fingerprint: the plugin's widgets stop mounting, and
/// nothing here touches the desk — approving again brings them back.
///
/// `id` arrives over IPC, and the line below joins it onto the plugins directory, so it
/// is checked before anything reads or writes through that path: `..` or a separator
/// would turn "approve this plugin" into a request about a folder somewhere else on the
/// disk. The rule is `plugins::is_plugin_folder_name`, the same one `uninstall` and the
/// installer's own write answer — deliberately weaker than the manifest id grammar,
/// because a folder whose manifest was broken by hand is still a folder to remove.
#[tauri::command]
pub(crate) async fn floaty_plugin_trust(
    id: String,
    trusted: bool,
    app: AppHandle,
) -> Result<(), String> {
    if !plugins::is_plugin_folder_name(&id) {
        return Err(format!("'{id}' is not a plugin id"));
    }
    if plugins::find(&id).is_some() {
        return Err(format!("{id} is one of floaty's own widgets"));
    }
    let dir = plugins_dir(&app).join(&id);
    if !dir.is_dir() {
        return Err(format!("{id} is not installed"));
    }
    let approved_fp = if trusted {
        // Approval is the dialog's yes. What is shown is read here, and that exact
        // verified fingerprint is stored after the user accepts.
        let seen = plugin_install::folder_fingerprint(&dir)?;
        let manifest = plugins::read_plugin(&dir)?;
        let text = approval_text(&manifest);
        if !native_confirm(&app, "floaty plugins", text, "approve", "cancel").await {
            return Err(format!("{id} was not approved"));
        }
        if plugin_install::folder_fingerprint(&dir)? != seen {
            return Err(format!(
                "{id} changed while you were deciding; nothing was approved"
            ));
        }
        Some(seen)
    } else {
        None
    };
    set_approval(&app, &id, approved_fp.as_deref())?;
    log_line(
        &app,
        &format!(
            "plugins: {} {id}",
            if trusted {
                "approved"
            } else {
                "approval withdrawn for"
            }
        ),
    );
    reload_plugin_windows(&app);
    Ok(())
}

/// Where user plugins live: one folder each, `plugin.json` + its module.
///
/// Through the helper like everything else. It used to resolve its own path with a
/// fallback of `.` — the working directory — which put plugins in whatever folder
/// the app happened to be started from whenever the data dir could not be read.
pub(crate) fn plugins_dir(app: &AppHandle) -> std::path::PathBuf {
    store::app_data_dir(app).join(plugins::PLUGINS_DIR_NAME)
}

/// Show that folder in File Explorer.
#[tauri::command]
pub(crate) fn floaty_open_plugins_dir(app: AppHandle) -> Result<(), String> {
    let dir = plugins_dir(&app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    shell_ops::reveal(&dir.to_string_lossy())
}

/// Make every open window pick up plugin changes without a restart.
pub(crate) fn reload_plugin_windows(app: &AppHandle) {
    let info = plugin_listing(app);
    let enabled_trusted: std::collections::HashSet<String> = info
        .iter()
        .filter(|p| p.enabled && p.trusted)
        .map(|p| p.id.clone())
        .collect();
    let widget_kinds: std::collections::HashMap<String, String> = store::with(app, |s| {
        s.iter().map(|r| (r.id.clone(), r.kind.clone())).collect()
    });
    for (label, w) in app.webview_windows() {
        if label == "settings"
            || label == "top-overlay"
            || label == "desktop-overlay"
            || label.starts_with("desktop-overlay-")
        {
            let _ = w.eval("location.reload()");
        } else if let Some(wid) = label.strip_prefix("widget-") {
            let keep = widget_kinds
                .get(wid)
                .map(|k| enabled_trusted.contains(k))
                .unwrap_or(false);
            if keep {
                let _ = w.eval("location.reload()");
            } else {
                let _ = w.close();
            }
        }
    }
    app.emit("floaty-plugins-changed", &info).ok();
}

/// One native dialog at a time: a question waits until the one before it is answered.
pub(crate) static DIALOG_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A yes-or-no question in a native dialog, asked by the backend. The page can start the
/// action; it cannot answer the question, because it cannot click this.
async fn native_confirm(app: &AppHandle, title: &str, text: String, yes: &str, no: &str) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let app = app.clone();
    let title = title.to_string();
    let (yes, no) = (yes.to_string(), no.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        let _one = DIALOG_GATE.lock().unwrap_or_else(|e| e.into_inner());
        app.dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCancelCustom(yes, no))
            .blocking_show()
    })
    .await
    .unwrap_or(false)
}

fn sanitize_dialog_field(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        out
    }
}

/// What a plugin's declared `sources` mean for Floaty's Rust fetch proxy.
fn network_text(sources: &[String]) -> String {
    if sources.is_empty() {
        return "Declared proxy sources: none (Floaty's source proxy will not fetch any external URL for it).".into();
    }
    let lines: Vec<String> = sources
        .iter()
        .map(|s| format!("  {}", sanitize_dialog_field(s, 140)))
        .collect();
    format!(
        "Declared proxy sources Floaty's backend may fetch for this plugin:\n{}",
        lines.join("\n")
    )
}

/// What approving a plugin's code means, read from its manifest.
fn approval_text(plugin: &plugins::InstalledPlugin) -> String {
    let sources: Vec<String> = plugin
        .sources
        .iter()
        .map(plugins::describe_source)
        .collect();
    let name = sanitize_dialog_field(&plugin.name, 80);
    let version = sanitize_dialog_field(&plugin.version, 32);
    let mut parts = vec![format!("{name} v{version} ({})", plugin.id)];
    if !plugin.author.is_empty() {
        parts.push(format!("by {}", sanitize_dialog_field(&plugin.author, 80)));
    }
    parts.push(network_text(&sources));
    parts.push(
        "WARNING: This plugin executes inside Floaty's webview with full access to Floaty's \
         desktop actions and web capabilities — only approve plugins from authors you trust."
            .into(),
    );
    parts.push("Approval is tied to these exact files: replacing them later asks again.".into());
    parts.join("\n\n")
}

/// The install dialog: what the archive is, how it compares with the copy installed, and what
/// it may reach.
fn install_text(preview: &plugin_install::ArchiveReport) -> String {
    let name = sanitize_dialog_field(&preview.name, 80);
    let version = sanitize_dialog_field(&preview.version, 32);
    let mut parts = vec![format!("{name} v{version} ({})", preview.id)];
    if !preview.author.is_empty() {
        parts.push(format!("by {}", sanitize_dialog_field(&preview.author, 80)));
    }
    if !preview.description.is_empty() {
        parts.push(sanitize_dialog_field(&preview.description, 240));
    }
    parts.push(format!(
        "{} file(s), {} KB, plugin api v{}",
        preview.files,
        (preview.size_bytes / 1024).max(1),
        preview.api_version
    ));
    parts.push(match &preview.installed_version {
        Some(old) => format!(
            "replaces the installed v{} — {}",
            sanitize_dialog_field(old, 32),
            preview.relation
        ),
        None => "not installed yet".to_string(),
    });
    if preview.relation == "downgrade" {
        parts.push("This archive is OLDER than the copy you have.".into());
    }
    parts.push(network_text(&preview.sources));
    parts.push(
        "WARNING: Installing approves this plugin to run inside Floaty's webview with Floaty's \
         desktop privileges — only install plugins from authors you trust. Approval is tied to \
         these exact files."
            .into(),
    );
    parts.join("\n\n")
}

#[tauri::command]
pub(crate) async fn floaty_install_plugin(
    path: String,
    app: AppHandle,
) -> Result<plugin_install::PluginInstall, String> {
    let archive = std::path::PathBuf::from(&path);
    let dir = plugins_dir(&app);
    // Stage and validate once, show that exact staged plugin in the dialog, and commit
    // that staged folder + fingerprint directly so nothing can change in between.
    let staged = {
        let (archive, dir) = (archive.clone(), dir.clone());
        tauri::async_runtime::spawn_blocking(move || plugin_install::stage_archive(&archive, &dir))
            .await
            .map_err(|e| e.to_string())??
    };
    let preview = staged.report.clone();
    let replaces = preview.installed_version.is_some();
    let go = native_confirm(
        &app,
        "floaty plugins",
        install_text(&preview),
        if replaces { "replace" } else { "install" },
        "cancel",
    )
    .await;
    if !go {
        return Err(format!("{} was not installed", preview.id));
    }
    let (report, fingerprint) = tauri::async_runtime::spawn_blocking(move || {
        plugin_install::commit_staged(staged, replaces)
    })
    .await
    .map_err(|e| e.to_string())??;

    plugin_source::invalidate(&report.id);
    {
        let mut settings = load_settings(&app);
        settings.plugin_trust.insert(report.id.clone(), fingerprint);
        write_settings(&app, &settings);
        log_line(
            &app,
            &format!(
                "plugins: approved {} v{} after the install report",
                report.id, report.version
            ),
        );
    }

    let (installed, rejected) = plugins::install_from(&plugins_dir(&app));
    log_line(
        &app,
        &format!(
            "plugins: {} {} v{} from {} ({} files, {} installed [{}]{})",
            if report.replaced {
                "replaced"
            } else {
                "installed"
            },
            report.id,
            report.version,
            path,
            report.files,
            installed.len(),
            plugins::labels(&installed).join(", "),
            if rejected.is_empty() {
                String::new()
            } else {
                format!(", {} rejected [{}]", rejected.len(), rejected.join("; "))
            }
        ),
    );
    reload_plugin_windows(&app);
    Ok(report)
}

/// Take a plugin off the desktop, folder and all.
///
/// A plugin with floaties on the desktop cannot simply vanish, because its records would
/// then be drawn by a build that has no idea what they are. So the native dialog says how
/// many floaties go with it, and the person answers that question too.
#[tauri::command]
pub(crate) async fn floaty_uninstall_plugin(
    id: String,
    app: AppHandle,
) -> Result<plugin_install::PluginUninstall, String> {
    // Floaty's own widgets come first: "you cannot remove this one" is a more
    // fundamental answer than "it has floaties on the desktop", and letting the
    // widget guard answer first hid it (measured: removing `note` complained about
    // the note floatie instead of about `note` being built in).
    if plugins::find(&id).is_some() {
        return Err(format!(
            "{id} is one of floaty's own widgets — it cannot be removed"
        ));
    }

    let widgets: Vec<String> = store::with(&app, |s| {
        s.iter()
            .filter(|rec| rec.kind == id)
            .map(|rec| rec.id.clone())
            .collect()
    });
    let mut question = vec![format!("Remove the plugin \"{id}\"?")];
    question.push(if widgets.is_empty() {
        "Nothing of it is on the desktop.".to_string()
    } else {
        format!(
            "Its {} floatie(s) on the desktop go with it.",
            widgets.len()
        )
    });
    question.push(
        "The plugin folder goes to the Recycle Bin, so it can be restored from there.".into(),
    );
    if !native_confirm(
        &app,
        "floaty plugins",
        question.join("\n\n"),
        "remove",
        "keep",
    )
    .await
    {
        return Err(format!("{id} was kept"));
    }

    let dir = plugins_dir(&app);
    let id_for_work = id.clone();
    let report =
        tauri::async_runtime::spawn_blocking(move || plugin_install::uninstall(&id_for_work, &dir))
            .await
            .map_err(|e| e.to_string())??;

    // The records go the way any removal goes: out of the store, tombstoned so a
    // dying window cannot put them back, and hidden.
    store::with(&app, |s| {
        for widget_id in &widgets {
            s.remove(widget_id);
        }
    });
    for widget_id in &widgets {
        hide_widget(&app, widget_id);
    }
    plugin_source::invalidate(&id);
    {
        let mut settings = load_settings(&app);
        let removed_trust = settings.plugin_trust.remove(&id).is_some();
        let old_len = settings.disabled.len();
        settings.disabled.retain(|d| d != &id);
        if removed_trust || settings.disabled.len() != old_len {
            write_settings(&app, &settings);
        }
    }

    // Its kind is no longer in the manifest, so the records that used it are gone
    // too — and both windows have to be told.
    let (installed, rejected) = plugins::install_from(&plugins_dir(&app));
    log_line(
        &app,
        &format!(
            "plugins: uninstalled {} ({} files -> {}) and removed {} floatie(s); {} still installed [{}]{}",
            report.id,
            report.files,
            report.recycled_to,
            widgets.len(),
            installed.len(),
            plugins::labels(&installed).join(", "),
            if rejected.is_empty() {
                String::new()
            } else {
                format!(", {} rejected [{}]", rejected.len(), rejected.join("; "))
            }
        ),
    );
    reload_plugin_windows(&app);
    Ok(report)
}

/// Re-scan the plugins folder without restarting: what authors do after editing
/// a manifest. Returns the rejections so the settings window can show them.
#[tauri::command]
pub(crate) fn floaty_rescan_plugins(app: AppHandle) -> Result<Vec<String>, String> {
    plugin_source::invalidate_all();
    let (installed, rejected) = plugins::install_from(&plugins_dir(&app));
    log_line(
        &app,
        &format!(
            "plugins: rescanned, {} installed [{}]{}",
            installed.len(),
            plugins::labels(&installed).join(", "),
            if rejected.is_empty() {
                String::new()
            } else {
                format!(", {} rejected [{}]", rejected.len(), rejected.join("; "))
            }
        ),
    );
    reload_plugin_windows(&app);
    Ok(rejected)
}

/// Show (enable) or hide (disable) every widget of one kind, in whichever mode
/// is running. Spawning windows here while the overlay is up was what put a
/// second copy of every file icon on the desktop.
pub(crate) fn apply_plugin_visibility(app: &AppHandle, kind: &str, enabled: bool) {
    let ids: Vec<String> = store::with(app, |s| {
        s.iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.id.clone())
            .collect()
    });
    for wid in ids {
        if enabled {
            let rec: Option<WidgetRecord> = store::with(app, |s| s.get(&wid).cloned());
            if let Some(r) = rec {
                show_widget(app, &r);
            }
        } else {
            hide_widget(app, &wid);
        }
    }
}

#[tauri::command]
pub(crate) fn floaty_set_plugin_enabled(id: String, enabled: bool, app: AppHandle) {
    log_line(&app, &format!("plugin {id} enabled={enabled}"));
    set_plugin_enabled(&app, &id, enabled);
    apply_plugin_visibility(&app, &id, enabled);
}

#[tauri::command]
pub(crate) fn floaty_add_launcher(
    name: String,
    path: String,
    app: AppHandle,
) -> Result<WidgetRecord, String> {
    if path.trim().is_empty() {
        return Err("empty path".into());
    }
    // A launcher is only made from a program the app scan found, never from a path the page
    // names.
    if !was_scanned(&path) {
        return Err("that program is not one the app scan found".into());
    }
    // App icons live in the pointed root like everything else: the launcher gets
    // a shortcut file there (a copy when the app is already floated through one,
    // which keeps its arguments and icon) and the record points at that file.
    let (name, path) = app_into_root(&app, &name, &path);
    let data = serde_json::json!({ "name": name, "target": path.clone() });
    // spawn near the top so it falls with gravity on arrival
    create_record_with(
        &app,
        kind_for_path(std::path::Path::new(&path), false),
        data,
        Some((200, 40)),
    )
}
