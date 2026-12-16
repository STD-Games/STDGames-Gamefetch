//! The `gamefetch` subcommands, writing their report to `out`.

use std::io::Write;
use std::path::Path;

use crate::admin::{AdminConfig, AdminKey};
use crate::allow::AllowedIps;
use crate::error::{Error, Result};
use crate::http::Server;
use crate::library::Library;

/// `publish`: adds `dir` as the latest version of `game`.
pub fn publish(
    lib: &Library,
    game: &str,
    version: &str,
    dir: &Path,
    threads: usize,
    out: &mut impl Write,
) -> Result<()> {
    let done = lib.publish(game, version, dir, threads)?;
    if done.unchanged {
        writeln!(out, "{game}: unchanged, still {}", done.manifest)
    } else {
        writeln!(
            out,
            "{game} {version}: {} ({}), {} new chunks ({} compressed)",
            done.manifest,
            size(done.size),
            done.new_chunks,
            size(done.new_bytes)
        )
    }
    .map_err(Error::Output)
}

/// `list`: the published games and their versions, `*` marking the latest.
pub fn list(lib: &Library, out: &mut impl Write) -> Result<()> {
    for game in lib.games()? {
        let Some(index) = lib.index(&game)? else {
            continue;
        };
        writeln!(out, "{game}").map_err(Error::Output)?;
        for v in &index.versions {
            let mark = if v.manifest == index.latest { "*" } else { " " };
            writeln!(
                out,
                " {mark} {:<20} {:>10}  {}",
                v.version,
                size(v.size),
                v.manifest
            )
            .map_err(Error::Output)?;
        }
    }
    Ok(())
}

/// `gc`: keeps `keep` versions per game and deletes unused files.
pub fn gc(lib: &Library, keep: usize, out: &mut impl Write) -> Result<()> {
    let done = lib.gc(keep)?;
    writeln!(
        out,
        "dropped {} versions; deleted {} manifests and {} chunks ({})",
        done.versions,
        done.manifests,
        done.chunks,
        size(done.bytes)
    )
    .map_err(Error::Output)
}

/// `serve`: answers HTTP requests on `listen` with `threads` threads, until the process ends.
///
/// Only `allowed` addresses may download. With `admin`, the admin API is on under `/admin/`.
pub fn serve(
    lib: Library,
    listen: &str,
    threads: usize,
    allowed: AllowedIps,
    admin: Option<AdminConfig>,
) -> Result<()> {
    let root = lib.root().display().to_string();
    let mut server = Server::bind(lib, listen, allowed)?;
    if let Some(config) = admin {
        let import = config
            .import
            .as_ref()
            .map_or_else(|| "none".into(), |p| p.display().to_string());
        let origin = config.origin.clone().unwrap_or_else(|| "none".into());
        server = server.with_admin(config)?;
        tracing::info!("admin API on; import dir {import}, upload origin {origin}");
    }
    tracing::info!("serving {root} on {listen}");
    server.run(threads);
    Ok(())
}

/// `admin-key`: prints a fresh admin key, 64 hex characters.
pub fn admin_key(out: &mut impl Write) -> Result<()> {
    writeln!(out, "{}", AdminKey::generate()?.reveal()).map_err(Error::Output)
}

/// `bytes` in B, KiB, MiB, GiB or TiB, one decimal.
#[expect(clippy::cast_precision_loss, reason = "for display")]
fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} TiB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_picks_the_largest_unit_below_1024() {
        assert_eq!(size(0), "0.0 B");
        assert_eq!(size(1536), "1.5 KiB");
        assert_eq!(size(3 << 30), "3.0 GiB");
        assert_eq!(size(2 << 40), "2.0 TiB");
    }

    #[test]
    fn admin_key_prints_64_hex_chars() {
        let mut out = Vec::new();
        admin_key(&mut out).unwrap();
        let key = String::from_utf8(out).unwrap();
        let key = key.trim_end();
        assert_eq!(key.len(), 64);
        assert!(key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    }
}
