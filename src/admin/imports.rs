//! The import dir: folders waiting to be published.

use std::io::ErrorKind;
use std::path::Path;

use serde::Serialize;

use crate::error::{IoContext as _, Result};

/// A folder in the import dir, as `GET /admin/v1/imports` lists it.
#[derive(Debug, Serialize)]
pub(crate) struct Import {
    name: String,
    size: u64,
    files: u64,
}

/// The folders directly in `dir`, sorted; dot names (like `.uploads`) are hidden.
pub(crate) fn list(dir: &Path) -> Result<Vec<Import>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).at(dir),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.at(dir)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') || !entry.file_type().at(&entry.path())?.is_dir() {
            continue;
        }
        let (mut size, mut files) = (0, 0);
        walk(&entry.path(), &mut size, &mut files)?;
        out.push(Import { name, size, files });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Adds up the regular files under `dir`, without following symlinks.
fn walk(dir: &Path, size: &mut u64, files: &mut u64) -> Result<()> {
    for entry in std::fs::read_dir(dir).at(dir)? {
        let entry = entry.at(dir)?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).at(&path)?;
        if meta.is_dir() {
            walk(&path, size, files)?;
        } else if meta.is_file() {
            *size += meta.len();
            *files += 1;
        }
    }
    Ok(())
}

/// An import folder name: not empty, no `/`, `\` or `..`, not starting with `.`.
pub(crate) fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && !name.contains("..")
}

/// Deletes the import folder `dir`; false if it is not a folder.
pub(crate) fn delete(dir: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {
            std::fs::remove_dir_all(dir).at(dir)?;
            Ok(true)
        }
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).at(dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_with_sizes_and_hides_dot_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("game-1/sub")).unwrap();
        std::fs::write(dir.path().join("game-1/a"), b"abc").unwrap();
        std::fs::write(dir.path().join("game-1/sub/b"), b"de").unwrap();
        std::fs::create_dir_all(dir.path().join(".uploads/x")).unwrap();
        std::fs::write(dir.path().join("loose.txt"), b"x").unwrap();
        let list = list(dir.path()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].name.as_str(), list[0].size, list[0].files),
            ("game-1", 5, 2)
        );
        assert!(super::list(&dir.path().join("missing")).unwrap().is_empty());
    }

    #[test]
    fn names() {
        assert!(name_ok("repo-2026.12"));
        for bad in ["", ".uploads", "a/b", "a\\b", "a..b", ".."] {
            assert!(!name_ok(bad), "{bad}");
        }
    }
}
