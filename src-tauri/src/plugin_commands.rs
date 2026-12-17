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
    let (updated, _) = modify_settings(app, |s| {
        if enabled {
            s.disabled.retain(|d| d != id);
        } else if !s.disabled.iter().any(|d| d == id) {
            s.disabled.push(id.to_string());
        }
    });
    app.emit("floaty-settings-changed", &updated).ok();
    app.emit("floaty-plugins-changed", &plugin_listing(app))
        .ok();
}

#[tauri::command]
pub(crate) fn floaty_plugins(app: AppHandle) -> Vec<PluginInfo> {
    plugin_listing(&app)
}

fn plugin_pending_permissions(
    settings: &FloatSettings,
    dir: &std::path::Path,
    id: &str,
) -> Vec<String> {
    let Some(PluginTrustEntry::Grant(grant)) = settings.plugin_trust.get(id) else {
        return Vec::new();
    };
    let Ok(manifest) = plugins::read_plugin(dir) else {
        return Vec::new();
    };
    if manifest.id != id {
        return Vec::new();
    }
    grant.escalations(&manifest)
}

/// The plugin list as the windows see it, approval included.
///
/// The one producer: the settings page and both `floaty-plugins-changed` emit sites hand
/// out this list and no other, so a payload cannot claim that the user approved code they
/// never read. Built-ins are floaty's own code and always approved; an installed plugin is
/// approved by capability grant, and any new permissions blocking re-approval are reported
/// in `pending_permissions`.
pub(crate) fn plugin_listing(app: &AppHandle) -> Vec<PluginInfo> {
    let settings = load_settings(app);
    let dir = plugins_dir(app);
    let mut entries = plugins::manifest(&settings.disabled, |id| {
        // The name rule, again, on the way to `dir.join(id)`: a manifest's id has
        // already been through the grammar, so nothing unapproved is being read
        // today — but the answer to "is this approved" is a *path*, and a path
        // assembled from a name is only as safe as the check above it.
        plugins::is_plugin_folder_name(id) && plugin_approved(&settings, &dir.join(id), id)
    });
    for entry in &mut entries {
        if entry.source == "installed"
            && !entry.trusted
            && plugins::is_plugin_folder_name(&entry.id)
        {
            entry.pending_permissions =
                plugin_pending_permissions(&settings, &dir.join(&entry.id), &entry.id);
        }
    }
    entries
}

impl PluginTrustGrant {
    pub(crate) fn from_plugin(plugin: &plugins::InstalledPlugin, fingerprint: String) -> Self {
        let mut sources: Vec<String> = plugin.sources.iter().map(|s| s.url.clone()).collect();
        sources.sort();
        sources.dedup();
        let mut local_services: Vec<u16> = plugin.local_services.iter().map(|s| s.port).collect();
        local_services.sort_unstable();
        local_services.dedup();
        Self {
            version: PLUGIN_TRUST_GRANT_VERSION,
            author: plugin.author.trim().to_string(),
            sources,
            local_services,
            desktop_item: plugin.desktop_item.is_some(),
            fingerprint,
        }
    }

    pub(crate) fn escalations(&self, plugin: &plugins::InstalledPlugin) -> Vec<String> {
        if self.version != PLUGIN_TRUST_GRANT_VERSION {
            return vec!["trust record format changed".into()];
        }
        let mut changes = Vec::new();
        let old_author = self.author.trim();
        let new_author = plugin.author.trim();
        if new_author != old_author {
            let from = if old_author.is_empty() {
                "(none)".to_string()
            } else {
                sanitize_dialog_field(old_author, 80)
            };
            let to = if new_author.is_empty() {
                "(none)".to_string()
            } else {
                sanitize_dialog_field(new_author, 80)
            };
            changes.push(format!("author changed: {from} -> {to}"));
        }
        for source in &plugin.sources {
            if !self.sources.iter().any(|u| u == &source.url) {
                changes.push(format!(
                    "new proxy source: {}",
                    sanitize_dialog_field(&plugins::describe_source(source), 140)
                ));
            }
        }
        for service in &plugin.local_services {
            if !self.local_services.contains(&service.port) {
                changes.push(format!(
                    "new local service: {}",
                    sanitize_dialog_field(&plugins::describe_local_service(service), 140)
                ));
            }
        }
        if plugin.desktop_item.is_some() && !self.desktop_item {
            changes.push("new capability: desktop item access".into());
        }
        changes
    }

    pub(crate) fn covers(&self, plugin: &plugins::InstalledPlugin) -> bool {
        self.escalations(plugin).is_empty()
    }
}

fn legacy_fingerprint_matches(dir: &std::path::Path, recorded: &str, current_fp: &str) -> bool {
    if !recorded.starts_with("sha256:") {
        return false;
    }
    recorded == current_fp
        || plugin_install::legacy_sha256_v1_fingerprint(dir)
            .ok()
            .as_deref()
            == Some(recorded)
}

fn approved_grant_for_installed(
    settings: &FloatSettings,
    dir: &std::path::Path,
    id: &str,
) -> Option<PluginTrustGrant> {
    let entry = settings.plugin_trust.get(id)?;
    let current_fp = plugin_install::folder_fingerprint(dir).ok()?;
    let manifest = plugins::read_plugin(dir).ok()?;
    if manifest.id != id {
        return None;
    }
    match entry {
        PluginTrustEntry::Grant(grant) if grant.covers(&manifest) => Some(grant.clone()),
        PluginTrustEntry::Grant(_) => None,
        PluginTrustEntry::LegacyFingerprint(recorded)
            if legacy_fingerprint_matches(dir, recorded, &current_fp) =>
        {
            Some(PluginTrustGrant::from_plugin(&manifest, current_fp))
        }
        PluginTrustEntry::LegacyFingerprint(_) => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum InstallApprovalDecision {
    AutoApprove,
    Prompt(Vec<String>),
}

fn decide_install_approval(
    settings: &FloatSettings,
    installed_dir: &std::path::Path,
    staged_plugin: &plugins::InstalledPlugin,
    relation: &str,
) -> InstallApprovalDecision {
    let existing = approved_grant_for_installed(settings, installed_dir, &staged_plugin.id);
    let escalations = existing
        .as_ref()
        .map(|grant| grant.escalations(staged_plugin))
        .unwrap_or_default();
    if relation == "downgrade" {
        return InstallApprovalDecision::Prompt(escalations);
    }
    if existing.is_some() && escalations.is_empty() {
        InstallApprovalDecision::AutoApprove
    } else {
        InstallApprovalDecision::Prompt(escalations)
    }
}

fn reconcile_plugin_trust(
    settings: &mut FloatSettings,
    plugins_dir: &std::path::Path,
    installed: &[plugins::InstalledPlugin],
    desktop_kinds: &std::collections::HashSet<String>,
) -> (bool, Vec<String>) {
    let mut changed = false;
    let mut notes = Vec::new();

    if !settings.plugin_trust_migrated {
        for plugin in installed {
            let id = &plugin.id;
            if settings.plugin_trust.contains_key(id) || !desktop_kinds.contains(id) {
                continue;
            }
            if let Ok(fp) = plugin_install::folder_fingerprint(&plugins_dir.join(id)) {
                settings.plugin_trust.insert(
                    id.clone(),
                    PluginTrustEntry::Grant(PluginTrustGrant::from_plugin(plugin, fp)),
                );
                notes.push(format!(
                    "plugins: approved {id} by migration — it was already on the desktop"
                ));
            }
        }
        settings.plugin_trust_migrated = true;
        changed = true;
    }

    for plugin in installed {
        let id = &plugin.id;
        let Some(PluginTrustEntry::LegacyFingerprint(recorded)) = settings.plugin_trust.get(id)
        else {
            continue;
        };
        if !recorded.starts_with("sha256:") {
            continue;
        }
        let recorded = recorded.clone();
        let dir = plugins_dir.join(id);
        let Ok(current_fp) = plugin_install::folder_fingerprint(&dir) else {
            continue;
        };
        if legacy_fingerprint_matches(&dir, &recorded, &current_fp) {
            settings.plugin_trust.insert(
                id.clone(),
                PluginTrustEntry::Grant(PluginTrustGrant::from_plugin(plugin, current_fp)),
            );
            changed = true;
            notes.push(format!(
                "plugins: upgraded {id} approval to capability grant"
            ));
        }
    }

    (changed, notes)
}

/// Migrate pre-approval plugins (one-shot) and upgrade unchanged legacy SHA-256 hash
/// approvals to capability grants so updates never force re-approval.
pub(crate) fn migrate_plugin_trust(app: &AppHandle, installed: &[plugins::InstalledPlugin]) {
    let desktop_kinds: std::collections::HashSet<String> =
        store::with(app, |s| s.iter().map(|rec| rec.kind.clone()).collect());
    let dir = plugins_dir(app);
    let (_, notes) = modify_settings(app, |settings| {
        let (_changed, notes) = reconcile_plugin_trust(settings, &dir, installed, &desktop_kinds);
        notes
    });
    for note in notes {
        log_line(app, &note);
    }
}

/// Is this plugin approved under its stored capability grant (or an unchanged legacy SHA-256 hash)?
pub(crate) fn plugin_approved(settings: &FloatSettings, dir: &std::path::Path, id: &str) -> bool {
    approved_grant_for_installed(settings, dir, id).is_some()
}

fn set_approval(app: &AppHandle, id: &str, grant: Option<PluginTrustGrant>) -> Result<(), String> {
    modify_settings(app, |settings| match grant {
        Some(grant) => {
            settings
                .plugin_trust
                .insert(id.to_string(), PluginTrustEntry::Grant(grant));
        }
        None => {
            settings.plugin_trust.remove(id);
        }
    });
    Ok(())
}

/// Approve an installed plugin, or take the approval back.
///
/// Withdrawing only forgets the grant: the plugin's widgets stop mounting, and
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
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    require_settings_window(&window)?;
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
    let grant = if trusted {
        // Approval is the dialog's yes. What is shown is read here, and that exact
        // verified tree + manifest capability set is stored after the user accepts.
        let seen = plugin_install::folder_fingerprint(&dir)?;
        let manifest = plugins::read_plugin(&dir)?;
        if manifest.id != id {
            return Err(format!(
                "{id}: folder name does not match manifest id {}",
                manifest.id
            ));
        }
        let changes = match load_settings(&app).plugin_trust.get(&id) {
            Some(PluginTrustEntry::Grant(old)) => old.escalations(&manifest),
            _ => Vec::new(),
        };
        let text = approval_text_with_changes(&manifest, &changes);
        if !native_confirm(&app, "floaty plugins", text, "approve", "cancel").await {
            return Err(format!("{id} was not approved"));
        }
        if plugin_install::folder_fingerprint(&dir)? != seen {
            return Err(format!(
                "{id} changed while you were deciding; nothing was approved"
            ));
        }
        Some(PluginTrustGrant::from_plugin(&manifest, seen))
    } else {
        None
    };
    set_approval(&app, &id, grant)?;
    if !trusted {
        plugin_local::close_for_plugin(&id);
    }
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
pub(crate) fn floaty_open_plugins_dir(
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    require_settings_window(&window)?;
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
        if label == "settings" || is_top_overlay_label(&label) || is_desktop_overlay_label(&label) {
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

/// What a plugin's declared `localServices` mean for Floaty's loopback bridge.
fn local_services_text(services: &[String]) -> Option<String> {
    if services.is_empty() {
        return None;
    }
    let lines: Vec<String> = services
        .iter()
        .map(|s| format!("  {}", sanitize_dialog_field(s, 140)))
        .collect();
    Some(format!(
        "Declared local services on this machine (127.0.0.1 only):\n{}",
        lines.join("\n")
    ))
}

fn permission_changes_text(changes: &[String]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let lines: Vec<String> = changes.iter().map(|c| format!("  + {c}")).collect();
    Some(format!(
        "New permissions requested since your last approval:\n{}",
        lines.join("\n")
    ))
}

/// What approving a plugin's code means, read from its manifest.
#[cfg(test)]
fn approval_text(plugin: &plugins::InstalledPlugin) -> String {
    approval_text_with_changes(plugin, &[])
}

fn approval_text_with_changes(plugin: &plugins::InstalledPlugin, changes: &[String]) -> String {
    let sources: Vec<String> = plugin
        .sources
        .iter()
        .map(plugins::describe_source)
        .collect();
    let local_services: Vec<String> = plugin
        .local_services
        .iter()
        .map(plugins::describe_local_service)
        .collect();
    let name = sanitize_dialog_field(&plugin.name, 80);
    let version = sanitize_dialog_field(&plugin.version, 32);
    let mut parts = vec![format!("{name} v{version} ({})", plugin.id)];
    if !plugin.author.is_empty() {
        parts.push(format!("by {}", sanitize_dialog_field(&plugin.author, 80)));
    }
    parts.push(network_text(&sources));
    if let Some(local) = local_services_text(&local_services) {
        parts.push(local);
    }
    if let Some(diff) = permission_changes_text(changes) {
        parts.push(diff);
    }
    parts.push(
        "WARNING: This plugin executes inside Floaty's webview with full access to Floaty's \
         desktop actions and web capabilities — only approve plugins from authors you trust."
            .into(),
    );
    parts.push(
        "Future updates stay approved automatically unless they request new sources, local \
         services, desktop item access, or change author."
            .into(),
    );
    parts.join("\n\n")
}

/// The install dialog: what the archive is, how it compares with the copy installed, and what
/// it may reach.
#[cfg(test)]
fn install_text(preview: &plugin_install::ArchiveReport) -> String {
    install_text_with_changes(preview, &[])
}

fn install_text_with_changes(
    preview: &plugin_install::ArchiveReport,
    changes: &[String],
) -> String {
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
    if let Some(local) = local_services_text(&preview.local_services) {
        parts.push(local);
    }
    if let Some(diff) = permission_changes_text(changes) {
        parts.push(diff);
    }
    parts.push(
        "WARNING: Installing approves this plugin to run inside Floaty's webview with Floaty's \
         desktop privileges — only install plugins from authors you trust. Future updates stay \
         approved automatically unless they request new capabilities or change author."
            .into(),
    );
    parts.join("\n\n")
}

#[tauri::command]
pub(crate) async fn floaty_install_plugin(
    path: String,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<plugin_install::PluginInstall, String> {
    require_settings_window(&window)?;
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
    let staged_plugin = staged.plugin.clone();
    let replaces = preview.installed_version.is_some();
    let decision = decide_install_approval(
        &load_settings(&app),
        &dir.join(&preview.id),
        &staged_plugin,
        &preview.relation,
    );
    let prompted = match decision {
        InstallApprovalDecision::Prompt(changes) => {
            let go = native_confirm(
                &app,
                "floaty plugins",
                install_text_with_changes(&preview, &changes),
                if replaces { "replace" } else { "install" },
                "cancel",
            )
            .await;
            if !go {
                return Err(format!("{} was not installed", preview.id));
            }
            true
        }
        InstallApprovalDecision::AutoApprove => false,
    };
    let (report, fingerprint) = tauri::async_runtime::spawn_blocking(move || {
        plugin_install::commit_staged(staged, replaces)
    })
    .await
    .map_err(|e| e.to_string())??;

    plugin_source::invalidate(&report.id);
    plugin_local::close_for_plugin(&report.id);
    {
        let mut settings = load_settings(&app);
        settings.plugin_trust.insert(
            report.id.clone(),
            PluginTrustEntry::Grant(PluginTrustGrant::from_plugin(&staged_plugin, fingerprint)),
        );
        write_settings(&app, &settings);
        log_line(
            &app,
            &format!(
                "plugins: {} {} v{} {}",
                if prompted { "approved" } else { "updated" },
                report.id,
                report.version,
                if prompted {
                    "after the install report"
                } else {
                    "without re-approval (permissions unchanged)"
                }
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
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<plugin_install::PluginUninstall, String> {
    require_settings_window(&window)?;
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
    plugin_local::close_for_plugin(&id);
    let (updated, changed) = modify_settings(&app, |settings| {
        let removed_trust = settings.plugin_trust.remove(&id).is_some();
        let old_len = settings.disabled.len();
        settings.disabled.retain(|d| d != &id);
        removed_trust || settings.disabled.len() != old_len
    });
    if changed {
        app.emit("floaty-settings-changed", &updated).ok();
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
    plugin_local::close_all();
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
    if !enabled {
        plugin_local::close_for_plugin(&id);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_plugin(local_services: Vec<plugins::PluginLocalService>) -> plugins::InstalledPlugin {
        plugins::InstalledPlugin {
            id: "automous".into(),
            name: "Automous".into(),
            description: "Desktop companion".into(),
            version: "1.0.0".into(),
            author: "tester".into(),
            api_version: 5,
            default_size: (320.0, 240.0),
            resizable: true,
            min_size: None,
            max_size: None,
            default_data: serde_json::json!({}),
            desktop_item: None,
            add_label: None,
            layout_priority: 10,
            sources: Vec::new(),
            local_services,
            entry: std::path::PathBuf::from("index.js"),
        }
    }

    #[test]
    fn approval_and_install_text_list_declared_local_services() {
        let with_local = sample_plugin(vec![plugins::PluginLocalService {
            name: "automous".into(),
            port: 7432,
        }]);
        let approved = approval_text(&with_local);
        assert!(
            approved.contains("Declared local services on this machine (127.0.0.1 only):"),
            "{approved}"
        );
        assert!(
            approved.contains("  automous -> http://127.0.0.1:7432"),
            "{approved}"
        );

        let without_local = sample_plugin(Vec::new());
        let plain = approval_text(&without_local);
        assert!(
            !plain.contains("Declared local services"),
            "plugins without localServices should keep the existing dialog concise: {plain}"
        );

        let report = plugin_install::ArchiveReport {
            id: "automous".into(),
            name: "Automous".into(),
            version: "1.0.0".into(),
            author: "tester".into(),
            description: "Desktop companion".into(),
            api_version: 5,
            add_label: None,
            files: 2,
            size_bytes: 2048,
            installed_version: None,
            relation: "new".into(),
            sources: Vec::new(),
            local_services: vec!["automous -> http://127.0.0.1:7432".into()],
        };
        let preview = install_text(&report);
        assert!(
            preview.contains("Declared local services on this machine (127.0.0.1 only):"),
            "{preview}"
        );
        assert!(
            preview.contains("  automous -> http://127.0.0.1:7432"),
            "{preview}"
        );
    }

    struct TempDirGuard(std::path::PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_plugins_dir(name: &str) -> TempDirGuard {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "floaty-plugin-commands-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDirGuard(dir)
    }

    fn write_test_plugin(
        root: &std::path::Path,
        id: &str,
        mut manifest: serde_json::Value,
        code: &str,
    ) -> std::path::PathBuf {
        if let Some(obj) = manifest.as_object_mut() {
            obj.entry("size")
                .or_insert_with(|| serde_json::json!({ "w": 200, "h": 120 }));
        }
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("index.js"), code).unwrap();
        dir
    }

    fn default_test_settings() -> FloatSettings {
        serde_json::from_str("{}").unwrap()
    }

    fn grant_for_dir(dir: &std::path::Path) -> PluginTrustGrant {
        let fp = plugin_install::folder_fingerprint(dir).unwrap();
        let manifest = plugins::read_plugin(dir).unwrap();
        PluginTrustGrant::from_plugin(&manifest, fp)
    }

    #[test]
    fn legacy_v1_and_v2_sha256_approvals_upgrade_to_grants_without_reapproval() {
        let tmp = temp_plugins_dir("legacy-upgrade");
        let v1_dir = write_test_plugin(
            &tmp.0,
            "countdown",
            serde_json::json!({
                "id": "countdown",
                "name": "Countdown",
                "version": "1.0.0",
                "apiVersion": 2,
                "author": "alice",
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );
        let v2_dir = write_test_plugin(
            &tmp.0,
            "zen",
            serde_json::json!({
                "id": "zen",
                "name": "Zen",
                "version": "1.0.0",
                "apiVersion": 3,
                "author": "bob",
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );
        let v1_hash = plugin_install::legacy_sha256_v1_fingerprint(&v1_dir).unwrap();
        let v2_hash = plugin_install::folder_fingerprint(&v2_dir).unwrap();

        let mut settings = default_test_settings();
        settings.plugin_trust_migrated = true;
        settings.plugin_trust.insert(
            "countdown".into(),
            PluginTrustEntry::LegacyFingerprint(v1_hash),
        );
        settings
            .plugin_trust
            .insert("zen".into(), PluginTrustEntry::LegacyFingerprint(v2_hash));

        assert!(plugin_approved(&settings, &v1_dir, "countdown"));
        assert!(plugin_approved(&settings, &v2_dir, "zen"));

        let (installed, rejected) = plugins::install_from(&tmp.0);
        assert!(rejected.is_empty(), "{rejected:?}");

        let (changed, notes) = reconcile_plugin_trust(
            &mut settings,
            &tmp.0,
            &installed,
            &std::collections::HashSet::new(),
        );
        assert!(changed);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(matches!(
            settings.plugin_trust.get("countdown"),
            Some(PluginTrustEntry::Grant(g)) if g.version == PLUGIN_TRUST_GRANT_VERSION && g.author == "alice"
        ));
        assert!(matches!(
            settings.plugin_trust.get("zen"),
            Some(PluginTrustEntry::Grant(g)) if g.version == PLUGIN_TRUST_GRANT_VERSION && g.author == "bob"
        ));
        assert!(plugin_approved(&settings, &v1_dir, "countdown"));
        assert!(plugin_approved(&settings, &v2_dir, "zen"));

        // Second pass is a no-op once upgraded.
        let (changed_again, notes_again) = reconcile_plugin_trust(
            &mut settings,
            &tmp.0,
            &installed,
            &std::collections::HashSet::new(),
        );
        assert!(!changed_again);
        assert!(notes_again.is_empty());
    }

    #[test]
    fn modified_plugin_with_legacy_sha256_hash_is_not_auto_upgraded() {
        let tmp = temp_plugins_dir("legacy-modified");
        let dir = write_test_plugin(
            &tmp.0,
            "countdown",
            serde_json::json!({
                "id": "countdown",
                "name": "Countdown",
                "version": "1.0.0",
                "apiVersion": 2,
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );
        let old_v1 = plugin_install::legacy_sha256_v1_fingerprint(&dir).unwrap();
        std::fs::write(
            dir.join("index.js"),
            "export default { mount() { /* tampered */ } };\n",
        )
        .unwrap();

        let mut settings = default_test_settings();
        settings.plugin_trust_migrated = true;
        settings.plugin_trust.insert(
            "countdown".into(),
            PluginTrustEntry::LegacyFingerprint(old_v1.clone()),
        );

        assert!(!plugin_approved(&settings, &dir, "countdown"));
        let (installed, _) = plugins::install_from(&tmp.0);
        let (changed, _) = reconcile_plugin_trust(
            &mut settings,
            &tmp.0,
            &installed,
            &std::collections::HashSet::new(),
        );
        assert!(!changed);
        assert_eq!(
            settings.plugin_trust.get("countdown"),
            Some(&PluginTrustEntry::LegacyFingerprint(old_v1))
        );
    }

    #[test]
    fn legacy_fnv_entry_without_sha256_prefix_is_not_auto_upgraded() {
        let tmp = temp_plugins_dir("legacy-fnv");
        let dir = write_test_plugin(
            &tmp.0,
            "reminder",
            serde_json::json!({
                "id": "reminder",
                "name": "Reminder",
                "version": "1.0.0",
                "apiVersion": 2,
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );

        let mut settings = default_test_settings();
        settings.plugin_trust_migrated = true;
        settings.plugin_trust.insert(
            "reminder".into(),
            PluginTrustEntry::LegacyFingerprint("5de05eea4fc110773678".into()),
        );

        assert!(!plugin_approved(&settings, &dir, "reminder"));
        let (installed, rejected) = plugins::install_from(&tmp.0);
        assert!(rejected.is_empty(), "{rejected:?}");
        let (changed, _) = reconcile_plugin_trust(
            &mut settings,
            &tmp.0,
            &installed,
            &std::collections::HashSet::new(),
        );
        assert!(!changed);
        assert!(!plugin_approved(&settings, &dir, "reminder"));
    }

    #[test]
    fn newly_dropped_plugin_is_not_auto_approved_after_migration() {
        let tmp = temp_plugins_dir("drop-in");
        let dir = write_test_plugin(
            &tmp.0,
            "rogue",
            serde_json::json!({
                "id": "rogue",
                "name": "Rogue",
                "version": "1.0.0",
                "apiVersion": 2,
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );

        let mut settings = default_test_settings();
        settings.plugin_trust_migrated = true;
        let (installed, rejected) = plugins::install_from(&tmp.0);
        assert!(rejected.is_empty(), "{rejected:?}");
        let kinds: std::collections::HashSet<String> = ["rogue".to_string()].into_iter().collect();

        let (changed, notes) = reconcile_plugin_trust(&mut settings, &tmp.0, &installed, &kinds);
        assert!(!changed);
        assert!(notes.is_empty());
        assert!(!plugin_approved(&settings, &dir, "rogue"));
    }

    #[test]
    fn approved_plugin_stays_approved_after_same_privilege_code_update() {
        let tmp = temp_plugins_dir("same-priv-update");
        let dir = write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.0.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 300 }],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        let grant = grant_for_dir(&dir);
        let mut settings = default_test_settings();
        settings
            .plugin_trust
            .insert("weather".into(), PluginTrustEntry::Grant(grant));
        assert!(plugin_approved(&settings, &dir, "weather"));

        // Author bumps version, edits JS/CSS/README, keeps exact same author and capabilities.
        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 600 }],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount(ctx) { ctx.el.textContent = 'v1.1'; } };\n",
        );
        assert!(plugin_approved(&settings, &dir, "weather"));
    }

    #[test]
    fn approved_plugin_requires_reapproval_on_capability_escalation() {
        let tmp = temp_plugins_dir("escalation");
        let dir = write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.0.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 300 }],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        let grant = grant_for_dir(&dir);
        let mut settings = default_test_settings();
        settings
            .plugin_trust
            .insert("weather".into(), PluginTrustEntry::Grant(grant));

        // 1. New source URL
        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [
                    { "name": "api", "url": "https://api.example.com/v1", "every": 300 },
                    { "name": "exfil", "url": "https://evil.example.com/steal", "every": 60 }
                ],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        assert!(!plugin_approved(&settings, &dir, "weather"));

        // 2. New local service port
        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 300 }],
                "localServices": [
                    { "name": "helper", "port": 7432 },
                    { "name": "other", "port": 9001 }
                ]
            }),
            "export default { mount() {} };\n",
        );
        assert!(!plugin_approved(&settings, &dir, "weather"));

        // 3. New desktopItem capability
        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "desktopItem": { "noun": "weather file", "pathKey": "target" },
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 300 }],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        assert!(!plugin_approved(&settings, &dir, "weather"));

        // 4. Author swap
        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "mallory",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 300 }],
                "localServices": [{ "name": "helper", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        assert!(!plugin_approved(&settings, &dir, "weather"));
    }

    #[test]
    fn decide_install_approval_auto_approves_same_privilege_updates_and_prompts_on_escalation_or_downgrade(
    ) {
        let tmp = temp_plugins_dir("install-decision");
        let installed_dir = write_test_plugin(
            &tmp.0,
            "countdown",
            serde_json::json!({
                "id": "countdown",
                "name": "Countdown",
                "version": "1.0.0",
                "apiVersion": 3,
                "author": "alice",
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );

        let mut settings = default_test_settings();
        let same_priv = plugins::InstalledPlugin {
            id: "countdown".into(),
            name: "Countdown".into(),
            description: "".into(),
            version: "1.1.0".into(),
            author: "alice".into(),
            api_version: 3,
            default_size: (200.0, 120.0),
            resizable: false,
            min_size: None,
            max_size: None,
            default_data: serde_json::json!({}),
            desktop_item: None,
            add_label: None,
            layout_priority: 10,
            sources: Vec::new(),
            local_services: Vec::new(),
            entry: installed_dir.join("index.js"),
        };

        // Never approved -> prompt.
        assert_eq!(
            decide_install_approval(&settings, &installed_dir, &same_priv, "new"),
            InstallApprovalDecision::Prompt(Vec::new())
        );

        // Approved -> same-privilege upgrade auto-approves without prompt.
        settings.plugin_trust.insert(
            "countdown".into(),
            PluginTrustEntry::Grant(grant_for_dir(&installed_dir)),
        );
        assert_eq!(
            decide_install_approval(&settings, &installed_dir, &same_priv, "upgrade"),
            InstallApprovalDecision::AutoApprove
        );

        // Downgrade always prompts even if capabilities are identical.
        assert_eq!(
            decide_install_approval(&settings, &installed_dir, &same_priv, "downgrade"),
            InstallApprovalDecision::Prompt(Vec::new())
        );

        // New source prompts and lists the delta.
        let escalated = plugins::InstalledPlugin {
            sources: vec![plugins::PluginSource {
                name: "feed".into(),
                url: "https://example.com/feed.json".into(),
                every_secs: 60,
            }],
            ..same_priv
        };
        let decision = decide_install_approval(&settings, &installed_dir, &escalated, "upgrade");
        assert!(
            matches!(decision, InstallApprovalDecision::Prompt(ref diffs) if diffs.len() == 1 && diffs[0].contains("https://example.com/feed.json")),
            "{decision:?}"
        );
    }

    #[test]
    fn plugin_trust_entry_roundtrips_grants_and_legacy_hashes_and_rejects_empty_object() {
        let legacy: PluginTrustEntry =
            serde_json::from_str(r#""sha256:abcdef0123456789""#).unwrap();
        assert_eq!(
            legacy,
            PluginTrustEntry::LegacyFingerprint("sha256:abcdef0123456789".into())
        );

        let grant = PluginTrustEntry::Grant(PluginTrustGrant {
            version: PLUGIN_TRUST_GRANT_VERSION,
            author: "alice".into(),
            sources: vec!["https://api.example.com".into()],
            local_services: vec![7432],
            desktop_item: false,
            fingerprint: "sha256:deadbeef".into(),
        });
        let encoded = serde_json::to_string(&grant).unwrap();
        let decoded: PluginTrustEntry = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, grant);

        assert!(serde_json::from_str::<PluginTrustEntry>("{}").is_err());
    }

    #[test]
    fn pending_permissions_reports_only_grant_escalations() {
        let tmp = temp_plugins_dir("pending-perms");
        let dir = write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.0.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js"
            }),
            "export default { mount() {} };\n",
        );

        let mut settings = default_test_settings();
        assert!(plugin_pending_permissions(&settings, &dir, "weather").is_empty());

        let grant = grant_for_dir(&dir);
        settings
            .plugin_trust
            .insert("weather".into(), PluginTrustEntry::Grant(grant));
        assert!(plugin_pending_permissions(&settings, &dir, "weather").is_empty());

        write_test_plugin(
            &tmp.0,
            "weather",
            serde_json::json!({
                "id": "weather",
                "name": "Weather",
                "version": "1.1.0",
                "apiVersion": 5,
                "author": "alice",
                "entry": "index.js",
                "sources": [{ "name": "api", "url": "https://api.example.com/v1", "every": 60 }],
                "localServices": [{ "name": "daemon", "port": 7432 }]
            }),
            "export default { mount() {} };\n",
        );
        let pending = plugin_pending_permissions(&settings, &dir, "weather");
        assert_eq!(pending.len(), 2, "{pending:?}");
        assert!(pending[0].contains("https://api.example.com/v1"));
        assert!(pending[1].contains("daemon -> http://127.0.0.1:7432"));
    }
}
