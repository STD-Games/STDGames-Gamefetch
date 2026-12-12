//! Browser uploads: resumable chunks staged in `<import>/.uploads/<upload>/`.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;
use serde_json::json;

use super::{Answer, Reply, Ticket};

/// The largest chunk one `PUT` may carry.
pub(crate) const MAX_CHUNK: u64 = 16 << 20;
/// The staging folder inside the import dir.
pub(crate) const STAGING: &str = ".uploads";

/// Staged uploads, with the files being written right now.
#[derive(Debug, Default)]
pub(crate) struct Uploads {
    busy: Mutex<HashSet<PathBuf>>,
    finishing: Mutex<()>,
}

/// Marks a staged file as being written until dropped.
struct Busy<'a> {
    set: &'a Mutex<HashSet<PathBuf>>,
    path: PathBuf,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path);
    }
}

/// `{"files":[{"path","size"}]}`, the body of `finish`.
#[derive(Debug, Deserialize)]
pub(crate) struct Finish {
    files: Vec<Expected>,
}

#[derive(Debug, Deserialize)]
struct Expected {
    path: String,
    size: u64,
}

impl Uploads {
    /// `PUT …/files/{*path}`: appends one chunk at the staged file's current size.
    pub(crate) fn put(
        &self,
        req: &mut tiny_http::Request,
        import: &Path,
        upload: &str,
        segments: &[&str],
    ) -> Answer {
        let path = url_path(segments).ok_or_else(|| Reply::error(400, "bad path"))?;
        let range = super::header_value(req, "Content-Range")
            .ok_or_else(|| Reply::error(400, "missing Content-Range"))?;
        let (start, len) =
            content_range(range).ok_or_else(|| Reply::error(400, "bad Content-Range"))?;
        if len > MAX_CHUNK {
            return Err(Reply::error(413, "chunk over 16 MiB"));
        }
        if req.body_length().is_some_and(|n| n as u64 != len) {
            return Err(Reply::error(400, "body length differs from Content-Range"));
        }
        let file = staged(import, upload, &path, true)?;
        let current = file.size.unwrap_or(0);
        let _busy = self.claim(&file.path).ok_or_else(|| conflict(current))?;
        if start != current {
            return Err(conflict(current));
        }
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file.path)
            .map_err(|e| io_error(&file.path, &e))?;
        let reader = req.as_reader();
        let copied = std::io::copy(&mut reader.take(len), &mut out);
        let extra = matches!(reader.read(&mut [0u8; 1]), Ok(n) if n > 0);
        if copied.as_ref().ok() != Some(&len) || extra {
            // Drop the partial chunk so the client can resend it whole.
            if let Err(e) = out.set_len(current) {
                tracing::warn!("admin: truncating {}: {e}", file.path.display());
            }
            return Err(match copied {
                Err(e) if e.kind() != ErrorKind::UnexpectedEof => io_error(&file.path, &e),
                _ => Reply::error(400, "body length differs from Content-Range"),
            });
        }
        Ok(Reply::empty(204).header("Upload-Offset", (current + len).to_string()))
    }

    /// `HEAD …/files/{*path}`: the staged file's size, 0 if absent.
    pub(crate) fn head(import: &Path, upload: &str, segments: &[&str]) -> Answer {
        let path = url_path(segments).ok_or_else(|| Reply::error(400, "bad path"))?;
        let file = staged(import, upload, &path, false)?;
        let size = file.size.unwrap_or(0);
        Ok(Reply::empty(200).header("Upload-Offset", size.to_string()))
    }

    /// `POST …/finish`: checks the staged sizes and moves the upload to `<game>-<version>`.
    pub(crate) fn finish(&self, import: &Path, ticket: &Ticket, body: &Finish) -> Answer {
        let _one = self
            .finishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for f in &body.files {
            let path = plain_path(&f.path).ok_or_else(|| Reply::error(400, "bad path"))?;
            let have = staged(import, &ticket.upload, &path, false)?.size;
            if have != Some(f.size) {
                let have = have.map_or_else(|| "nothing".into(), |n| format!("{n} bytes"));
                return Err(Reply::error(
                    409,
                    format!("{}: expected {} bytes, have {have}", f.path, f.size),
                ));
            }
        }
        let from = import.join(STAGING).join(&ticket.upload);
        if !std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir()) {
            return Err(Reply::error(409, "nothing was uploaded"));
        }
        let name = format!("{}-{}", ticket.game, ticket.version);
        let to = import.join(&name);
        if std::fs::symlink_metadata(&to).is_ok() {
            return Err(Reply::error(409, format!("{name} exists")));
        }
        std::fs::rename(&from, &to).map_err(|e| io_error(&from, &e))?;
        tracing::info!("admin: upload {} finished as {name}", ticket.upload);
        Ok(Reply::json(200, &json!({ "import": name })))
    }

    fn claim(&self, path: &Path) -> Option<Busy<'_>> {
        let mut set = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        set.insert(path.to_path_buf()).then(|| Busy {
            set: &self.busy,
            path: path.to_path_buf(),
        })
    }
}

fn conflict(current: u64) -> Reply {
    Reply::error(409, format!("the upload is at offset {current}"))
        .header("Upload-Offset", current.to_string())
}

fn io_error(path: &Path, e: &std::io::Error) -> Reply {
    tracing::warn!("admin: {}: {e}", path.display());
    Reply::error(500, format!("{}: {e}", path.display()))
}

/// A staged file and its size, `None` if absent.
struct Staged {
    path: PathBuf,
    size: Option<u64>,
}

/// Resolves `<import>/.uploads/<upload>/<path>` without following any
/// symlink; with `create`, makes the missing folders. An absent file has no size.
fn staged(import: &Path, upload: &str, path: &[String], create: bool) -> Result<Staged, Reply> {
    let Some((name, dirs)) = path.split_last() else {
        return Err(Reply::error(400, "bad path"));
    };
    let mut at = import.to_path_buf();
    for dir in [STAGING, upload]
        .into_iter()
        .chain(dirs.iter().map(String::as_str))
    {
        at.push(dir);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(Reply::error(400, "symlink in path"));
            }
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(Reply::error(409, "a file is in the way")),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create {
                    return Ok(Staged {
                        path: at,
                        size: None,
                    });
                }
                match std::fs::create_dir(&at) {
                    Ok(()) => {}
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io_error(&at, &e)),
                }
            }
            Err(e) => return Err(io_error(&at, &e)),
        }
    }
    at.push(name);
    let size = match std::fs::symlink_metadata(&at) {
        Ok(m) if m.file_type().is_symlink() => return Err(Reply::error(400, "symlink in path")),
        Ok(m) if m.is_file() => Some(m.len()),
        Ok(_) => return Err(Reply::error(409, "not a file")),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(io_error(&at, &e)),
    };
    // Re-check after creating: a symlink swapped in meanwhile is refused too.
    if create && let Some(parent) = at.parent() {
        let canonical = parent.canonicalize().map_err(|e| io_error(parent, &e))?;
        let base = import
            .canonicalize()
            .map_err(|e| io_error(import, &e))?
            .join(STAGING)
            .join(upload);
        if !canonical.starts_with(&base) {
            return Err(Reply::error(400, "symlink in path"));
        }
    }
    Ok(Staged { path: at, size })
}

/// `bytes a-b/total` as (a, b-a+1), or `bytes */0` as (0, 0).
fn content_range(value: &str) -> Option<(u64, u64)> {
    let spec = value.trim().strip_prefix("bytes ")?.trim();
    if spec == "*/0" {
        return Some((0, 0));
    }
    let (range, total) = spec.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let (a, b, total): (u64, u64, u64) = (a.parse().ok()?, b.parse().ok()?, total.parse().ok()?);
    (a <= b && b < total).then(|| (a, b - a + 1))
}

/// A checked path segment: not empty, `.` or `..`, and free of `/`, `\` and NUL.
fn segment_ok(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

/// The percent-encoded URL segments of `{*path}`, decoded and checked.
pub(crate) fn url_path(segments: &[&str]) -> Option<Vec<String>> {
    if segments.is_empty() {
        return None;
    }
    segments
        .iter()
        .map(|s| percent_decode(s).filter(|d| segment_ok(d)))
        .collect()
}

/// A plain `a/b/c` path from a JSON body, checked like [`url_path`].
fn plain_path(path: &str) -> Option<Vec<String>> {
    path.split('/')
        .map(|s| segment_ok(s).then(|| s.to_string()))
        .collect()
}

/// Decodes `%XX` escapes; `None` if one is malformed or the result is not UTF-8.
pub(crate) fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_ranges() {
        assert_eq!(content_range("bytes 0-9/100"), Some((0, 10)));
        assert_eq!(content_range("bytes 90-99/100"), Some((90, 10)));
        assert_eq!(content_range("bytes */0"), Some((0, 0)));
        assert_eq!(content_range("bytes 90-100/100"), None);
        assert_eq!(content_range("bytes 5-4/100"), None);
        assert_eq!(content_range("bytes */100"), None);
        assert_eq!(content_range("items 0-9/100"), None);
    }

    #[test]
    fn paths() {
        assert_eq!(
            url_path(&["data", "my%20file.pak"]),
            Some(vec!["data".into(), "my file.pak".into()])
        );
        assert_eq!(url_path(&["%C3%A9"]), Some(vec!["é".into()]));
        for bad in [
            &["", "etc"][..],
            &[".."],
            &["a", "%2E%2E"],
            &["a%2Fb"],
            &["a%5Cb"],
            &["a\\b"],
            &["a%00"],
            &["%zz"],
            &["%4"],
            &["."],
            &[],
        ] {
            assert_eq!(url_path(bad), None, "{bad:?}");
        }
        assert!(plain_path("a/b.txt").is_some());
        assert!(plain_path("/etc/passwd").is_none());
        assert!(plain_path("a/../b").is_none());
        assert!(plain_path("a//b").is_none());
    }

    #[test]
    fn staged_refuses_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let import = dir.path();
        let upload = "0123456789abcdef0123456789abcdef";
        let base = import.join(STAGING).join(upload);
        std::fs::create_dir_all(&base).unwrap();
        std::os::unix::fs::symlink(dir.path(), base.join("link")).unwrap();
        let path = vec!["link".to_string(), "x".to_string()];
        assert!(staged(import, upload, &path, true).is_err());
        assert!(staged(import, upload, &path, false).is_err());
        let fresh = vec!["a".to_string(), "b".to_string(), "c.bin".to_string()];
        assert!(
            staged(import, upload, &fresh, false)
                .ok()
                .unwrap()
                .size
                .is_none()
        );
        assert!(!base.join("a").exists());
        let made = staged(import, upload, &fresh, true).ok().unwrap();
        assert_eq!(made.path, base.join("a/b/c.bin"));
        assert!(base.join("a/b").is_dir() && made.size.is_none());
        std::fs::write(&made.path, b"abc").unwrap();
        assert_eq!(
            staged(import, upload, &fresh, false).ok().unwrap().size,
            Some(3)
        );
    }
}
