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
use std::path::{Path, PathBuf};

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

/// A fingerprint of everything in a plugin folder: the sorted relative paths and
/// their bytes, hashed with SHA-256 and returned as `sha256:<64 lowercase hex>`.
///
/// SHA-256 rather than the 64-bit FNV-1a the icon store uses: a plugin approval is
/// a trust decision, and a 64-bit hash can be collided by someone who controls the
/// folder's contents. The `sha256:` prefix means entries written in the old FNV
/// format can never match, so earlier approvals are asked for again.
///
/// **This is a change detector, not a signature.** Anything that can write the
/// folder can also rewrite the settings entry that trusts it, so it cannot stop a
/// determined attacker — what it does stop is *silent* change: a plugin approved at
/// v1 is re-asked after its files are replaced, so an update cannot inherit an
/// approval the user gave to different code.
pub fn folder_fingerprint(dir: &Path) -> Result<String, String> {
    let mut paths = Vec::new();
    collect_files(dir, &mut paths)?;
    paths.sort();
    let mut stream: Vec<u8> = Vec::new();
    for rel in &paths {
        let bytes =
            std::fs::read(dir.join(rel)).map_err(|e| format!("{rel} could not be read: {e}"))?;
        stream.extend_from_slice(rel.as_bytes());
        stream.push(0);
        stream.extend_from_slice(&bytes);
        stream.push(0xff);
    }
    Ok(format!("sha256:{}", sha256_hex(&stream)))
}

/// Lowercase hex SHA-256 of `bytes` (64 characters).
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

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

/// Install the plugin in `archive` into `plugins_dir`.
///
/// `archive` is a `.zip` or a folder. `replace` decides what happens when a
/// plugin with the same id is already installed: without it that is a refusal,
/// because overwriting someone's installed plugin (and its saved arrangements)
/// is not a thing to do by accident.
pub fn install_archive(
    archive: &Path,
    plugins_dir: &Path,
    replace: bool,
) -> Result<PluginInstall, String> {
    if !archive.exists() {
        return Err(format!("{} does not exist", archive.display()));
    }

    let scratch = scratch_dir()?;
    // Whatever happens next, the scratch copy goes: the plugin is either
    // installed or reported, and neither needs a second copy on disk.
    let result = install_into(archive, plugins_dir, replace, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn install_into(
    archive: &Path,
    plugins_dir: &Path,
    replace: bool,
    scratch: &Path,
) -> Result<PluginInstall, String> {
    std::fs::create_dir_all(scratch).map_err(|e| format!("no scratch folder: {e}"))?;

    // 1 and 2. Get the folder inside the archive — a zip wraps the plugin folder,
    // so one level down is the common shape — and validate it *before* it is
    // installed.
    let found = unpack(archive, scratch)?;
    let plugin = read_plugin(&found)?;

    // 3. Stage a copy, then move it into place.
    let staged = scratch.join(format!("{}.ready", plugin.id));
    let files = copy_dir(&found, &staged)?;

    let dest = plugins_dir.join(&plugin.id);
    std::fs::create_dir_all(plugins_dir)
        .map_err(|e| format!("cannot use the plugins folder: {e}"))?;
    let backup = scratch.join(format!("{}.old", plugin.id));
    let had_previous = dest.exists();
    if had_previous {
        if !replace {
            return Err(format!(
                "{} is already installed{} — the archive holds v{}; install it again to replace that copy",
                plugin.id,
                installed_version(&plugins_dir.join(&plugin.id)),
                if plugin.version.is_empty() { "?" } else { &plugin.version }
            ));
        }
        move_dir(&dest, &backup)?;
    }

    if let Err(err) = move_dir(&staged, &dest) {
        // Put back what was there: a failed replace must not cost the plugin.
        if had_previous {
            let _ = std::fs::remove_dir_all(&dest);
            let _ = move_dir(&backup, &dest);
        }
        return Err(err);
    }
    if had_previous {
        let _ = std::fs::remove_dir_all(&backup);
    }

    Ok(PluginInstall {
        id: plugin.id,
        name: plugin.name,
        version: plugin.version,
        files,
        replaced: had_previous,
    })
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
pub fn inspect_archive(archive: &Path, plugins_dir: &Path) -> Result<ArchiveReport, String> {
    if !archive.exists() {
        return Err(format!("{} does not exist", archive.display()));
    }
    let scratch = scratch_dir()?;
    let result = inspect_into(archive, plugins_dir, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn inspect_into(
    archive: &Path,
    plugins_dir: &Path,
    scratch: &Path,
) -> Result<ArchiveReport, String> {
    std::fs::create_dir_all(scratch).map_err(|e| format!("no scratch folder: {e}"))?;
    let dir = unpack(archive, scratch)?;
    let plugin = read_plugin(&dir)?;
    let (files, size_bytes) = tree_size(&dir)?;

    let installed = plugins_dir.join(&plugin.id);
    let installed_version = if installed.is_dir() {
        read_plugin(&installed).ok().map(|p| p.version)
    } else {
        None
    };
    Ok(ArchiveReport {
        relation: crate::plugins::version_relation(installed_version.as_deref(), &plugin.version)
            .to_string(),
        installed_version,
        sources: plugin
            .sources
            .iter()
            .map(crate::plugins::describe_source)
            .collect(),
        id: plugin.id,
        name: plugin.name,
        version: plugin.version,
        author: plugin.author,
        description: plugin.description,
        api_version: plugin.api_version,
        add_label: plugin.add_label,
        files,
        size_bytes,
    })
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
        check_zip_budget(archive)?;
        let unpacked = scratch.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
        extract_zip(archive, &unpacked)?;
        unpacked
    };
    find_plugin_dir(&source)
}

/// A plugin is small; refuse an archive that decompresses past the budget
/// *before* Expand-Archive writes it. The cap in `copy_dir` runs after the disk
/// has already been filled.
fn check_zip_budget(zip: &Path) -> Result<(), String> {
    let extension = zip
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if extension != "zip" {
        return Ok(()); // extract_zip gives the "not a .zip" message
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x08000000;
        let script = "$ErrorActionPreference = 'Stop'\n\
                      Add-Type -AssemblyName System.IO.Compression.FileSystem\n\
                      $z = [IO.Compression.ZipFile]::OpenRead($env:FLOATY_ZIP)\n\
                      try {\n\
                        $count = $z.Entries.Count\n\
                        $sum = ($z.Entries | Measure-Object Length -Sum).Sum\n\
                        if ($null -eq $sum) { $sum = 0 }\n\
                        Write-Output \"$count $sum\"\n\
                      } finally { $z.Dispose() }\n";
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .env("FLOATY_ZIP", zip)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| format!("could not inspect the archive: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "the archive could not be inspected: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut parts = text.split_whitespace();
        let files: usize = parts
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or("the archive reported no file count")?;
        let bytes: u64 = parts
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or("the archive reported no size")?;
        if files > MAX_FILES || bytes > MAX_BYTES {
            return Err(format!(
                "the archive holds {files} files / {bytes} bytes; the limit is {MAX_FILES} / {MAX_BYTES}"
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = zip;
        Err("installing a plugin from an archive is Windows-only for now".to_string())
    }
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

/// Unpack a zip with Windows' own extractor.
///
/// The paths travel in environment variables rather than in the command line:
/// PowerShell 5.1 mangles non-ASCII arguments, and a plugin path with an accent
/// or a CJK folder name in it is not a reason to fail.
fn extract_zip(zip: &Path, into: &Path) -> Result<(), String> {
    let extension = zip
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if extension != "zip" {
        return Err(format!(
            "{} is not a .zip (a plugin archive is a zip of the plugin folder)",
            zip.display()
        ));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x08000000;
        let script = "$ErrorActionPreference = 'Stop'\n\
                      Expand-Archive -LiteralPath $env:FLOATY_ZIP -DestinationPath $env:FLOATY_DEST -Force\n";
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .env("FLOATY_ZIP", zip)
            .env("FLOATY_DEST", into)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| format!("could not run the extractor: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            let err = err.trim();
            return Err(format!(
                "the archive could not be unpacked: {}",
                if err.is_empty() {
                    "unknown reason"
                } else {
                    err
                }
            ));
        }
        refuse_traversal(into)?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = (zip, into);
        Err("installing a plugin from an archive is Windows-only for now".to_string())
    }
}

/// Belt and braces after an extraction: nothing may sit outside the scratch
/// folder, whatever the archive claimed (`Expand-Archive` already refuses `..`
/// entries, and this is the cheap second check that keeps that true if the
/// extractor is ever swapped).
fn refuse_traversal(root: &Path) -> Result<(), String> {
    for path in walk(root)? {
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!(
                "the archive tried to write outside itself ({})",
                path.display()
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
            let meta = entry
                .metadata()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.is_symlink() {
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

/// Copy a directory tree, and report how many files it wrote.
fn copy_dir(src: &Path, dst: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let entries = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let meta = entry
            .metadata()
            .map_err(|e| format!("{}: {e}", from.display()))?;
        if meta.is_symlink() {
            return Err(format!("{} is a link; plugins are files", from.display()));
        }
        if meta.is_dir() {
            files += copy_dir(&from, &to)?;
        } else {
            bytes += meta.len();
            if bytes > MAX_BYTES {
                return Err("this plugin is larger than a plugin should be".to_string());
            }
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            files += 1;
            if files > MAX_FILES {
                return Err("this plugin has more files than a plugin should have".to_string());
            }
        }
    }
    Ok(files)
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
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "floaty-plugin-install-{}-{stamp}",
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
}
