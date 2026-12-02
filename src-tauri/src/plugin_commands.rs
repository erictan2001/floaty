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

/// Approve what was already on the desktop before approvals existed.
///
/// The trust model arrived after these plugins did: their folders were installed
/// without a fingerprint being recorded, so on the first launch with it every one of
/// them reads as "not approved" and its widgets stop mounting — code the user chose
/// and has been looking at for months. A plugin that has a floatie of its kind on the
/// desktop is recorded as approved once, from the files it is running from.
///
/// A folder with no floaties is left alone: that is the case where "it appeared and
/// nobody approved it" is exactly the thing worth asking about.
pub(crate) fn migrate_plugin_trust(app: &AppHandle) {
    let dir = plugins_dir(app);
    let (installed, _) = plugins::install_from(&dir);
    if installed.is_empty() {
        return;
    }
    let kinds: std::collections::HashSet<String> =
        store::with(app, |s| s.iter().map(|rec| rec.kind.clone()).collect());
    let mut settings = load_settings(app);
    let mut changed = false;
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
    if changed {
        write_settings(app, &settings);
    }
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

/// Approve an installed plugin, or take the approval back, and write it to settings.
///
/// The two answers are not symmetric: withdrawing forgets the fingerprint and always
/// succeeds, while approving needs the folder to be readable — that is the whole of what
/// an approval is, so an unreadable one is an error the user can see rather than a silent
/// no-op that looks like it worked.
fn set_approval(app: &AppHandle, id: &str, trusted: bool) -> Result<(), String> {
    let mut settings = load_settings(app);
    if trusted {
        if !remember_approval(&mut settings, &plugins_dir(app).join(id), id) {
            return Err(format!(
                "{id}'s folder could not be read, so it was not approved"
            ));
        }
    } else {
        settings.plugin_trust.remove(id);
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
    if trusted {
        // Approval is the dialog's yes. What is shown is read here, and what is approved is
        // the folder exactly as it was shown.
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
    }
    set_approval(&app, &id, trusted)?;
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

/// The plugins folder (created if missing) so the settings window can offer
/// "install by dropping a folder in here".
#[tauri::command]
pub(crate) fn floaty_plugins_dir(app: AppHandle) -> Result<String, String> {
    let dir = plugins_dir(&app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

/// Show that folder in File Explorer.
#[tauri::command]
pub(crate) fn floaty_open_plugins_dir(app: AppHandle) -> Result<(), String> {
    let dir = plugins_dir(&app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    shell_ops::reveal(&dir.to_string_lossy())
}

/// Make both windows pick up plugin changes without a restart.
///
/// The overlay and settings each cache the manifest *and* the modules they have
/// imported, so a new plugin is only real once both reload — which is why every
/// path that changes the plugins folder ends here.
pub(crate) fn reload_plugin_windows(app: &AppHandle) {
    for label in ["desktop-overlay", "settings"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.eval("location.reload()");
        }
    }
    app.emit("floaty-plugins-changed", &plugin_listing(app))
        .ok();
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

/// What a plugin may reach, in words a person can check before approving it. Built from the
/// manifest here, so the page cannot give a different account of it.
fn network_text(sources: &[String]) -> String {
    if sources.is_empty() {
        return "It declares no sources, so it cannot contact any address.".into();
    }
    let lines: Vec<String> = sources.iter().map(|s| format!("  {s}")).collect();
    format!(
        "Sources it will fetch. These are the only addresses it can contact:\n{}\nIt cannot send anything to any other address.",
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
    let mut parts = vec![format!(
        "{} v{} ({})",
        plugin.name, plugin.version, plugin.id
    )];
    if !plugin.author.is_empty() {
        parts.push(format!("by {}", plugin.author));
    }
    parts.push(network_text(&sources));
    parts.push(
        "Its code runs inside floaty's windows, so it can see and change floaties on your desktop."
            .into(),
    );
    parts.push("The approval is tied to these files: replacing them later asks again.".into());
    parts.join("\n\n")
}

/// The install dialog: what the archive is, how it compares with the copy installed, and what
/// it may reach.
fn install_text(preview: &plugin_install::ArchiveReport) -> String {
    let mut parts = vec![format!(
        "{} v{} ({})",
        preview.name, preview.version, preview.id
    )];
    if !preview.author.is_empty() {
        parts.push(format!("by {}", preview.author));
    }
    if !preview.description.is_empty() {
        parts.push(preview.description.clone());
    }
    parts.push(format!(
        "{} file(s), {} KB, plugin api v{}",
        preview.files,
        (preview.size_bytes / 1024).max(1),
        preview.api_version
    ));
    parts.push(match &preview.installed_version {
        Some(old) => format!("replaces the installed v{old} — {}", preview.relation),
        None => "not installed yet".to_string(),
    });
    if preview.relation == "downgrade" {
        parts.push("This archive is OLDER than the copy you have.".into());
    }
    parts.push(network_text(&preview.sources));
    parts.push(
        "Installing approves this plugin's code for your desktop. The approval is tied to these \
         files: replacing them later asks again."
            .into(),
    );
    parts.join("\n\n")
}

/// The digest of what is on disk at `path`: an archive file, or a folder. The install dialog
/// shows what was read, so the install must find the same bytes.
fn file_digest(path: &std::path::Path) -> Result<String, String> {
    if path.is_dir() {
        return plugin_install::folder_fingerprint(path);
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("{} could not be read: {e}", path.display()))?;
    Ok(plugin_install::sha256_hex(&bytes))
}

/// Install a plugin from a `.zip` (or from a folder the user picked).
///
/// The archive is unpacked and validated in a scratch folder before anything
/// reaches the plugins folder, so the two failures worth distinguishing — "that
/// zip is not a plugin" and "that plugin is already installed" — both arrive as
/// a message in settings instead of a folder name every later launch rejects.
#[tauri::command]
pub(crate) async fn floaty_install_plugin(
    path: String,
    app: AppHandle,
) -> Result<plugin_install::PluginInstall, String> {
    let archive = std::path::PathBuf::from(&path);
    let dir = plugins_dir(&app);
    // What is offered is read by the code that would install it, and the install goes ahead
    // only if the person says yes to that reading of that same file.
    let preview = {
        let (archive, dir) = (archive.clone(), dir.clone());
        tauri::async_runtime::spawn_blocking(move || {
            plugin_install::inspect_archive(&archive, &dir)
        })
        .await
        .map_err(|e| e.to_string())??
    };
    let seen = file_digest(&archive)?;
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
    if file_digest(&archive)? != seen {
        return Err("the archive changed while you were deciding; nothing was installed".into());
    }
    // Unpacking runs PowerShell and copies files: off the main thread, like
    // every other command that touches the disk for a second.
    let report = tauri::async_runtime::spawn_blocking(move || {
        plugin_install::install_archive(&archive, &dir, replaces)
    })
    .await
    .map_err(|e| e.to_string())??;

    // Installing from an archive *is* the approval: the dialog showed the user what
    // is in it, who wrote it, what it replaces and which version of the plugin
    // contract it wants. A folder that appears in the plugins directory by some
    // other route is unapproved and stays that way until it is approved in the
    // Plugins tab.
    {
        let mut settings = load_settings(&app);
        let recorded = remember_approval(
            &mut settings,
            &plugins_dir(&app).join(&report.id),
            &report.id,
        );
        if recorded {
            write_settings(&app, &settings);
            log_line(
                &app,
                &format!(
                    "plugins: approved {} v{} after the install report",
                    report.id, report.version
                ),
            );
        } else {
            log_line(
                &app,
                &format!(
                    "plugins: {} v{} could not be read back after the install; it stays unapproved",
                    report.id, report.version
                ),
            );
        }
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
