//! `asset_scope` — which directories the webview is allowed to load an asset from.
//!
//! Moved out of `settings_sync.rs` verbatim.

use crate::*;
use tauri::AppHandle;

/// Returns the directory path that should be allowed in the asset protocol scope.
///
/// If `p` is a file (or has a file extension such as `.model3.json`), its parent directory
/// is returned so that sibling assets (textures, physics, motions) are accessible.
pub(crate) fn scope_target_for_path(p: &std::path::Path) -> &std::path::Path {
    // A directory is the scope, even when its name has a dot: `acme.2026` is
    // not a file, and taking its parent would allow every other client folder.
    if p.is_dir() {
        return p;
    }
    let is_file_like = p.is_file() || p.extension().is_some();
    if is_file_like {
        p.parent().unwrap_or(p)
    } else {
        p
    }
}

/// Dynamically allow a directory (and all its subdirectories) in Tauri's asset protocol scope.
///
/// This provides sandboxed access to user-chosen directories (such as a custom `files_root`
/// or `live2d_root` on an external drive or secondary partition) without opening up the entire
/// filesystem with a wildcard scope (Principle of Least Privilege).
pub(crate) fn allow_asset_directory(app: &AppHandle, path: impl AsRef<std::path::Path>) {
    let p = path.as_ref();
    if p.as_os_str().is_empty() {
        return;
    }
    let target = scope_target_for_path(p);

    let scope = app.asset_protocol_scope();
    let mut allowed = false;

    if scope.allow_directory(target, true).is_ok() {
        allowed = true;
    }
    if let Ok(canon) = target.canonicalize() {
        if scope.allow_directory(&canon, true).is_ok() {
            allowed = true;
        }
    }
    if p != target {
        let _ = scope.allow_file(p);
        if let Ok(canon) = p.canonicalize() {
            let _ = scope.allow_file(&canon);
        }
    }

    if allowed {
        log_line(
            app,
            &format!("asset scope: allowed directory '{}'", target.display()),
        );
    } else {
        log_line(
            app,
            &format!(
                "asset scope: failed to allow directory '{}'",
                target.display()
            ),
        );
    }
}

/// Dynamically allow a directory or file path string in Tauri's asset protocol scope.
pub(crate) fn allow_asset_path(app: &AppHandle, path_str: &str) {
    let trimmed = path_str.trim();
    if !trimmed.is_empty() {
        allow_asset_directory(app, std::path::Path::new(trimmed));
    }
}

/// A path as Windows compares it: extended-length prefix stripped, separators unified,
/// no trailing separator, lowercase.
pub(crate) fn path_key(path: &str) -> String {
    let normalized = path
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if let Some(unc) = normalized.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{unc}");
    }
    normalized
        .strip_prefix(r"\\?\")
        .unwrap_or(&normalized)
        .to_string()
}

/// Canonicalize `path` when possible, falling back to canonicalizing its nearest
/// existing ancestor (with remaining relative components appended) so non-existent
/// targets or test fixture paths still resolve cleanly without allowing symlinks to escape.
fn resolve_for_scope(path: &str) -> Option<String> {
    let raw = std::path::Path::new(path.trim());
    if raw.as_os_str().is_empty() {
        return None;
    }
    if let Ok(canon) = std::fs::canonicalize(raw) {
        return Some(path_key(&canon.to_string_lossy()));
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = raw.to_path_buf();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            return Some(path_key(path));
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            return Some(path_key(path));
        };
        cur = parent.to_path_buf();
    }
    if let Ok(mut canon) = std::fs::canonicalize(&cur) {
        for seg in tail.into_iter().rev() {
            canon.push(seg);
        }
        return Some(path_key(&canon.to_string_lossy()));
    }
    Some(path_key(path))
}

/// Whether `path` is `root` or something inside it. Refuses `..` segments and
/// resolves existing symlinks/junctions so links inside `root` cannot escape it.
pub(crate) fn under_root(path: &str, root: &str) -> bool {
    let raw_p = path_key(path);
    let raw_r = path_key(root);
    if raw_r.is_empty() || raw_p.split('\\').any(|segment| segment == "..") {
        return false;
    }
    let (p, r) = match (resolve_for_scope(path), resolve_for_scope(root)) {
        (Some(p), Some(r)) => (p, r),
        _ => (raw_p, raw_r),
    };
    p == r || p.starts_with(&format!("{r}\\"))
}

/// Whether two paths name the same folder or file, as Windows would compare them.
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let (a, b) = (path_key(a), path_key(b));
    !a.is_empty() && a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_under_a_root_only_when_it_is_inside_it() {
        let root = r"C:\Users\me\Live2D";
        assert!(under_root(r"C:\Users\me\Live2D\hiyori\model3.json", root));
        assert!(under_root(r"c:/users/ME/live2d/x.json", root));
        assert!(!under_root(r"C:\Users\me\Live2D-old\x.json", root));
        assert!(!under_root(r"C:\Users\me\Documents\x.json", root));
        assert!(!under_root(r"C:\Users\me\Live2D\..\secret.json", root));
        assert!(!under_root(r"C:\Users\me\Live2D\x.json", ""));
    }

    #[test]
    fn two_paths_name_the_same_folder_when_windows_would_agree() {
        assert!(same_path(r"C:\Users\me\Desktop\", "c:/users/ME/desktop"));
        assert!(!same_path(r"C:\Users\me\Desktop", r"C:\Users\me\Documents"));
        assert!(!same_path("", ""));
        assert_eq!(
            path_key(r"\\?\UNC\server\share\dir\"),
            path_key(r"\\server\share\dir")
        );
    }
}
