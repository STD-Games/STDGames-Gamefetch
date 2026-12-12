//! `gamefetch`: publishes game folders as chunks and serves them to the `STDGames` launcher.
//!
//! A [`Library`] is a plain folder: `games/<game>.json` indexes,
//! `manifests/<id>.json` and zstd `chunks/`, in the launcher's `stdg-depot`
//! format, plus `tokens.toml` ([`Tokens`]) saying who may download what.
//! [`Server`] answers the HTTP API on top of it, and [`commands`] holds the
//! CLI subcommands. With an [`admin::AdminKey`], [`Server::with_admin`] also
//! serves the remote [`admin`] API.
//!
//! ```
//! use gamefetch::{Library, Tokens};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let dir = tempfile::tempdir()?;
//! let lib = Library::open(dir.path())?;
//! let mut tokens = Tokens::load(&lib.tokens_path())?;
//! let token = tokens.add("alice", vec!["repo".into()])?;
//! tokens.save(&lib.tokens_path())?;
//! assert!(Tokens::load(&lib.tokens_path())?.user(&token).is_some_and(|u| u.may("repo")));
//! # Ok(())
//! # }
//! ```
//!
//! The crate has no feature flags.

pub mod admin;
pub mod commands;
mod error;
pub mod http;
pub mod library;
pub mod tokens;

pub use crate::error::{Error, Result};
pub use crate::http::Server;
pub use crate::library::Library;
pub use crate::tokens::Tokens;

#[cfg(test)]
mod tests;
