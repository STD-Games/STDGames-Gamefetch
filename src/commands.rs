//! The `gamefetch` subcommands, writing their report to `out`.

use std::io::Write;
use std::path::Path;

use crate::error::{Error, Result};
use crate::http::Server;
use crate::library::Library;
use crate::tokens::Tokens;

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

/// `token add`: creates `name` and prints its token, shown only once.
pub fn token_add(
    lib: &Library,
    name: &str,
    games: Vec<String>,
    out: &mut impl Write,
) -> Result<()> {
    let path = lib.tokens_path();
    let mut tokens = Tokens::load(&path)?;
    let token = tokens.add(name, games)?;
    tokens.save(&path)?;
    writeln!(out, "{token}").map_err(Error::Output)
}

/// `token remove`: deletes `name`; its token stops working within seconds.
pub fn token_remove(lib: &Library, name: &str) -> Result<()> {
    let path = lib.tokens_path();
    let mut tokens = Tokens::load(&path)?;
    if !tokens.remove(name) {
        return Err(Error::NoUser(name.to_string()));
    }
    tokens.save(&path)
}

/// `token list`: each user and their games.
pub fn token_list(lib: &Library, out: &mut impl Write) -> Result<()> {
    for u in &Tokens::load(&lib.tokens_path())?.users {
        writeln!(out, "{}: {}", u.name, u.games.join(", ")).map_err(Error::Output)?;
    }
    Ok(())
}

/// `serve`: answers HTTP requests on `listen` with `threads` threads, until the process ends.
pub fn serve(lib: Library, listen: &str, threads: usize) -> Result<()> {
    let root = lib.root().display().to_string();
    let server = Server::bind(lib, listen)?;
    tracing::info!("serving {root} on {listen}");
    server.run(threads);
    Ok(())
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
    fn token_commands_add_list_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        let mut out = Vec::new();
        token_add(&lib, "alice", vec!["repo".into()], &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().starts_with("stdg_"));

        let mut out = Vec::new();
        token_list(&lib, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "alice: repo\n");

        token_remove(&lib, "alice").unwrap();
        assert!(matches!(token_remove(&lib, "alice"), Err(Error::NoUser(_))));
    }
}
