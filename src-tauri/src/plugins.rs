//! The plugin manifest: one descriptor per widget kind, and the only place the
//! backend keeps per-kind facts.
//!
//! The split is by *who needs the fact*:
//!
//! - **here (Rust)** — identity (`id`, `name`, `description`), geometry (default
//!   size, resizability, the per-record clamp), the data a fresh widget starts
//!   with, and whether the kind stands for something on disk (`desktop_item`).
//!   The backend owns all of it: it writes the records, computes the hit rects
//!   and answers `floaty_plugins`.
//! - **`src/widgets/plugin.ts` (TypeScript)** — behaviour only: how to mount the
//!   widget, how to describe it in settings, which settings rows it draws, and
//!   its quick-add label. It reads everything above from this manifest through
//!   `floaty_plugins` (see `src/widgets/pluginManifest.ts`), so the numbers and
//!   names exist exactly once.
//!
//! Adding a plugin therefore costs three edits: one entry here, one module in
//! `src/widgets/`, one line in the `BUILTINS` list of `src/widgets/plugin.ts`.
//! `scripts/check-plugins.mjs` (part of `npm run build`) fails when the two id
//! lists disagree, and the tests below pin the invariants of this table.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// What a widget kind needs on top of the plain contract when it stands for a
/// file, folder or shortcut on disk: where its path lives in the record data,
/// the noun the removal dialog uses, and whether it groups other items.
pub struct DesktopItem {
    /// Record key holding the path: "target" for one item, "path" for a group.
    pub path_key: &'static str,
    /// Noun for the removal dialog ("app floatie", "folder floatie", ...).
    pub noun: &'static str,
    /// True for a folder-like group of items, false for a single path.
    pub group: bool,
}

/// One widget kind, as the backend sees it.
pub struct PluginDef {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Size a fresh widget gets, and the base `size` clamps from.
    pub default_size: (f64, f64),
    pub resizable: bool,
    /// Record data a fresh widget of this kind starts with.
    pub default_data: fn() -> serde_json::Value,
    /// The range a record's own w/h is clamped to. None for a fixed-size kind.
    pub limits: Option<SizeLimits>,
    /// Set for kinds that stand for something on disk.
    pub desktop_item: Option<DesktopItem>,
    /// Quick-add button label in "+ New floatie".
    pub add_label: Option<&'static str>,
    /// Overlay placement order, lower first (see `DEFAULT_LAYOUT_PRIORITY`).
    pub layout_priority: i32,
}

impl PluginDef {
    /// The size a record of this kind occupies on screen. Kinds with a clamp
    /// read the record's own w/h, the rest are fixed.
    pub fn size(&self, data: &serde_json::Value) -> (f64, f64) {
        clamp_wh(self.default_size, data, self.size_range())
    }

    /// The size range this kind's records may take: the grip stops here and the
    /// backend clamps to it. A fixed-size kind is its default, both ways.
    pub fn size_range(&self) -> SizeLimits {
        self.limits
            .unwrap_or_else(|| SizeLimits::new(self.default_size, self.default_size))
    }

    /// Record data a fresh widget of this kind starts with.
    pub fn default_data(&self) -> serde_json::Value {
        (self.default_data)()
    }

    /// True when the kind points at a single path (a launch target) rather than
    /// a group of them.
    pub fn is_path_kind(&self) -> bool {
        matches!(&self.desktop_item, Some(d) if !d.group)
    }

    /// The frontend payload for this kind.
    pub fn info(&self, disabled: &[String]) -> PluginInfo {
        let range = self.size_range();
        PluginInfo {
            id: self.id.to_string(),
            name: self.name.to_string(),
            description: self.description.to_string(),
            enabled: !disabled.iter().any(|d| d == self.id),
            default_size: [self.default_size.0, self.default_size.1],
            min_size: [range.min.0, range.min.1],
            max_size: [range.max.0, range.max.1],
            resizable: self.resizable,
            desktop_item: self.desktop_item.as_ref().map(|d| PluginDesktopItem {
                path_key: d.path_key.to_string(),
                noun: d.noun.to_string(),
                group: d.group,
            }),
            add_label: self.add_label.map(|l| l.to_string()),
            layout_priority: self.layout_priority,
            source: "builtin".to_string(),
            entry: None,
            version: String::new(),
            author: String::new(),
            api_version: PLUGIN_API_VERSION,
            trusted: true,
            sources: Vec::new(),
            local_services: Vec::new(),
            pending_permissions: Vec::new(),
        }
    }
}

/// A record's size when its kind is not one this build knows — a store written
/// by a newer version, or a plugin that has since been removed. Such a record
/// still loads (removing a plugin must not lose the widget), it just gets a
/// neutral square.
pub const UNKNOWN_KIND_SIZE: (f64, f64) = (100.0, 100.0);

/// The size that goes with a kind, clamped from the record's own data when the
/// kind is resizable.
pub fn size(kind: &str, data: &serde_json::Value) -> (f64, f64) {
    if let Some(p) = installed(kind) {
        return p.size(data);
    }
    match find(kind) {
        Some(p) => p.size(data),
        None => UNKNOWN_KIND_SIZE,
    }
}

/// The `(min, max)` a kind's record may take, as width/height pairs. This is the
/// one owner of a kind's size limits: the backend clamps to it and the wire
/// carries it to the frontend, which sizes the resize grip from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeLimits {
    pub min: (f64, f64),
    pub max: (f64, f64),
}

impl SizeLimits {
    pub const fn new(min: (f64, f64), max: (f64, f64)) -> Self {
        Self { min, max }
    }
}

/// The record's own w/h (or `base` where it has none), clamped to `limits`.
fn clamp_wh(base: (f64, f64), data: &serde_json::Value, limits: SizeLimits) -> (f64, f64) {
    let w = data.get("w").and_then(|v| v.as_f64()).unwrap_or(base.0);
    let h = data.get("h").and_then(|v| v.as_f64()).unwrap_or(base.1);
    (
        w.clamp(limits.min.0, limits.max.0),
        h.clamp(limits.min.1, limits.max.1),
    )
}

pub const PLUGINS: &[PluginDef] = &[
    PluginDef {
        id: "note",
        name: "Note",
        description: "Sticky notes with autosave. Drag by the top bar, resize by the corner.",
        default_size: (300.0, 330.0),
        resizable: true,
        default_data: || serde_json::json!({ "text": "" }),
        limits: Some(SizeLimits::new((180.0, 140.0), (1400.0, 1400.0))),
        desktop_item: None,
        add_label: Some("+ note"),
        layout_priority: 2,
    },
    PluginDef {
        id: "clock",
        name: "Clock",
        description: "Clock plus pomodoro timer. Tap the timer to edit lengths.",
        default_size: (250.0, 330.0),
        resizable: true,
        default_data: || serde_json::json!({}),
        limits: Some(SizeLimits::new((200.0, 260.0), (1400.0, 1400.0))),
        desktop_item: None,
        add_label: Some("+ clock"),
        layout_priority: 3,
    },
    PluginDef {
        id: "app",
        name: "App launcher",
        description: "Gravity icons for real apps. Pin, drop, launch; icons group into folders.",
        default_size: (92.0, 112.0),
        resizable: false,
        default_data: || serde_json::json!({ "name": "app", "target": "" }),
        limits: None,
        desktop_item: Some(DesktopItem { path_key: "target", noun: "app floatie", group: false }),
        add_label: None,
        layout_priority: 10,
    },
    PluginDef {
        id: "file",
        name: "File",
        description: "Loose desktop files (documents, images, archives). Double-click opens them with their default app.",
        default_size: (92.0, 112.0),
        resizable: false,
        default_data: || serde_json::json!({ "name": "file", "target": "" }),
        limits: None,
        desktop_item: Some(DesktopItem { path_key: "target", noun: "file floatie", group: false }),
        add_label: None,
        layout_priority: 10,
    },
    PluginDef {
        id: "folder",
        name: "Folder",
        description: "Groups of launchers. Click to expand into a launch grid.",
        default_size: (92.0, 112.0),
        resizable: false,
        default_data: || serde_json::json!({ "name": "Folder", "items": [] }),
        limits: None,
        desktop_item: Some(DesktopItem { path_key: "path", noun: "folder floatie", group: true }),
        add_label: Some("+ folder"),
        layout_priority: 10,
    },
    PluginDef {
        id: "live2d",
        name: "Live2D",
        description: "Animated Live2D companion. Drag it around, click it for motions.",
        default_size: (300.0, 400.0),
        resizable: false,
        default_data: || serde_json::json!({ "name": "Live2D" }),
        // The zoom grows the widget box with the model (the frontend also clamps
        // it to the desktop), so the record's w/h is the source of truth.
        limits: Some(SizeLimits::new((150.0, 200.0), (900.0, 1200.0))),
        desktop_item: None,
        add_label: Some("+ live2d"),
        layout_priority: 1,
    },
    PluginDef {
        id: "visualizer",
        name: "Audio visualizer",
        description: "Spectrum bars for whatever the machine is playing (system audio, not the mic). Click it to switch bars/wave/dots.",
        default_size: (280.0, 130.0),
        resizable: true,
        default_data: || serde_json::json!({ "name": "Visualizer", "mode": "bars" }),
        limits: Some(SizeLimits::new((140.0, 70.0), (1400.0, 900.0))),
        desktop_item: None,
        add_label: Some("+ visualizer"),
        layout_priority: 5,
    },
    PluginDef {
        id: "sysmon",
        name: "System monitor",
        description: "Live CPU, 3D-GPU and RAM load with a scrolling graph. Click it to graph a different metric.",
        default_size: (250.0, 170.0),
        resizable: true,
        default_data: || serde_json::json!({ "name": "System monitor", "graph": "gpu" }),
        limits: Some(SizeLimits::new((180.0, 110.0), (900.0, 700.0))),
        desktop_item: None,
        add_label: Some("+ system monitor"),
        layout_priority: 5,
    },
];

pub fn find(kind: &str) -> Option<&'static PluginDef> {
    PLUGINS.iter().find(|p| p.id == kind)
}

/// The plugin format this build understands; `apiVersion` in `plugin.json`.
///
/// Additive: 2 adds the notification, timer and event members to the widget api,
/// and a manifest that says 1 still loads with exactly the old surface. 3 adds
/// `api.source` and the `sources` a manifest declares; 4 adds `api.style`; 5 adds
/// `api.localService` and the `localServices` a manifest declares.
/// Bumping this is how a *plugin* can tell which build it is running on.
pub const PLUGIN_API_VERSION: u32 = 5;

/// The oldest `apiVersion` still accepted.
pub const PLUGIN_API_MIN: u32 = 1;

/// Folder users drop plugins into, under the app data directory.
pub const PLUGINS_DIR_NAME: &str = "plugins";

/// Priority of the icon/folder grid: anything hand-placed sorts before it.
pub const DEFAULT_LAYOUT_PRIORITY: i32 = 10;

/// An address a plugin may ask Floaty to fetch, declared in its manifest. The page can name
/// it by `name` and never change it: the address is what the approval showed.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginSource {
    pub name: String,
    pub url: String,
    /// How often the address is fetched at most, in seconds.
    pub every_secs: u64,
}

/// One source as a person reads it in an approval: its address and how often it is fetched.
pub fn describe_source(source: &PluginSource) -> String {
    let every = source.every_secs;
    let cadence = if every.is_multiple_of(60) {
        format!("{} min", every / 60)
    } else {
        format!("{every} s")
    };
    format!("{} (every {cadence})", source.url)
}

/// A loopback service on this machine (`127.0.0.1:<port>`) a plugin may contact, declared in
/// its manifest. The page names it by `name` and never chooses the host or port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginLocalService {
    pub name: String,
    pub port: u16,
}

/// One local service as a person reads it in an approval: its name and loopback origin.
pub fn describe_local_service(service: &PluginLocalService) -> String {
    format!("{} -> http://127.0.0.1:{}", service.name, service.port)
}

/// A plugin installed by the user: the same facts as a built-in, read from
/// `<plugins dir>/<id>/plugin.json` at startup instead of compiled in. The
/// JavaScript half sits next to it as an ES module the windows import.
#[derive(Debug, Clone)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    /// The `apiVersion` the manifest declared. Always the one this build speaks,
    /// because `read_plugin` refuses anything else — kept so the settings window can
    /// say which contract a plugin was written against.
    pub api_version: u32,
    pub default_size: (f64, f64),
    pub resizable: bool,
    pub min_size: Option<(f64, f64)>,
    pub max_size: Option<(f64, f64)>,
    pub default_data: serde_json::Value,
    pub desktop_item: Option<PluginDesktopItem>,
    pub add_label: Option<String>,
    pub layout_priority: i32,
    /// The addresses this plugin may fetch (`sources` in plugin.json).
    pub sources: Vec<PluginSource>,
    /// The loopback services on this machine this plugin may contact (`localServices` in plugin.json).
    pub local_services: Vec<PluginLocalService>,
    /// Absolute path of the module the windows import.
    pub entry: std::path::PathBuf,
}

impl InstalledPlugin {
    pub fn size(&self, data: &serde_json::Value) -> (f64, f64) {
        clamp_wh(self.default_size, data, self.size_range())
    }

    /// The range this plugin's records may take. A fixed-size plugin is its default.
    pub fn size_range(&self) -> SizeLimits {
        if !self.resizable {
            return SizeLimits::new(self.default_size, self.default_size);
        }
        SizeLimits::new(
            self.min_size.unwrap_or((80.0, 60.0)),
            self.max_size.unwrap_or((2000.0, 2000.0)),
        )
    }
}

static INSTALLED: std::sync::RwLock<Vec<InstalledPlugin>> = std::sync::RwLock::new(Vec::new());

fn installed(kind: &str) -> Option<InstalledPlugin> {
    INSTALLED
        .read()
        .ok()?
        .iter()
        .find(|p| p.id == kind)
        .cloned()
}

/// The plugins the user has installed, as loaded at startup.
pub fn installed_plugins() -> Vec<InstalledPlugin> {
    INSTALLED.read().map(|g| g.clone()).unwrap_or_default()
}

pub fn exists(kind: &str) -> bool {
    find(kind).is_some() || installed(kind).is_some()
}

pub fn resizable(kind: &str) -> bool {
    if let Some(p) = installed(kind) {
        return p.resizable;
    }
    find(kind).map(|p| p.resizable).unwrap_or(false)
}

/// True when the kind points at a single path on disk (an app or a loose file).
pub fn is_path_kind(kind: &str) -> bool {
    if let Some(p) = installed(kind) {
        return matches!(&p.desktop_item, Some(d) if !d.group);
    }
    find(kind).map(|p| p.is_path_kind()).unwrap_or(false)
}

/// True when the kind stands for a folder-like group of desktop items.
pub fn is_group_kind(kind: &str) -> bool {
    if let Some(p) = installed(kind) {
        return matches!(&p.desktop_item, Some(d) if d.group);
    }
    find(kind)
        .and_then(|p| p.desktop_item.as_ref())
        .is_some_and(|d| d.group)
}

/// True when the kind stands for something on disk at all: those get the shell
/// verbs and a Recycle Bin delete.
pub fn is_desktop_item(kind: &str) -> bool {
    if let Some(p) = installed(kind) {
        return p.desktop_item.is_some();
    }
    find(kind)
        .map(|p| p.desktop_item.is_some())
        .unwrap_or(false)
}

/// The record key a desktop item keeps its path in, or None for other kinds.
pub fn path_key(kind: &str) -> Option<String> {
    if let Some(p) = installed(kind) {
        return p.desktop_item.map(|d| d.path_key);
    }
    find(kind).and_then(|p| p.desktop_item.as_ref().map(|d| d.path_key.to_string()))
}

pub fn default_data(kind: &str) -> serde_json::Value {
    if let Some(p) = installed(kind) {
        return p.default_data.clone();
    }
    find(kind)
        .map(|p| p.default_data())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Every plugin with its enabled state: built-ins in declaration order, then the
/// ones the user installed, so the settings list stays stable.
///
/// `approved` answers *only for an installed plugin*: built-ins are floaty's own code
/// and are always trusted, so it is never asked about them. Answering it means walking
/// the plugin's folder for its fingerprint, which is the caller's to pay for, not
/// something this listing does on its way out of an emit. Taking the answer as an
/// argument is what keeps the flag honest — a list cannot be built without saying where
/// trust came from, which is how `trusted: true` used to reach the windows for a plugin
/// nobody had approved.
pub fn manifest(disabled: &[String], approved: impl Fn(&str) -> bool) -> Vec<PluginInfo> {
    let mut out: Vec<PluginInfo> = PLUGINS.iter().map(|p| p.info(disabled)).collect();
    for p in installed_plugins() {
        let range = p.size_range();
        out.push(PluginInfo {
            id: p.id.clone(),
            name: p.name.clone(),
            description: p.description.clone(),
            enabled: !disabled.iter().any(|d| d == &p.id),
            default_size: [p.default_size.0, p.default_size.1],
            min_size: [range.min.0, range.min.1],
            max_size: [range.max.0, range.max.1],
            resizable: p.resizable,
            desktop_item: p.desktop_item.clone(),
            add_label: p.add_label.clone(),
            layout_priority: p.layout_priority,
            source: "installed".to_string(),
            entry: Some(p.entry.to_string_lossy().to_string()),
            version: p.version.clone(),
            author: p.author.clone(),
            api_version: p.api_version,
            trusted: approved(&p.id),
            sources: p.sources.iter().map(|s| s.name.clone()).collect(),
            local_services: p.local_services.iter().map(|s| s.name.clone()).collect(),
            pending_permissions: Vec::new(),
        });
    }
    out
}

/// Whether `id` can name a folder inside the plugins directory.
///
/// This is the shape check `uninstall` needs, and it is deliberately weaker than
/// `valid_id`: a plugin whose manifest was broken by hand is exactly the one that
/// needs removing, so its folder cannot be held to the grammar its manifest is.
/// The whole of the rule is that the name must be exactly one normal path
/// component: no separators, no `.`/`..`, and no drive prefix. Joining a name
/// that passes this can only ever address a direct child of the plugins folder.
pub(crate) fn is_plugin_folder_name(id: &str) -> bool {
    let mut parts = std::path::Path::new(id).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

/// The installer writes a plugin to `plugins/<manifest id>`, so a hand-dropped
/// folder whose name is anything else would make approval hash one folder and
/// the page import another.
fn folder_matches_id(dir: &std::path::Path, id: &str) -> bool {
    dir.file_name()
        .is_some_and(|name| name.to_string_lossy() == id)
}

/// The plugin's `id`, or why it is not usable: 2-32 characters of `a-z`, `0-9`,
/// `-` and `_`, starting with a letter or a digit, and never a built-in's.
///
/// Built-ins are refused here rather than merged over later, because a plugin
/// sharing a built-in's id would have its records read as the built-in's.
fn validate_plugin_id(json: &serde_json::Value) -> Result<String, String> {
    let id = json
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !valid_id(&id) {
        return Err(format!(
            "id {id:?} must be 2-32 chars of a-z, 0-9, '-' or '_'"
        ));
    }
    if find(&id).is_some() {
        return Err(format!("id {id:?} is a built-in plugin"));
    }
    Ok(id)
}

/// `(default, min, max)` as a plugin manifest declares them, before the kind's own rules apply.
type PluginSizes = ((f64, f64), Option<(f64, f64)>, Option<(f64, f64)>);

fn validate_plugin_sizes(json: &serde_json::Value) -> Result<PluginSizes, String> {
    let size = json.get("size").ok_or("size { w, h } is required")?;
    let w = size.get("w").and_then(|v| v.as_f64()).unwrap_or_default();
    let h = size.get("h").and_then(|v| v.as_f64()).unwrap_or_default();
    if !(60.0..=4000.0).contains(&w) || !(60.0..=4000.0).contains(&h) {
        return Err(format!("size {w}x{h} is outside 60..4000"));
    }
    let pair = |key: &str| -> Option<(f64, f64)> {
        let v = json.get(key)?;
        Some((v.get("w")?.as_f64()?, v.get("h")?.as_f64()?))
    };
    let min_size = pair("minSize");
    let max_size = pair("maxSize");
    if let Some((mw, mh)) = min_size {
        if !(1.0..=4000.0).contains(&mw) || !(1.0..=4000.0).contains(&mh) {
            return Err(format!("minSize {mw}x{mh} is outside 1..4000"));
        }
    }
    if let Some((mw, mh)) = max_size {
        if !(60.0..=4000.0).contains(&mw) || !(60.0..=4000.0).contains(&mh) {
            return Err(format!("maxSize {mw}x{mh} is outside 60..4000"));
        }
    }
    if let (Some(a), Some(b)) = (min_size, max_size) {
        if a.0 > b.0 || a.1 > b.1 {
            return Err("minSize is larger than maxSize".into());
        }
    }
    // The default has to be a size the manifest allows. `InstalledPlugin::size` clamps
    // every record to these bounds, so a `size` outside them means a fresh widget is not
    // born at the manifest's own default — silently, and in the one place a plugin author
    // would look first. A manifest that contradicts itself is not a version question, so
    // this is a refusal and not a note.
    if let Some(min) = min_size {
        if w < min.0 || h < min.1 {
            return Err(format!(
                "size {w}x{h} is smaller than minSize {}x{}",
                min.0, min.1
            ));
        }
    }
    if let Some(max) = max_size {
        if w > max.0 || h > max.1 {
            return Err(format!(
                "size {w}x{h} is larger than maxSize {}x{}",
                max.0, max.1
            ));
        }
    }
    Ok(((w, h), min_size, max_size))
}

fn validate_entry_path(
    dir: &std::path::Path,
    json: &serde_json::Value,
) -> Result<std::path::PathBuf, String> {
    let entry_rel = json
        .get("entry")
        .and_then(|v| v.as_str())
        .unwrap_or("index.js");
    let entry_rel_path = std::path::Path::new(entry_rel);
    if entry_rel_path.is_absolute()
        || entry_rel_path.components().any(|c| {
            matches!(
                c,
                std::path::Component::Prefix(_)
                    | std::path::Component::ParentDir
                    | std::path::Component::RootDir
            )
        })
    {
        return Err(format!(
            "entry {entry_rel:?} must be a relative path inside the plugin folder"
        ));
    }
    let entry = dir.join(entry_rel_path);
    if !entry.is_file() {
        return Err(format!(
            "entry {entry_rel:?} does not exist in the plugin folder"
        ));
    }
    let canon_dir = std::fs::canonicalize(dir)
        .map_err(|e| format!("plugin folder could not be resolved: {e}"))?;
    let canon_entry = std::fs::canonicalize(&entry)
        .map_err(|e| format!("entry {entry_rel:?} could not be resolved: {e}"))?;
    if !canon_entry.starts_with(&canon_dir) {
        return Err(format!(
            "entry {entry_rel:?} points outside the plugin folder"
        ));
    }
    Ok(entry)
}

/// The `desktopItem` a manifest declares, or why it is not usable.
///
/// `pathKey` is where a record of this kind keeps the path it stands for, and it defaults
/// to `"target"` — the one-item convention an app or a file follows. A *group* is not one
/// item, so it has to say where its paths live: defaulting it to `"target"` would silently
/// point the kind at a key its records never write, which is the shape of the hole the
/// countdown's date fell through on the frontend side.
fn parse_desktop_item(
    json: &serde_json::Value,
    name: &str,
) -> Result<Option<PluginDesktopItem>, String> {
    let Some(d) = json.get("desktopItem").and_then(|v| v.as_object()) else {
        return Ok(None);
    };
    let path_key = d.get("pathKey").and_then(|v| v.as_str());
    let group = d.get("group").and_then(|v| v.as_bool()).unwrap_or(false);
    if group && path_key.is_none() {
        return Err(
            "desktopItem with group: true must name its pathKey (\"target\" is the one-item \
             default, and a group's records are not one path)"
                .into(),
        );
    }
    Ok(Some(PluginDesktopItem {
        path_key: path_key.unwrap_or("target").to_string(),
        noun: d
            .get("noun")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{name} floatie")),
        group,
    }))
}

/// How `incoming` compares to what is already installed: `"new"`, `"same"`,
/// `"upgrade"`, `"downgrade"` or `"unknown"` when either version is not a version.
///
/// Numeric fields, so 1.10 is newer than 1.9 — a string compare gets that wrong, and
/// getting it wrong is how an update silently goes backwards. Anything that does not
/// parse is `"unknown"` and left for the person to judge, which is why the caller
/// shows both versions and not only a verdict.
pub fn version_relation(installed: Option<&str>, incoming: &str) -> &'static str {
    let Some(installed) = installed else {
        return "new";
    };
    let parse = |text: &str| -> Option<Vec<u64>> {
        let trimmed = text.trim().trim_start_matches('v');
        if trimmed.is_empty() {
            return None;
        }
        trimmed
            .split('.')
            .map(|part| {
                let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    None
                } else {
                    digits.parse::<u64>().ok()
                }
            })
            .collect()
    };
    let (Some(a), Some(b)) = (parse(installed), parse(incoming)) else {
        return "unknown";
    };
    if a == b {
        "same"
    } else if b > a {
        "upgrade"
    } else {
        "downgrade"
    }
}

/// Read and validate one plugin folder.
///
/// Pure: no global state, so the tests can point it at a fixture directory.
/// Everything a broken or hostile plugin could get wrong is checked here — the
/// id, the API version, the entry path staying inside the folder, the sizes.
pub fn read_plugin(dir: &std::path::Path) -> Result<InstalledPlugin, String> {
    let manifest_path = dir.join("plugin.json");
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("plugin.json unreadable: {e}"))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("plugin.json is not valid JSON: {e}"))?;

    let id = validate_plugin_id(&json)?;

    let api = json
        .get("apiVersion")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or_default();
    // A range, not an equality: the format is additive, so every older apiVersion
    // still loads with the surface it was written against, and only a *newer*
    // manifest (or a missing/garbage one) is refused.
    if !(PLUGIN_API_MIN..=PLUGIN_API_VERSION).contains(&api) {
        return Err(format!(
            "apiVersion {api} is not supported (this build speaks {PLUGIN_API_MIN}..{PLUGIN_API_VERSION})"
        ));
    }
    let name = json
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    if name.is_empty() {
        return Err("name is required".into());
    }

    let (default_size, min_size, max_size) = validate_plugin_sizes(&json)?;
    let entry = validate_entry_path(dir, &json)?;

    let default_data = json
        .get("defaultData")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !default_data.is_object() {
        return Err("defaultData must be an object".into());
    }

    let desktop_item = parse_desktop_item(&json, &name)?;
    let sources = validate_sources(&json, api)?;
    let local_services = validate_local_services(&json, api)?;

    Ok(InstalledPlugin {
        name,
        description: json
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        version: json
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        author: json
            .get("author")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        api_version: api,
        default_size,
        resizable: json
            .get("resizable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        min_size,
        max_size,
        default_data,
        desktop_item,
        add_label: json
            .get("addLabel")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        layout_priority: json
            .get("layoutPriority")
            .and_then(|v| v.as_i64())
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(DEFAULT_LAYOUT_PRIORITY),
        sources,
        local_services,
        entry,
        id,
    })
}

/// The most sources one plugin may declare.
const MAX_SOURCES: usize = 8;

/// The most local loopback services one plugin may declare.
const MAX_LOCAL_SERVICES: usize = 4;

/// Read `localServices` from a manifest: named, fixed loopback ports on `127.0.0.1`.
/// Fixed here so the page can name a service but never choose a host or port.
fn validate_local_services(
    json: &serde_json::Value,
    api: u32,
) -> Result<Vec<PluginLocalService>, String> {
    let Some(raw) = json.get("localServices") else {
        return Ok(Vec::new());
    };
    let list = raw.as_array().ok_or("localServices must be a list")?;
    if list.is_empty() {
        return Ok(Vec::new());
    }
    if api < 5 {
        return Err("localServices needs \"apiVersion\": 5".into());
    }
    if list.len() > MAX_LOCAL_SERVICES {
        return Err(format!(
            "a plugin may declare at most {MAX_LOCAL_SERVICES} local services"
        ));
    }
    let mut out: Vec<PluginLocalService> = Vec::new();
    for entry in list {
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !valid_source_name(name) {
            return Err(format!(
                "local service name {name:?} must be 1 to 32 of a-z, 0-9, '-' or '_'"
            ));
        }
        if out.iter().any(|s| s.name == name) {
            return Err(format!("local service {name} is declared twice"));
        }
        let port = entry
            .get("port")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("local service {name}: port must be a whole number"))?;
        if !(1024..=65535).contains(&port) {
            return Err(format!(
                "local service {name}: port must be in 1024..=65535"
            ));
        }
        out.push(PluginLocalService {
            name: name.to_string(),
            port: port as u16,
        });
    }
    Ok(out)
}

/// Read `sources` from a manifest: named, fixed https addresses, each with how often it may
/// be fetched. Fixed here, so the page can ask for a source by name but never choose where
/// the request goes.
fn validate_sources(json: &serde_json::Value, api: u32) -> Result<Vec<PluginSource>, String> {
    let Some(raw) = json.get("sources") else {
        return Ok(Vec::new());
    };
    let list = raw.as_array().ok_or("sources must be a list")?;
    if list.is_empty() {
        return Ok(Vec::new());
    }
    if api < 3 {
        return Err("sources needs \"apiVersion\": 3".into());
    }
    if list.len() > MAX_SOURCES {
        return Err(format!(
            "a plugin may declare at most {MAX_SOURCES} sources"
        ));
    }
    let mut out: Vec<PluginSource> = Vec::new();
    for entry in list {
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !valid_source_name(name) {
            return Err(format!(
                "source name {name:?} must be 1 to 32 of a-z, 0-9, '-' or '_'"
            ));
        }
        if out.iter().any(|s| s.name == name) {
            return Err(format!("source {name} is declared twice"));
        }
        let url = entry
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        valid_source_url(url).map_err(|why| format!("source {name}: {why}"))?;
        let every = entry
            .get("every")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("source {name}: every must be whole seconds"))?;
        if !(60..=86_400).contains(&every) {
            return Err(format!("source {name}: every must be 60 to 86400 seconds"));
        }
        out.push(PluginSource {
            name: name.to_string(),
            url: url.to_string(),
            every_secs: every,
        });
    }
    Ok(out)
}

fn valid_source_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// The rule for a source address: https, a lowercase domain name with a dot, no user name,
/// no port but 443, no fragment, no IP address and no `localhost`. What can be reached is
/// decided here; what is reached on the day is still checked by `plugin_source`.
fn valid_source_url(url: &str) -> Result<(), &'static str> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("the address must start with https://")?;
    if url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the address has spaces or control characters");
    }
    if url.contains('#') {
        return Err("the address must not have a fragment");
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err("the address must not carry a user name");
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if port.is_some_and(|p| p != "443") {
        return Err("the only port allowed is 443");
    }
    if host.starts_with('[') || host.parse::<IpAddr>().is_ok() {
        return Err("use a domain name, not an IP address");
    }
    if host != host.to_ascii_lowercase() {
        return Err("the host name must be lowercase");
    }
    let plain_domain = host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if !plain_domain {
        return Err("the host name is not a plain domain name");
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    let len = id.len();
    (2..=32).contains(&len)
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn list_plugin_dirs(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("{}: cannot create the plugins folder: {e}", dir.display()))?;
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: cannot read the plugins folder: {e}", dir.display()))?;
    let mut dirs: Vec<std::path::PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    Ok(dirs)
}

/// Load every plugin folder in `dir` (created if missing), and say what was refused.
///
/// A broken plugin is reported, never fatal: one bad folder must not cost the user
/// their desktop.
///
/// The accepted side is the plugins themselves, not a line of text about them: callers
/// that want to show one ask `labels`. It used to hand back `"countdown v1.2.0"`, so the
/// one caller that wanted the id split the string it was given — a display form standing
/// in for data, with the parse as the receipt.
/// Read installed plugins from `dir` without mutating `INSTALLED` (used by diagnostics).
pub fn scan_dir_readonly(dir: &std::path::Path) -> (Vec<InstalledPlugin>, Vec<String>) {
    let mut rejected = Vec::new();
    let mut loaded: Vec<InstalledPlugin> = Vec::new();

    let dirs = match list_plugin_dirs(dir) {
        Ok(list) => list,
        Err(err) => return (loaded, vec![err]),
    };

    for plugin_dir in dirs {
        match read_plugin(&plugin_dir) {
            Ok(plugin) => {
                if !folder_matches_id(&plugin_dir, &plugin.id) {
                    rejected.push(format!(
                        "{}: folder name does not match id {}",
                        plugin_dir
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default(),
                        plugin.id
                    ));
                    continue;
                }
                if loaded.iter().any(|p: &InstalledPlugin| p.id == plugin.id) {
                    rejected.push(format!("{}: duplicate id", plugin.id));
                    continue;
                }
                loaded.push(plugin);
            }
            Err(reason) => {
                let name = plugin_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                rejected.push(format!("{name}: {reason}"));
            }
        }
    }

    (loaded, rejected)
}

pub fn install_from(dir: &std::path::Path) -> (Vec<InstalledPlugin>, Vec<String>) {
    let (loaded, rejected) = scan_dir_readonly(dir);

    if let Ok(mut guard) = INSTALLED.write() {
        *guard = loaded.clone();
    }
    (loaded, rejected)
}

/// One installed plugin as a log line names it: `countdown v1.2.0`, or just the id
/// when its manifest declared no version.
///
/// Private to this module because `labels` is the only form anyone asks for: a
/// single name has one caller, and a caller that wanted one should not have to
/// unwrap a list to get it.
fn label(plugin: &InstalledPlugin) -> String {
    let name = if plugin.version.is_empty() {
        plugin.id.clone()
    } else {
        format!("{} v{}", plugin.id, plugin.version)
    };
    if plugin.api_version < PLUGIN_API_VERSION {
        format!(
            "{name} (apiVersion {} still loads; this build is {PLUGIN_API_VERSION})",
            plugin.api_version
        )
    } else {
        name
    }
}

/// A list of installed plugins as a log line names it: `countdown v1.2.0, note`.
///
/// This is the display form, and the only place it exists: what gets logged is derived
/// from the plugin, never something a caller had to recover from a string.
pub fn labels(plugins: &[InstalledPlugin]) -> Vec<String> {
    plugins.iter().map(label).collect()
}

/// One plugin as the windows see it, built-in or installed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Fresh-widget size, so the frontend never repeats the numbers.
    pub default_size: [f64; 2],
    /// The range a record's w/h is clamped to; the resize grip stops at `min_size`.
    pub min_size: [f64; 2],
    pub max_size: [f64; 2],
    pub resizable: bool,
    pub desktop_item: Option<PluginDesktopItem>,
    /// Quick-add button label, or null for "no button in + New floatie".
    pub add_label: Option<String>,
    pub layout_priority: i32,
    /// "builtin" or "installed".
    pub source: String,
    /// Absolute path of the module to import (installed plugins only).
    pub entry: Option<String>,
    pub version: String,
    pub author: String,
    /// The plugin contract this kind was written against.
    pub api_version: u32,
    /// Whether the user has approved this code. Built-ins always are; an installed
    /// plugin is approved when it is installed from an archive, or from the
    /// Plugins tab afterwards, and its widgets do not mount until then. Stamped by
    /// the command, because only it has the settings to compare fingerprints with.
    pub trusted: bool,
    /// The names of the sources the plugin declares. The addresses stay in Rust.
    pub sources: Vec<String>,
    /// The names of the local loopback services the plugin declares. Their ports stay in Rust.
    pub local_services: Vec<String>,
    /// Newly requested permissions blocking automatic re-approval after a plugin update.
    #[serde(default)]
    pub pending_permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDesktopItem {
    pub path_key: String,
    pub noun: String,
    pub group: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [&str; 8] = [
        "note",
        "clock",
        "app",
        "file",
        "folder",
        "live2d",
        "visualizer",
        "sysmon",
    ];

    #[test]
    fn every_kind_is_present_once() {
        for id in KINDS {
            assert!(exists(id), "plugin {id} should exist");
            let p = find(id).unwrap();
            assert_eq!(p.id, id);
            assert!(!p.name.is_empty() && !p.description.is_empty());
        }
        assert_eq!(
            PLUGINS.len(),
            KINDS.len(),
            "manifest has an unlisted plugin"
        );
        assert!(!exists("non_existent"));
    }

    #[test]
    fn desktop_items_are_the_kinds_that_live_on_disk() {
        // The ids the desktop scanner produces (kind_for_path) and the kinds the
        // shell verbs run on; this pins the coupling in one place.
        let desktop: Vec<&str> = PLUGINS
            .iter()
            .filter(|p| p.desktop_item.is_some())
            .map(|p| p.id)
            .collect();
        assert_eq!(desktop, ["app", "file", "folder"]);
        assert!(is_path_kind("app") && is_path_kind("file"));
        assert!(!is_path_kind("folder") && !is_path_kind("note"));
        assert!(is_desktop_item("folder") && !is_desktop_item("note"));
        assert_eq!(path_key("folder").as_deref(), Some("path"));
        assert_eq!(path_key("app").as_deref(), Some("target"));
        assert_eq!(path_key("note"), None);
        for p in PLUGINS.iter().filter(|p| p.desktop_item.is_some()) {
            let d = p.desktop_item.as_ref().unwrap();
            assert!(d.noun.ends_with("floatie"), "{}: odd noun {}", p.id, d.noun);
        }
    }

    #[test]
    fn sizes_are_the_defaults_and_clamp_the_record() {
        let empty = serde_json::json!({});
        for p in PLUGINS {
            assert_eq!(size(p.id, &empty), p.default_size, "{} default size", p.id);
            let (w, h) = size(p.id, &serde_json::json!({ "w": 1e9, "h": 1e9 }));
            assert_eq!(size(p.id, &serde_json::json!({ "w": w, "h": h })), (w, h));
            assert!(
                w >= 92.0 && h >= 70.0,
                "{} clamps to something usable",
                p.id
            );
        }
        assert_eq!(
            size("note", &serde_json::json!({ "w": 10.0, "h": 5000.0 })),
            (180.0, 1400.0)
        );
        assert_eq!(
            size("live2d", &serde_json::json!({ "w": 499.0, "h": 665.0 })),
            (499.0, 665.0)
        );
        assert_eq!(
            size("live2d", &serde_json::json!({ "w": 10.0, "h": 10.0 })),
            (150.0, 200.0)
        );
        // unknown kinds keep a neutral square instead of panicking
        assert_eq!(size("gone", &empty), UNKNOWN_KIND_SIZE);
        assert_eq!(default_data("gone"), serde_json::json!({}));
    }

    #[test]
    fn a_fresh_record_starts_from_the_manifest() {
        for p in PLUGINS {
            let data = default_data(p.id);
            assert!(data.is_object(), "{} default data", p.id);
            if let Some(key) = path_key(p.id) {
                // fresh app/file records carry an empty target; a folder only
                // gets its path once it is created or grouped
                let value = data.get(key).and_then(|v| v.as_str());
                assert!(
                    value.is_none_or(|v| v.is_empty()),
                    "{} starts without a path",
                    p.id
                );
            }
        }
    }

    #[test]
    fn versions_are_compared_as_numbers_not_as_text() {
        assert_eq!(version_relation(None, "1.0.0"), "new");
        assert_eq!(version_relation(Some("1.0.0"), "1.0.0"), "same");
        assert_eq!(version_relation(Some("1.0.0"), "1.10.0"), "upgrade");
        assert_eq!(version_relation(Some("1.10.0"), "1.9.0"), "downgrade");
        assert_eq!(version_relation(Some("v2"), "2.1"), "upgrade");
        assert_eq!(version_relation(Some(""), "1.0"), "unknown");
        assert_eq!(version_relation(Some("abc"), "1.0"), "unknown");
        assert_eq!(version_relation(Some("1.0"), "beta"), "unknown");
    }

    #[test]
    fn manifest_reports_the_enabled_state() {
        let disabled = vec!["live2d".to_string()];
        let info = manifest(&disabled, |_| true);
        let builtin: Vec<&PluginInfo> = info.iter().filter(|p| p.source == "builtin").collect();
        assert_eq!(builtin.len(), PLUGINS.len());
        for p in info {
            assert_eq!(p.enabled, !disabled.contains(&p.id));
            assert_eq!(p.default_size.len(), 2);
        }
        let live2d = find("live2d").unwrap();
        let payload = live2d.info(&disabled);
        assert!(!payload.enabled && payload.resizable == live2d.resizable);
        assert!(payload.desktop_item.is_none());
        let folder = find("folder").unwrap().info(&[]);
        let d = folder.desktop_item.unwrap();
        assert_eq!((d.path_key.as_str(), d.group), ("path", true));
    }

    /// The frontend reads exactly these keys (`src/widgets/pluginManifest.ts`).
    /// Renaming a field here without renaming it there used to be a silent
    /// runtime failure — the sizes would quietly fall back to 100x100.
    #[test]
    fn the_payload_carries_the_keys_the_frontend_reads() {
        let folder = serde_json::to_value(find("folder").unwrap().info(&[])).unwrap();
        assert_eq!(folder["id"], "folder");
        assert_eq!(folder["default_size"], serde_json::json!([92.0, 112.0]));
        assert_eq!(folder["resizable"], false);
        assert_eq!(folder["min_size"], folder["default_size"]);
        assert_eq!(folder["max_size"], folder["default_size"]);
        assert_eq!(folder["desktop_item"]["path_key"], "path");
        assert_eq!(folder["desktop_item"]["noun"], "folder floatie");
        assert_eq!(folder["desktop_item"]["group"], true);
        assert_eq!(folder["pending_permissions"], serde_json::json!([]));
        assert!(folder.get("defaultSize").is_none());

        let note = serde_json::to_value(find("note").unwrap().info(&["note".to_string()])).unwrap();
        assert_eq!(note["default_size"], serde_json::json!([300.0, 330.0]));
        assert_eq!(note["resizable"], true);
        assert!(note["desktop_item"].is_null());
        assert_eq!(note["enabled"], false);
        assert_eq!(note["add_label"], "+ note");
        assert_eq!(note["layout_priority"], 2);
        assert_eq!(note["min_size"], serde_json::json!([180.0, 140.0]));
        assert_eq!(note["max_size"], serde_json::json!([1400.0, 1400.0]));
        assert_eq!(note["source"], "builtin");
        assert!(note["entry"].is_null());
        assert_eq!(note["sources"], serde_json::json!([]));
        assert_eq!(note["local_services"], serde_json::json!([]));
    }

    // ---------- sources ----------

    #[test]
    fn a_source_address_must_be_a_fixed_public_https_domain() {
        for url in [
            "https://api.github.com/zen",
            "https://feeds.example.org:443/rss.xml?lang=en",
        ] {
            assert!(valid_source_url(url).is_ok(), "{url} should be accepted");
        }
        for url in [
            "http://api.example.com/",
            "https://user@api.example.com/",
            "https://API.example.com/",
            "https://localhost/x",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://example.com:8443/",
            "https://example.com/#fragment",
            "https://nodot/",
            "https://-bad.example.com/",
            "https://example .com/",
            "https:///path",
        ] {
            assert!(valid_source_url(url).is_err(), "{url} should be refused");
        }
    }

    #[test]
    fn a_source_has_a_name_a_cadence_and_a_version_that_allows_it() {
        let manifest = |sources: &str, api: u32| serde_json::json!({ "apiVersion": api, "sources": serde_json::from_str::<serde_json::Value>(sources).unwrap() });
        let good = manifest(
            r#"[{"name":"zen","url":"https://api.github.com/zen","every":300}]"#,
            3,
        );
        let parsed = validate_sources(&good, 3).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].every_secs, 300);
        assert_eq!(
            describe_source(&parsed[0]),
            "https://api.github.com/zen (every 5 min)"
        );

        let no_version = manifest(
            r#"[{"name":"zen","url":"https://api.github.com/zen","every":300}]"#,
            2,
        );
        assert!(validate_sources(&no_version, 2)
            .unwrap_err()
            .contains("\"apiVersion\": 3"));
        // an empty list uses nothing, so it asks nothing of the version
        assert!(validate_sources(&manifest("[]", 2), 2).unwrap().is_empty());

        for bad in [
            r#"[{"name":"Zen","url":"https://api.github.com/zen","every":300}]"#,
            r#"[{"name":"zen","url":"https://api.github.com/zen","every":30}]"#,
            r#"[{"name":"zen","url":"https://api.github.com/zen","every":1.5}]"#,
            r#"[{"name":"zen","url":"https://api.github.com/zen"}]"#,
            r#"[{"name":"zen","url":"https://api.github.com/zen","every":300},{"name":"zen","url":"https://api.github.com/x","every":300}]"#,
        ] {
            assert!(
                validate_sources(&manifest(bad, 3), 3).is_err(),
                "{bad} should be refused"
            );
        }
    }

    #[test]
    fn a_plugin_declares_at_most_eight_sources() {
        let entry = |i: usize| serde_json::json!({ "name": format!("s{i}"), "url": "https://api.github.com/zen", "every": 300 });
        let eight: Vec<_> = (0..8).map(entry).collect();
        let nine: Vec<_> = (0..9).map(entry).collect();
        assert_eq!(
            validate_sources(&serde_json::json!({ "sources": eight }), 3)
                .unwrap()
                .len(),
            8
        );
        assert!(validate_sources(&serde_json::json!({ "sources": nine }), 3)
            .unwrap_err()
            .contains("at most 8"));
    }

    // ---------- localServices ----------

    #[test]
    fn a_local_service_has_a_name_a_non_privileged_port_and_api_version_five() {
        let manifest = |services: &str, api: u32| {
            serde_json::json!({
                "apiVersion": api,
                "localServices": serde_json::from_str::<serde_json::Value>(services).unwrap()
            })
        };
        let good = manifest(r#"[{"name":"automous","port":7432}]"#, 5);
        let parsed = validate_local_services(&good, 5).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "automous");
        assert_eq!(parsed[0].port, 7432);
        assert_eq!(
            describe_local_service(&parsed[0]),
            "automous -> http://127.0.0.1:7432"
        );

        // Edge ports 1024 and 65535 are allowed.
        let bounds = manifest(
            r#"[{"name":"lo","port":1024},{"name":"hi","port":65535}]"#,
            5,
        );
        assert_eq!(validate_local_services(&bounds, 5).unwrap().len(), 2);

        // Older apiVersions cannot declare localServices.
        for old_api in 1..=4 {
            let err = validate_local_services(
                &manifest(r#"[{"name":"automous","port":7432}]"#, old_api),
                old_api,
            )
            .unwrap_err();
            assert!(err.contains("\"apiVersion\": 5"), "api {old_api}: {err}");
        }
        // An empty list uses nothing, so it asks nothing of the version.
        assert!(validate_local_services(&manifest("[]", 4), 4)
            .unwrap()
            .is_empty());

        for bad in [
            r#"[{"name":"Automous","port":7432}]"#,
            r#"[{"name":"","port":7432}]"#,
            r#"[{"name":"this-name-is-way-too-long-over-32-chars","port":7432}]"#,
            r#"[{"name":"bad name","port":7432}]"#,
            r#"[{"name":"automous","port":0}]"#,
            r#"[{"name":"automous","port":80}]"#,
            r#"[{"name":"automous","port":1023}]"#,
            r#"[{"name":"automous","port":65536}]"#,
            r#"[{"name":"automous","port":-1}]"#,
            r#"[{"name":"automous","port":7432.5}]"#,
            r#"[{"name":"automous","port":"7432"}]"#,
            r#"[{"name":"automous"}]"#,
            r#"[{"name":"a","port":7432},{"name":"a","port":7433}]"#,
        ] {
            assert!(
                validate_local_services(&manifest(bad, 5), 5).is_err(),
                "{bad} should be refused"
            );
        }
    }

    #[test]
    fn a_plugin_declares_at_most_four_local_services() {
        let entry = |i: usize| serde_json::json!({ "name": format!("svc{i}"), "port": 7000 + i });
        let four: Vec<_> = (0..4).map(entry).collect();
        let five: Vec<_> = (0..5).map(entry).collect();
        assert_eq!(
            validate_local_services(&serde_json::json!({ "localServices": four }), 5)
                .unwrap()
                .len(),
            4
        );
        assert!(
            validate_local_services(&serde_json::json!({ "localServices": five }), 5)
                .unwrap_err()
                .contains("at most 4")
        );
    }

    #[test]
    fn read_plugin_parses_local_services_on_api_v5() {
        let raw = r#"{
            "id": "local-demo",
            "name": "Local Demo",
            "apiVersion": 5,
            "size": { "w": 320, "h": 240 },
            "localServices": [{ "name": "automous", "port": 7432 }]
        }"#;
        let dir = fixture("local-v5", raw, Some("export default { mount() {} };"));
        let plugin = read_plugin(&dir).unwrap();
        assert_eq!(plugin.api_version, 5);
        assert_eq!(
            plugin.local_services,
            vec![PluginLocalService {
                name: "automous".into(),
                port: 7432
            }]
        );

        let v4 = raw.replace("\"apiVersion\": 5", "\"apiVersion\": 4");
        let dir_v4 = fixture("local-v4", &v4, Some("export default { mount() {} };"));
        let err = read_plugin(&dir_v4).unwrap_err();
        assert!(err.contains("\"apiVersion\": 5"), "{err}");
    }

    // ---------- user-installed plugins ----------

    struct TestDir(tempfile::TempDir);
    impl std::ops::Deref for TestDir {
        type Target = std::path::Path;
        fn deref(&self) -> &std::path::Path {
            self.0.path()
        }
    }

    fn fixture(name: &str, manifest: &str, entry: Option<&str>) -> TestDir {
        let dir = tempfile::Builder::new()
            .prefix(&format!("floaty-plugin-{name}-"))
            .tempdir()
            .unwrap();
        std::fs::write(dir.path().join("plugin.json"), manifest).unwrap();
        if let Some(source) = entry {
            std::fs::write(dir.path().join("index.js"), source).unwrap();
        }
        TestDir(dir)
    }

    const GOOD: &str = r#"{
        "id": "countdown",
        "name": "Countdown",
        "description": "Counts down to a moment.",
        "version": "1.2.0",
        "author": "someone",
        "apiVersion": 1,
        "size": { "w": 240, "h": 140 },
        "resizable": true,
        "minSize": { "w": 160, "h": 100 },
        "maxSize": { "w": 600, "h": 400 },
        "defaultData": { "seconds": 300 },
        "addLabel": "+ countdown",
        "layoutPriority": 6
    }"#;

    #[test]
    fn a_manifest_may_speak_an_older_api_version_but_not_a_newer_one() {
        // The format is additive, so an older manifest still loads — that is the
        // whole reason the range exists and the reason the bump did not break the
        // examples in `examples/plugins`.
        for version in [PLUGIN_API_MIN, PLUGIN_API_VERSION] {
            let manifest = GOOD.replace("\"apiVersion\": 1", &format!("\"apiVersion\": {version}"));
            let dir = fixture(
                &format!("api{version}"),
                &manifest,
                Some("export default {};"),
            );
            let plugin = read_plugin(&dir).unwrap_or_else(|e| panic!("apiVersion {version}: {e}"));
            assert_eq!(plugin.api_version, version);
        }
        // A newer one is refused, and the sentence says which range this build has.
        let ahead = GOOD.replace("\"apiVersion\": 1", "\"apiVersion\": 99");
        let dir = fixture("api99", &ahead, Some("export default {};"));
        let err = read_plugin(&dir).unwrap_err();
        assert!(err.contains("99"), "{err}");
        assert!(
            err.contains(&format!("{PLUGIN_API_MIN}..{PLUGIN_API_VERSION}")),
            "the refusal has to name the range: {err}"
        );
        // And a missing or zero apiVersion is not "the oldest one", it is a broken
        // manifest: reading it as v1 would let a typo skip the contract entirely.
        let none = GOOD.replace("\"apiVersion\": 1,", "");
        let dir = fixture("apinone", &none, Some("export default {};"));
        assert!(read_plugin(&dir).is_err(), "a manifest with no apiVersion");
    }

    #[test]
    fn a_valid_plugin_folder_reads_back() {
        let dir = fixture("good", GOOD, Some("export default { mount() {} };"));
        let p = read_plugin(&dir).unwrap();
        assert_eq!(p.id, "countdown");
        assert_eq!(p.name, "Countdown");
        assert_eq!(p.version, "1.2.0");
        assert_eq!(p.default_size, (240.0, 140.0));
        assert!(p.resizable);
        assert_eq!(p.min_size, Some((160.0, 100.0)));
        assert_eq!(p.default_data, serde_json::json!({ "seconds": 300 }));
        assert_eq!(p.add_label.as_deref(), Some("+ countdown"));
        assert_eq!(p.layout_priority, 6);
        assert_eq!(p.entry, dir.join("index.js"));
        assert!(p.entry.is_file());
        // the size a record gets: the stored w/h inside the clamp
        assert_eq!(p.size(&serde_json::json!({})), (240.0, 140.0));
        assert_eq!(
            p.size(&serde_json::json!({ "w": 5000.0, "h": 10.0 })),
            (600.0, 100.0)
        );
        // a fixed-size plugin ignores the record
        let fixed = fixture(
            "fixed",
            &GOOD.replace("\"resizable\": true", "\"resizable\": false"),
            Some("x"),
        );
        assert_eq!(
            read_plugin(&fixed)
                .unwrap()
                .size(&serde_json::json!({ "w": 999.0 })),
            (240.0, 140.0)
        );
    }

    #[test]
    fn broken_plugin_folders_are_rejected_with_a_reason() {
        let cases: [(&str, &str, Option<&str>, &str); 13] = [
            (
                "no-id",
                r#"{ "name": "x", "apiVersion": 1, "size": {"w":100,"h":100} }"#,
                Some("x"),
                "id",
            ),
            (
                "bad-id",
                r#"{ "id": "Bad Id", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100} }"#,
                Some("x"),
                "id",
            ),
            (
                "builtin-id",
                r#"{ "id": "note", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100} }"#,
                Some("x"),
                "built-in",
            ),
            // a *newer* apiVersion than this build speaks is the refusal; an older
            // one is not (see `a_manifest_may_speak_an_older_api_version_...`)
            (
                "new-api",
                r#"{ "id": "sample", "name": "x", "apiVersion": 99, "size": {"w":100,"h":100} }"#,
                Some("x"),
                "not supported",
            ),
            (
                "no-name",
                r#"{ "id": "sample", "apiVersion": 1, "size": {"w":100,"h":100} }"#,
                Some("x"),
                "name is required",
            ),
            (
                "no-size",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1 }"#,
                Some("x"),
                "size",
            ),
            (
                "tiny-size",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":10,"h":4000} }"#,
                Some("x"),
                "outside",
            ),
            (
                "min-over-max",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":200,"h":200}, "minSize": {"w":300,"h":100}, "maxSize": {"w":200,"h":200} }"#,
                Some("x"),
                "minSize",
            ),
            (
                "no-entry-file",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100} }"#,
                None,
                "does not exist",
            ),
            (
                "escaping-entry",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100}, "entry": "../evil.js" }"#,
                Some("x"),
                "relative path",
            ),
            (
                "bad-data",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100}, "defaultData": 7 }"#,
                Some("x"),
                "defaultData",
            ),
            // A manifest that contradicts itself: the default has to be a size the same
            // manifest allows, or a fresh widget is not born at its own declared default.
            (
                "size-under-min",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":100,"h":100}, "minSize": {"w":200,"h":200} }"#,
                Some("x"),
                "smaller than minSize",
            ),
            (
                "size-over-max",
                r#"{ "id": "sample", "name": "x", "apiVersion": 1, "size": {"w":300,"h":300}, "maxSize": {"w":200,"h":200} }"#,
                Some("x"),
                "larger than maxSize",
            ),
        ];
        for (name, manifest, entry, expected) in cases {
            let dir = fixture(name, manifest, entry);
            let err = read_plugin(&dir).expect_err(name).to_string();
            assert!(
                err.contains(expected),
                "{name}: expected {expected:?} in {err:?}"
            );
        }
    }

    #[test]
    fn a_group_desktop_item_has_to_name_its_path_key() {
        // `pathKey` defaults to "target" - the one-item convention an app or a file follows.
        // A group is not one item, so the default would silently point the kind at a key its
        // records never write. This is the shape of the hole the countdown's date fell through
        // on the frontend side (a `target` that was a moment, read as a path), closed here
        // where the manifest is parsed.
        let group = r#"{
            "id": "shelf",
            "name": "Shelf",
            "apiVersion": 2,
            "size": { "w": 200, "h": 200 },
            "desktopItem": { "group": true, "noun": "shelf floatie" }
        }"#;
        let dir = fixture(
            "group-no-key",
            group,
            Some("export default { mount() {} };"),
        );
        let err = read_plugin(&dir).unwrap_err();
        assert!(
            err.contains("pathKey"),
            "the refusal has to name the field: {err}"
        );

        // Naming one is fine, and the flag survives the read.
        let named = group.replace("\"group\": true", "\"group\": true, \"pathKey\": \"path\"");
        let dir = fixture("group-key", &named, Some("export default { mount() {} };"));
        let d = read_plugin(&dir)
            .unwrap()
            .desktop_item
            .expect("a desktop item");
        assert_eq!((d.path_key.as_str(), d.group), ("path", true));

        // And a plain item may still leave it out: "target" is what that convention means.
        let plain = group.replace("\"group\": true, ", "");
        let dir = fixture(
            "plain-no-key",
            &plain,
            Some("export default { mount() {} };"),
        );
        let d = read_plugin(&dir)
            .unwrap()
            .desktop_item
            .expect("a desktop item");
        assert_eq!((d.path_key.as_str(), d.group), ("target", false));
    }

    #[test]
    fn the_examples_validate_like_any_other_plugin() {
        // `examples/plugins/*` is what a plugin author copies, and it is not built in, so no
        // other check covers it. `scripts/check-examples.mjs` used to re-implement the manifest
        // rules in JavaScript to do it, which meant tightening a rule here changed nothing
        // there. The validator is the one rule set now: this points it at every example folder
        // in CI (`cargo test --lib`), so a manifest that install would refuse cannot sit in the
        // repo looking like the way to write one.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("examples")
            .join("plugins");
        let mut checked = 0;
        for entry in std::fs::read_dir(&root).expect("examples/plugins must exist") {
            let dir = entry.unwrap().path();
            if !dir.is_dir() {
                continue;
            }
            let plugin = read_plugin(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            // The folder name is the id: that is how an installed plugin is found again
            // (`plugins_dir/<id>`), so an example whose two disagree teaches the wrong shape.
            let folder = dir.file_name().unwrap().to_string_lossy().to_string();
            assert_eq!(plugin.id, folder, "folder name and manifest id must agree");
            assert!(plugin.entry.is_file(), "{} has no entry file", plugin.id);
            checked += 1;
        }
        assert!(checked > 0, "examples/plugins holds no example at all");
    }

    #[test]
    fn plugin_folder_names_are_exactly_one_normal_component() {
        assert!(is_plugin_folder_name("countdown"));
        assert!(is_plugin_folder_name("My-Plugin_2"));
        assert!(!is_plugin_folder_name(""));
        assert!(!is_plugin_folder_name("."));
        assert!(!is_plugin_folder_name(".."));
        assert!(!is_plugin_folder_name("a/b"));
        assert!(!is_plugin_folder_name("a\\b"));
        assert!(!is_plugin_folder_name("C:"));
        assert!(!is_plugin_folder_name("C:\\plugins\\x"));
    }

    #[test]
    fn a_plugin_folder_name_must_match_its_manifest_id() {
        assert!(folder_matches_id(
            std::path::Path::new("C:\\plugins\\countdown"),
            "countdown"
        ));
        assert!(!folder_matches_id(
            std::path::Path::new("C:\\plugins\\aaa"),
            "countdown"
        ));
    }

    #[test]
    fn install_from_keeps_the_good_folders_and_names_the_bad_ones() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("countdown")).unwrap();
        std::fs::write(root.path().join("countdown/plugin.json"), GOOD).unwrap();
        std::fs::write(root.path().join("countdown/index.js"), "export default {};").unwrap();
        std::fs::create_dir_all(root.path().join("broken")).unwrap();
        std::fs::write(root.path().join("broken/plugin.json"), "{ not json").unwrap();

        let (accepted, rejected) = install_from(root.path());
        // the data is data — an id is an id, and the line a log shows is derived from it
        assert_eq!(
            labels(&accepted),
            vec![format!(
                "countdown v1.2.0 (apiVersion 1 still loads; this build is {PLUGIN_API_VERSION})"
            )]
        );
        assert_eq!(accepted[0].id, "countdown");
        assert_eq!(accepted[0].version, "1.2.0");
        assert_eq!(rejected.len(), 1);
        assert!(rejected[0].contains("broken"), "{rejected:?}");

        // the installed plugin answers every question the backend asks a kind
        assert!(exists("countdown"));
        assert!(resizable("countdown"));
        assert_eq!(size("countdown", &serde_json::json!({})), (240.0, 140.0));
        assert_eq!(default_data("countdown")["seconds"], 300);
        assert!(!is_desktop_item("countdown") && path_key("countdown").is_none());

        let listed = manifest(&[], |_| true);
        let entry = listed.iter().find(|p| p.id == "countdown").unwrap();
        assert_eq!(entry.source, "installed");
        assert_eq!(entry.default_size, [240.0, 140.0]);
        assert_eq!(entry.version, "1.2.0");
        assert_eq!(entry.author, "someone");
        assert_eq!(entry.add_label.as_deref(), Some("+ countdown"));
        assert_eq!(entry.layout_priority, 6);
        assert!(entry.resizable);
        assert!(entry.entry.as_ref().unwrap().ends_with("index.js"));
        assert!(entry.trusted, "the caller approved it");

        // and the flag is the caller's answer, not a claim the listing makes on its own:
        // this is the shape the trust bug had — installed plugins shipped approved
        let unapproved = manifest(&[], |_| false);
        let entry = unapproved.iter().find(|p| p.id == "countdown").unwrap();
        assert!(!entry.trusted, "nobody approved this one");

        // unloading leaves the built-ins alone
        let _ = install_from(&root.path().join("empty"));
        assert!(!exists("countdown") && exists("note"));
    }
}
