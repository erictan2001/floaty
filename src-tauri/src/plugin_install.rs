//! Installing a plugin from an archive.
//!
//! A plugin is a folder, and until now getting one onto a desktop meant copying
//! that folder into `%APPDATA%\com.floaty.app\plugins` by hand — which is fine
//! for an author and awkward for everyone the author sends it to. This is the
//! other half: take a `.zip` (or a folder that is already on disk), unpack it
//! into a scratch directory, *validate it there*, and only then move it into the
//! plugins folder.
//!
//! Two rules do the work:
//!
//! - **Nothing lands in the plugins folder unvalidated.** A zip that turns out
//!   not to be a plugin costs a sentence in settings, rather than a folder name
//!   every later launch reports as rejected.
//! - **Replacing a plugin is a move, not a delete-then-write.** The installed
//!   copy is moved aside first and only dropped once the new one is in place, so
//!   a failure halfway through leaves the user with the plugin they had.

use crate::plugins::read_plugin;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

type FileStamp = (String, u64, i128);
type FingerprintEntry = (Vec<FileStamp>, String);
static FP_CACHE: LazyLock<Mutex<HashMap<PathBuf, FingerprintEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

/// A fingerprint of everything in a plugin folder: the sorted relative paths and
/// their length-framed bytes, hashed with SHA-256 and returned as `sha256:<64 lowercase hex>`.
///
/// SHA-256 rather than the 64-bit FNV-1a the icon store uses: a plugin approval is
/// a trust decision, and a 64-bit hash can be collided by someone who controls the
/// folder's contents. Length-prefixing `rel` and `file_len` prevents boundary collisions
/// between filenames and contents, and streaming 64 KiB chunks avoids buffering an entire
/// plugin folder in RAM.
fn collect_stamps(dir: &Path) -> Result<Vec<FileStamp>, String> {
    let mut paths = Vec::new();
    collect_files(dir, &mut paths)?;
    paths.sort();

    let mut stamps: Vec<FileStamp> = Vec::with_capacity(paths.len());
    for rel in &paths {
        let meta = std::fs::symlink_metadata(dir.join(rel))
            .map_err(|e| format!("{rel} could not be read: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("{rel} is a link; plugins are files"));
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        stamps.push((rel.clone(), meta.len(), mtime));
    }
    Ok(stamps)
}

fn hash_stamps(dir: &Path, stamps: &[FileStamp], length_framed: bool) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    for (rel, expected_len, _) in stamps {
        let mut file = std::fs::File::open(dir.join(rel))
            .map_err(|e| format!("{rel} could not be read: {e}"))?;
        if length_framed {
            hasher.update((rel.len() as u64).to_le_bytes());
            hasher.update(rel.as_bytes());
            hasher.update(expected_len.to_le_bytes());
        } else {
            hasher.update(rel.as_bytes());
            hasher.update([0u8]);
        }
        let mut read_len = 0u64;
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("{rel} could not be read: {e}"))?;
            if n == 0 {
                break;
            }
            read_len += n as u64;
            hasher.update(&buf[..n]);
        }
        if read_len != *expected_len {
            return Err(format!("{rel} changed while fingerprinting"));
        }
        if !length_framed {
            hasher.update([0xffu8]);
        }
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("sha256:{hex}"))
}

pub fn folder_fingerprint(dir: &Path) -> Result<String, String> {
    let stamps = collect_stamps(dir)?;

    if let Some((cached_stamps, cached_fp)) =
        FP_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(dir)
    {
        if *cached_stamps == stamps {
            return Ok(cached_fp.clone());
        }
    }

    let fp = hash_stamps(dir, &stamps, true)?;
    FP_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(dir.to_path_buf(), (stamps, fp.clone()));
    Ok(fp)
}

/// Pre-`152236d` (Floaty <= 0.3.2) delimiter-framed SHA-256 fingerprint (`rel\0bytes\xff`),
/// used only to upgrade unchanged legacy approvals without forcing re-approval.
pub fn legacy_sha256_v1_fingerprint(dir: &Path) -> Result<String, String> {
    let stamps = collect_stamps(dir)?;
    hash_stamps(dir, &stamps, false)
}

/// Lowercase hex SHA-256 of `bytes` (64 characters).
#[cfg(test)]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What an install did, so settings can say it rather than guess.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInstall {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Files written into the plugins folder.
    pub files: usize,
    /// True when an earlier copy of this plugin was replaced.
    pub replaced: bool,
}

// Files written by plugin tree operations.

/// Relative paths of every file under `dir`, one level or many.
fn collect_files(dir: &Path, into: &mut Vec<String>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("{} could not be read: {e}", dir.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let rel = entry.file_name().to_string_lossy().to_string();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        // A junction is a symlink to Rust, and `walk`/`copy_dir` already refuse
        // one: a fingerprint that skipped it would approve a folder whose real
        // code lives somewhere else, outside the hash.
        if kind.is_symlink() {
            return Err(format!(
                "{} is a link; plugins are files",
                entry.path().display()
            ));
        }
        if kind.is_dir() {
            let nested = dir.join(&rel);
            let mut inner = Vec::new();
            collect_files(&nested, &mut inner)?;
            into.extend(inner.into_iter().map(|p| format!("{rel}/{p}")));
        } else if kind.is_file() {
            into.push(rel);
        }
    }
    Ok(())
}

/// What an archive holds, before anything is installed.
///
/// Every field here exists because a person is about to say yes or no to it: what
/// it is, which contract it was written against, how much of it there is, and how
/// its version compares to the copy already installed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveReport {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// The plugin contract the archive declares.
    pub api_version: u32,
    pub add_label: Option<String>,
    /// Files and bytes the install would write.
    pub files: usize,
    pub size_bytes: u64,
    /// The version already installed, when there is one.
    pub installed_version: Option<String>,
    /// `new`, `same`, `upgrade`, `downgrade` or `unknown` — see
    /// `plugins::version_relation`. Shown next to both versions, never alone.
    pub relation: String,
    /// The addresses the plugin may fetch, as the approval shows them.
    pub sources: Vec<String>,
    /// The local loopback services the plugin may contact, as the approval shows them.
    pub local_services: Vec<String>,
}

/// What an uninstall did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginUninstall {
    pub id: String,
    pub files: usize,
    /// Where the folder went. The Recycle Bin, so this is reversible.
    pub recycled_to: String,
}

/// A plugin folder is small: a manifest and a module, plus maybe some art.
/// Anything past this is not a widget, and unpacking it is not our business.
const MAX_FILES: usize = 4000;
const MAX_BYTES: u64 = 128 * 1024 * 1024;

/// A staged plugin archive ready to be inspected and then atomically committed.
/// Drops its temporary scratch directory automatically if never committed.
pub struct StagedArchive {
    pub report: ArchiveReport,
    pub plugin: crate::plugins::InstalledPlugin,
    pub fingerprint: String,
    scratch: PathBuf,
    staged_dir: PathBuf,
    plugins_dir: PathBuf,
    files: usize,
    committed: bool,
}

impl Drop for StagedArchive {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_dir_all(&self.scratch);
        }
    }
}

/// Unpack and validate `archive` once into an isolated scratch folder, computing
/// its fingerprint from the exact staged tree that `commit_staged` will move into place.
pub fn stage_archive(archive: &Path, plugins_dir: &Path) -> Result<StagedArchive, String> {
    if !archive.exists() {
        return Err(format!("{} does not exist", archive.display()));
    }
    let scratch = scratch_dir()?;
    let res = (|| -> Result<StagedArchive, String> {
        let found = unpack(archive, &scratch)?;
        let plugin = read_plugin(&found)?;
        let staged_dir = scratch.join(format!("{}.ready", plugin.id));
        let (files, size_bytes) = copy_dir_measured(&found, &staged_dir)?;
        let fingerprint = folder_fingerprint(&staged_dir)?;
        let installed = plugins_dir.join(&plugin.id);
        let installed_version = if installed.is_dir() {
            read_plugin(&installed).ok().map(|p| p.version)
        } else {
            None
        };
        let report = ArchiveReport {
            relation: crate::plugins::version_relation(
                installed_version.as_deref(),
                &plugin.version,
            )
            .to_string(),
            installed_version,
            sources: plugin
                .sources
                .iter()
                .map(crate::plugins::describe_source)
                .collect(),
            local_services: plugin
                .local_services
                .iter()
                .map(crate::plugins::describe_local_service)
                .collect(),
            id: plugin.id.clone(),
            name: plugin.name.clone(),
            version: plugin.version.clone(),
            author: plugin.author.clone(),
            description: plugin.description.clone(),
            api_version: plugin.api_version,
            add_label: plugin.add_label.clone(),
            files,
            size_bytes,
        };
        Ok(StagedArchive {
            report,
            plugin,
            fingerprint,
            scratch: scratch.clone(),
            staged_dir,
            plugins_dir: plugins_dir.to_path_buf(),
            files,
            committed: false,
        })
    })();
    if res.is_err() {
        let _ = std::fs::remove_dir_all(&scratch);
    }
    res
}

/// Move a previously staged and verified plugin into `plugins_dir`, returning
/// the install report and the exact fingerprint of the approved files.
pub fn commit_staged(
    mut staged: StagedArchive,
    replace: bool,
) -> Result<(PluginInstall, String), String> {
    let id = staged.report.id.clone();
    let dest = staged.plugins_dir.join(&id);
    std::fs::create_dir_all(&staged.plugins_dir)
        .map_err(|e| format!("cannot use the plugins folder: {e}"))?;
    let backup = staged.scratch.join(format!("{id}.old"));
    let had_previous = dest.exists();
    if had_previous {
        if !replace {
            return Err(format!(
                "{} is already installed{} — the archive holds v{}; install it again to replace that copy",
                id,
                installed_version(&dest),
                if staged.report.version.is_empty() {
                    "?"
                } else {
                    &staged.report.version
                }
            ));
        }
        move_dir(&dest, &backup)?;
    }

    if let Err(err) = move_dir(&staged.staged_dir, &dest) {
        if had_previous {
            let _ = std::fs::remove_dir_all(&dest);
            let _ = move_dir(&backup, &dest);
        }
        return Err(err);
    }
    if had_previous {
        let _ = std::fs::remove_dir_all(&backup);
    }
    FP_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&dest);
    let report = PluginInstall {
        id,
        name: staged.report.name.clone(),
        version: staged.report.version.clone(),
        files: staged.files,
        replaced: had_previous,
    };
    let fp = staged.fingerprint.clone();
    staged.committed = true;
    let _ = std::fs::remove_dir_all(&staged.scratch);
    Ok((report, fp))
}

/// Install the plugin in `archive` into `plugins_dir`.
#[cfg(test)]
pub fn install_archive(
    archive: &Path,
    plugins_dir: &Path,
    replace: bool,
) -> Result<PluginInstall, String> {
    let staged = stage_archive(archive, plugins_dir)?;
    let (report, _) = commit_staged(staged, replace)?;
    Ok(report)
}

/// The version of the copy already on disk, for the "already installed" message.
fn installed_version(dir: &Path) -> String {
    match read_plugin(dir) {
        Ok(p) if !p.version.is_empty() => format!(" (v{})", p.version),
        _ => String::new(),
    }
}

/// Read an archive without installing it: what is in it, and how it compares to
/// what is already there.
///
/// Same unpacking and validation as an install, into the same scratch folder, and
/// then it is thrown away — so "is this the plugin I think it is?" is answered by
/// the code that would install it rather than by a second, weaker parser.
#[cfg(test)]
pub fn inspect_archive(archive: &Path, plugins_dir: &Path) -> Result<ArchiveReport, String> {
    let staged = stage_archive(archive, plugins_dir)?;
    Ok(staged.report.clone())
}

/// Take a plugin off the desktop: its folder goes to the Recycle Bin.
///
/// The manifest is *not* validated first, on purpose: a plugin whose `plugin.json`
/// was broken by hand is exactly the one that needs removing, and refusing because
/// it no longer parses would leave it there for ever.
///
/// The widgets of that kind are the caller's business — this owns the folder, and
/// nothing else. A plugin's folder is never deleted outright: it is somebody's work
/// and it is in the Recycle Bin if they want it back.
pub fn uninstall(id: &str, plugins_dir: &Path) -> Result<PluginUninstall, String> {
    // The name rule is `plugins::is_plugin_folder_name`, not this module's: it is the
    // same question the installer answers when it writes `plugins_dir/<id>`, and it is
    // deliberately weaker than the manifest's id grammar (see that function).
    if !crate::plugins::is_plugin_folder_name(id) {
        return Err(format!("'{id}' is not a plugin id"));
    }
    // `plugins::exists` is "built-in *or* installed", which is the wrong question
    // here: the whole point is to remove something that is installed.
    if crate::plugins::find(id).is_some() {
        return Err(format!("{id} is one of floaty's own widgets"));
    }
    let dir = plugins_dir.join(id);
    if !dir.is_dir() {
        return Err(format!("{id} is not installed"));
    }
    let (files, _) = tree_size(&dir).unwrap_or((0, 0));
    crate::shell_ops::recycle(&dir)?;
    // The caller's message says the folder can be restored from the bin; on a machine
    // whose bin is unavailable the shell deleted it instead, so the message over there
    // must not promise a restore that cannot happen.
    Ok(PluginUninstall {
        id: id.to_string(),
        files,
        recycled_to: dir.to_string_lossy().to_string(),
    })
}

/// How many files and bytes a folder holds. Refuses links, like everything else
/// that walks an archive: a plugin is files.
fn tree_size(dir: &Path) -> Result<(usize, u64), String> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    for path in walk(dir)? {
        let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.is_file() {
            files += 1;
            bytes += meta.len();
        }
    }
    Ok((files, bytes))
}

/// The plugin folder inside `archive`: a folder taken as it is, or a zip unpacked
/// into `scratch`, and then the folder holding `plugin.json` inside it.
///
/// Shared by installing and inspecting so that what a dry run reports is what an
/// install would do — a second, weaker parser for the preview is how a confirm
/// dialog ends up describing something other than what lands.
fn unpack(archive: &Path, scratch: &Path) -> Result<PathBuf, String> {
    let source = if archive.is_dir() {
        archive.to_path_buf()
    } else {
        let unpacked = scratch.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
        extract_zip(archive, &unpacked)?;
        unpacked
    };
    find_plugin_dir(&source)
}

/// The folder inside an unpacked archive that holds `plugin.json`: the root
/// itself, or one level down (the usual case — a zip of a folder).
fn find_plugin_dir(root: &Path) -> Result<PathBuf, String> {
    if root.join("plugin.json").is_file() {
        return Ok(root.to_path_buf());
    }
    let mut found: Vec<PathBuf> = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() && path.join("plugin.json").is_file() {
            found.push(path);
        }
    }
    match found.len() {
        0 => Err("no plugin.json in the archive (or in a folder directly inside it)".to_string()),
        1 => Ok(found.remove(0)),
        n => Err(format!(
            "the archive holds {n} plugins — install them one at a time ({})",
            found
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Unpack a zip with pure-Rust `zip::ZipArchive`, validating entry names,
/// rejecting symlinks, and enforcing cumulative file-count and byte budgets while streaming
/// so a zip bomb aborts before exhausting disk space.
fn extract_zip(zip_path: &Path, into: &Path) -> Result<(), String> {
    let extension = zip_path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if extension != "zip" {
        return Err(format!(
            "{} is not a .zip (a plugin archive is a zip of the plugin folder)",
            zip_path.display()
        ));
    }

    let file = std::fs::File::open(zip_path).map_err(|e| format!("could not open archive: {e}"))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("the archive could not be unpacked: {e}"))?;
    let canon_into = std::fs::canonicalize(into).map_err(|e| e.to_string())?;
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("the archive could not be unpacked: {e}"))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            return Err(format!(
                "the archive contains a symlink ({}), which plugins cannot ship",
                entry.name()
            ));
        }
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("the archive contains an unsafe path ({})", entry.name()))?;
        if rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::Prefix(_)
                    | std::path::Component::RootDir
                    | std::path::Component::ParentDir
            )
        }) {
            return Err(format!(
                "the archive tried to write outside itself ({})",
                entry.name()
            ));
        }
        let dest = into.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            let canon = std::fs::canonicalize(&dest).map_err(|e| e.to_string())?;
            if !canon.starts_with(&canon_into) {
                return Err(format!(
                    "the archive tried to write outside itself ({})",
                    entry.name()
                ));
            }
            continue;
        }

        total_files += 1;
        if total_files > MAX_FILES {
            return Err(format!("the archive has more than {MAX_FILES} files"));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            let canon_parent = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
            if !canon_parent.starts_with(&canon_into) {
                return Err(format!(
                    "the archive tried to write outside itself ({})",
                    entry.name()
                ));
            }
        }
        let remaining = MAX_BYTES.saturating_sub(total_bytes);
        let mut bounded = entry.take(remaining.saturating_add(1));
        let mut out =
            std::fs::File::create(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let written = std::io::copy(&mut bounded, &mut out)
            .map_err(|e| format!("unpacking {} failed: {e}", dest.display()))?;
        total_bytes = total_bytes.saturating_add(written);
        if total_bytes > MAX_BYTES {
            return Err(format!(
                "the archive exceeds the {} MiB size limit",
                MAX_BYTES / (1024 * 1024)
            ));
        }
    }
    Ok(())
}

/// Every path under `root`, files and directories, without following links.
fn walk(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut queue = vec![root.to_path_buf()];
    while let Some(dir) = queue.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let meta =
                std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "the archive contains a link ({}), which a plugin has no business shipping",
                    path.display()
                ));
            }
            if meta.is_dir() {
                queue.push(path.clone());
            }
            out.push(path);
        }
    }
    Ok(out)
}

/// Copy a directory tree while tracking total files and bytes cumulatively across all subdirs.
fn copy_dir_measured(src: &Path, dst: &Path) -> Result<(usize, u64), String> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    copy_dir_inner(src, dst, &mut files, &mut bytes)?;
    Ok((files, bytes))
}

fn copy_dir(src: &Path, dst: &Path) -> Result<usize, String> {
    Ok(copy_dir_measured(src, dst)?.0)
}

fn copy_dir_inner(
    src: &Path,
    dst: &Path,
    files: &mut usize,
    bytes: &mut u64,
) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let meta =
            std::fs::symlink_metadata(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("{} is a link; plugins are files", from.display()));
        }
        if meta.is_dir() {
            copy_dir_inner(&from, &to, files, bytes)?;
        } else {
            *bytes = bytes.saturating_add(meta.len());
            if *bytes > MAX_BYTES {
                return Err("this plugin is larger than a plugin should be".to_string());
            }
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            *files += 1;
            if *files > MAX_FILES {
                return Err("this plugin has more files than a plugin should have".to_string());
            }
        }
    }
    Ok(())
}

/// Move a directory: a rename where that works, a copy and a delete where the
/// two ends are on different drives.
fn move_dir(src: &Path, dst: &Path) -> Result<(), String> {
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_dir(src, dst)?;
    std::fs::remove_dir_all(src).map_err(|e| format!("{}: {e}", src.display()))
}

/// A private scratch folder for one install.
fn scratch_dir() -> Result<PathBuf, String> {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "floaty-plugin-install-{}-{stamp}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("no scratch folder: {e}"))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, text).unwrap();
    }

    struct TestDir(tempfile::TempDir);
    impl std::ops::Deref for TestDir {
        type Target = std::path::Path;
        fn deref(&self) -> &std::path::Path {
            self.0.path()
        }
    }
    impl AsRef<Path> for TestDir {
        fn as_ref(&self) -> &Path {
            self.0.path()
        }
    }

    fn temp(name: &str) -> TestDir {
        let dir = tempfile::Builder::new()
            .prefix(&format!("floaty-install-test-{name}-"))
            .tempdir()
            .unwrap();
        TestDir(dir)
    }

    fn manifest(id: &str, version: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "name": "Test {id}", "description": "a test plugin",
                 "version": "{version}", "apiVersion": 1, "entry": "index.js",
                 "size": {{ "w": 200, "h": 100 }} }}"#
        )
    }

    /// A plugin folder as an author would ship it: manifest + module + an asset.
    fn make_plugin(root: &Path, id: &str, version: &str) {
        write(&root.join("plugin.json"), &manifest(id, version));
        write(&root.join("index.js"), "export default { mount() {} };\n");
        write(&root.join("art/face.svg"), "<svg/>");
    }

    #[test]
    fn a_zip_of_a_folder_or_the_files_themselves_both_work() {
        let dir = temp("find");
        // the usual shape: the zip wraps the plugin folder
        let wrapped = dir.join("wrapped/countdown");
        make_plugin(&wrapped, "countdown", "1.0.0");
        assert_eq!(find_plugin_dir(&dir.join("wrapped")).unwrap(), wrapped);
        // and the shape where the files are at the top level
        let flat = dir.join("flat");
        make_plugin(&flat, "countdown", "1.0.0");
        assert_eq!(find_plugin_dir(&flat).unwrap(), flat);
        // nothing that looks like a plugin
        std::fs::create_dir_all(dir.join("empty/thing")).ok();
        assert!(find_plugin_dir(&dir.join("empty")).is_err());
        // two plugins in one archive is a question, not an install
        let two = dir.join("two");
        make_plugin(&two.join("a"), "aaa", "1.0.0");
        make_plugin(&two.join("b"), "bbb", "1.0.0");
        let err = find_plugin_dir(&two).unwrap_err();
        assert!(err.contains("2 plugins"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installing_a_folder_copies_it_whole_and_then_refuses_to_clobber_it() {
        let dir = temp("install");
        let source = dir.join("countdown");
        make_plugin(&source, "countdown", "1.0.0");
        let plugins = dir.join("plugins");

        let done = install_archive(&source, &plugins, false).unwrap();
        assert_eq!(done.id, "countdown");
        assert_eq!(done.version, "1.0.0");
        assert_eq!(done.files, 3, "manifest, module and the asset");
        assert!(!done.replaced);
        assert!(plugins.join("countdown/plugin.json").is_file());
        assert!(plugins.join("countdown/art/face.svg").is_file());

        // the same plugin again: a refusal, and the installed copy is untouched
        let again = install_archive(&source, &plugins, false).unwrap_err();
        assert!(again.contains("already installed"), "{again}");
        assert!(plugins.join("countdown/index.js").is_file());

        // Replacing is a move, and the *tree* is replaced: v2's module is what
        // lands, an asset v2 dropped is gone, and one it added is there.
        write(
            &source.join("index.js"),
            "export default { mount() { /* v2 */ } };\n",
        );
        write(&source.join("plugin.json"), &manifest("countdown", "2.0.0"));
        std::fs::remove_file(source.join("art/face.svg")).unwrap();
        write(&source.join("extra.js"), "export const extra = 2;\n");
        let replaced = install_archive(&source, &plugins, true).unwrap();
        assert!(replaced.replaced);
        assert_eq!(replaced.version, "2.0.0");
        assert!(std::fs::read_to_string(plugins.join("countdown/index.js"))
            .unwrap()
            .contains("v2"));
        assert!(plugins.join("countdown/extra.js").is_file());
        assert!(
            !plugins.join("countdown/art/face.svg").exists(),
            "the installed copy is the archive, not the archive plus leftovers"
        );

        // The staging copy is never left where the *plugins folder* could see it:
        // a second folder holding this plugin's manifest is a duplicate id, and
        // every later launch would report the plugin as rejected.
        let stray: Vec<String> = std::fs::read_dir(&plugins)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n != "countdown")
            .collect();
        assert!(
            stray.is_empty(),
            "only the plugin itself is in there: {stray:?}"
        );

        // and a folder that is not a plugin is refused before anything is copied
        let junk = dir.join("junk");
        write(&junk.join("readme.txt"), "hello");
        let err = install_archive(&junk, &plugins, true).unwrap_err();
        assert!(err.contains("no plugin.json"), "{err}");
        assert!(!plugins.join("junk").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_broken_manifest_is_reported_by_the_installer_not_by_the_next_launch() {
        let dir = temp("broken");
        let source = dir.join("oops");
        // a built-in id is not installable: it would shadow floaty's own widget
        write(&source.join("plugin.json"), &manifest("note", "1.0.0"));
        let plugins = dir.join("plugins");
        let err = install_archive(&source, &plugins, true).unwrap_err();
        assert!(err.contains("note"), "{err}");
        assert!(!plugins.join("note").exists(), "nothing was installed");

        // invalid JSON says so, too
        write(&source.join("plugin.json"), "{ not json");
        let err = install_archive(&source, &plugins, true).unwrap_err();
        assert!(err.contains("JSON"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_archive_is_described_before_it_is_installed() {
        let dir = temp("inspect");
        let source = dir.join("countdown");
        make_plugin(&source, "countdown", "1.0.0");
        let plugins = dir.join("plugins");

        let report = inspect_archive(&source, &plugins).unwrap();
        assert_eq!(report.id, "countdown");
        assert_eq!(report.name, "Test countdown");
        assert_eq!(report.version, "1.0.0");
        assert_eq!(report.api_version, 1);
        assert_eq!(report.files, 3, "manifest, module and the asset");
        assert!(report.size_bytes > 0);
        assert_eq!(report.relation, "new");
        assert!(report.installed_version.is_none());
        assert!(report.local_services.is_empty());
        assert!(
            !plugins.join("countdown").exists(),
            "inspecting installs nothing"
        );

        install_archive(&source, &plugins, false).unwrap();
        let same = inspect_archive(&source, &plugins).unwrap();
        assert_eq!(same.relation, "same");
        assert_eq!(same.installed_version.as_deref(), Some("1.0.0"));

        write(&source.join("plugin.json"), &manifest("countdown", "2.0.0"));
        assert_eq!(
            inspect_archive(&source, &plugins).unwrap().relation,
            "upgrade"
        );
        write(&source.join("plugin.json"), &manifest("countdown", "0.9.0"));
        assert_eq!(
            inspect_archive(&source, &plugins).unwrap().relation,
            "downgrade",
            "an older archive is usually a mistake, and worth saying out loud"
        );

        let junk = dir.join("junk");
        write(&junk.join("readme.txt"), "hello");
        let err = inspect_archive(&junk, &plugins).unwrap_err();
        assert!(err.contains("no plugin.json"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn uninstalling_recycles_the_folder_and_refuses_what_is_not_a_plugin() {
        let dir = temp("uninstall");
        let source = dir.join("countdown");
        make_plugin(&source, "countdown", "1.0.0");
        let plugins = dir.join("plugins");
        install_archive(&source, &plugins, false).unwrap();

        if !crate::shell_ops::bin_takes_files(&plugins) {
            eprintln!("skipped: this machine's Recycle Bin does not keep recycled folders");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let gone = uninstall("countdown", &plugins).unwrap();
        assert_eq!(gone.id, "countdown");
        assert_eq!(gone.files, 3);
        assert!(!plugins.join("countdown").exists(), "the folder is gone");

        // and it is recoverable, which is the whole reason it goes to the bin
        crate::shell_ops::restore_from_bin(&gone.recycled_to).expect("the bin holds the folder");
        assert!(plugins.join("countdown/plugin.json").is_file());
        std::fs::remove_dir_all(plugins.join("countdown")).ok();

        let missing = uninstall("countdown", &plugins).unwrap_err();
        assert!(missing.contains("not installed"), "{missing}");
        let builtin = uninstall("note", &plugins).unwrap_err();
        assert!(builtin.contains("floaty's own"), "{builtin}");

        // ...but a plugin that merely *has* a manifest is not one of floaty's own:
        // refusing to remove an installed plugin is the bug this guards against
        // (`plugins::exists` answers "built-in or installed", which is the wrong
        // question here and was caught by removing a freshly installed plugin live).
        install_archive(&source, &plugins, false).unwrap();
        assert!(uninstall("countdown", &plugins).is_ok());
        std::fs::remove_dir_all(plugins.join("countdown")).ok();
        // an id is an id: nothing here may be talked into looking elsewhere
        assert!(uninstall("../evil", &plugins).is_err());
        assert!(uninstall("a/b", &plugins).is_err());
        assert!(uninstall("a\\b", &plugins).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_plugins_fingerprint_follows_its_files() {
        let dir = temp("fingerprint");
        let plugin = dir.join("countdown");
        make_plugin(&plugin, "countdown", "1.0.0");
        let before = folder_fingerprint(&plugin).unwrap();

        // Same files, same answer: the fingerprint is the content, not a timestamp.
        assert_eq!(folder_fingerprint(&plugin).unwrap(), before);

        // One changed byte is a different fingerprint — this is what makes an
        // approval cover the code the user actually read.
        std::fs::write(plugin.join("index.js"), "// changed\n").unwrap();
        let changed = folder_fingerprint(&plugin).unwrap();
        assert_ne!(changed, before);

        // A file *added* changes it too, even when nothing existing was touched.
        std::fs::write(plugin.join("extra.js"), "// added\n").unwrap();
        assert_ne!(folder_fingerprint(&plugin).unwrap(), changed);

        // And a folder with nothing in it is still a fingerprint, not an error.
        let empty = dir.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(folder_fingerprint(&empty).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_plugin_fingerprint_is_sha256_with_a_prefix_so_old_entries_never_match() {
        let dir = temp("fingerprint-format");
        let plugin = dir.join("countdown");
        make_plugin(&plugin, "countdown", "1.0.0");
        let fp = folder_fingerprint(&plugin).unwrap();
        assert!(fp.starts_with("sha256:"), "got {fp}");
        assert_eq!(fp.len(), 71, "got {fp}");
        assert!(fp[7..]
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        // The known SHA-256 of the empty string, to pin the helper itself.
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_non_zip_archive_and_a_missing_path_are_refused_with_a_reason() {
        let dir = temp("badzip");
        let not_a_zip = dir.join("plugin.rar");
        write(&not_a_zip, "not a zip at all");
        let err = install_archive(&not_a_zip, &dir.join("plugins"), false).unwrap_err();
        assert!(err.contains("not a .zip"), "{err}");
        let err = install_archive(&dir.join("nope.zip"), &dir.join("plugins"), false).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fingerprint_frames_filenames_and_contents_to_prevent_collisions() {
        let dir = temp("collision");
        let one = dir.join("one");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::write(one.join("a"), b"x\xffb\x00y").unwrap();

        let two = dir.join("two");
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(two.join("a"), b"x").unwrap();
        std::fs::write(two.join("b"), b"y").unwrap();

        assert_ne!(
            folder_fingerprint(&one).unwrap(),
            folder_fingerprint(&two).unwrap()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn zip_extraction_refuses_traversal_entries_and_installs_valid_zips() {
        use std::io::Write;
        let dir = temp("zipcheck");
        let bad_zip = dir.join("evil.zip");
        {
            let f = std::fs::File::create(&bad_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"pwn").unwrap();
            zw.finish().unwrap();
        }
        let plugins = dir.join("plugins");
        let err = install_archive(&bad_zip, &plugins, false).unwrap_err();
        assert!(
            err.contains("unsafe") || err.contains("outside"),
            "expected traversal refusal, got: {err}"
        );
        assert!(!dir.join("escape.txt").exists());

        let good_zip = dir.join("good.zip");
        {
            let f = std::fs::File::create(&good_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("countdown/plugin.json", opts).unwrap();
            zw.write_all(manifest("countdown", "1.0.0").as_bytes())
                .unwrap();
            zw.start_file("countdown/index.js", opts).unwrap();
            zw.write_all(b"export default { mount() {} };\n").unwrap();
            zw.finish().unwrap();
        }
        let done = install_archive(&good_zip, &plugins, false).unwrap();
        assert_eq!(done.id, "countdown");
        assert!(plugins.join("countdown/index.js").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folder_fingerprint_format_is_stable_across_releases() {
        let dir = temp("stable-vector");
        let plugin = dir.join("fixture");
        std::fs::create_dir_all(plugin.join("sub")).unwrap();
        std::fs::write(
            plugin.join("plugin.json"),
            br#"{"id":"fixture","version":"1.0.0"}
"#,
        )
        .unwrap();
        std::fs::write(
            plugin.join("sub/index.js"),
            b"export default { mount() {} };\n",
        )
        .unwrap();

        let v2 = folder_fingerprint(&plugin).unwrap();
        let v1 = legacy_sha256_v1_fingerprint(&plugin).unwrap();
        assert_eq!(
            v2,
            "sha256:d9c602ba00ec1c5915e7ca13baac3f40bf0a7d979911b3f73e0a9ba40d066985"
        );
        assert_eq!(
            v1,
            "sha256:9b88d7445ef135492198202cbf58bb3e87f8f17815cd4d39821af1cd88ed8512"
        );
        assert_ne!(v1, v2);
        std::fs::remove_dir_all(&dir).ok();
    }
}
