//! Path helpers mirroring Foundation's `standardizedFileURL`, `resolvingSymlinksInPath` and the store's `resolved`.

use std::path::{Component, Path, PathBuf};

/// Lexical: removes `.` and resolves `..` against the preceding component (`standardizedFileURL`).
pub(crate) fn standardize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Resolves symlinks in the longest existing prefix and appends the rest (`resolvingSymlinksInPath`).
pub(crate) fn resolve_symlinks(p: &Path) -> PathBuf {
    let p = standardize(p);
    if let Ok(real) = std::fs::canonicalize(&p) {
        return real;
    }
    let mut rest = Vec::new();
    let mut cur = p.clone();
    while let Some(name) = cur.file_name().map(|n| n.to_owned()) {
        rest.push(name);
        if !cur.pop() {
            break;
        }
        if let Ok(real) = std::fs::canonicalize(&cur) {
            let mut out = real;
            for n in rest.iter().rev() {
                out.push(n);
            }
            return out;
        }
    }
    p
}

/// The real path of the parent directory plus the last component: NOFOLLOW refuses a symlinked database file, so
/// directory symlinks are resolved first. None when the parent doesn't exist.
pub(crate) fn resolved(p: &Path) -> Option<PathBuf> {
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let real = std::fs::canonicalize(parent).ok()?;
    Some(real.join(p.file_name()?))
}
