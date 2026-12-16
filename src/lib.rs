//! `gamefetch`: publishes game folders as chunks and serves them to the `STDGames` launcher.
//!
//! A [`Library`] is a plain folder: `games/<game>.json` indexes,
//! `manifests/<id>.json` and zstd `chunks/`, in the launcher's `stdg-depot`
//! format. [`Server`] answers the HTTP API on top of it, to the client
//! addresses in [`AllowedIps`], and [`commands`] holds the
//! CLI subcommands. With an [`admin::AdminKey`], [`Server::with_admin`] also
//! serves the remote [`admin`] API.
//!
//! ```
//! use gamefetch::{AllowedIps, Library, Server};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let dir = tempfile::tempdir()?;
//! let lib = Library::open(dir.path())?;
//! let allowed: AllowedIps = "192.168.1.0/24".parse()?;
//! let server = Server::bind(lib, "127.0.0.1:0", allowed)?;
//! assert!(server.addr().is_some()); // then `server.run(32)`
//! # Ok(())
//! # }
//! ```
//!
//! The crate has no feature flags.

pub mod admin;
mod allow;
pub mod commands;
mod error;
pub mod http;
pub mod library;

pub use crate::allow::AllowedIps;
pub use crate::error::{Error, Result};
pub use crate::http::Server;
pub use crate::library::Library;

#[cfg(test)]
mod tests;
