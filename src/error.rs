//! The crate's error type.

use std::path::{Path, PathBuf};

/// What can go wrong in a library or server operation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A file or folder could not be read or written.
    #[error("{}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
    /// A game index could not be parsed or written as JSON.
    #[error("{}", path.display())]
    Json {
        /// The index file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
    /// A game folder or a stored manifest could not be read.
    #[error("{}", path.display())]
    Depot {
        /// The game folder or manifest.
        path: PathBuf,
        /// The cause.
        #[source]
        source: stdg_depot::Error,
    },
    /// A game id with characters outside `[a-z0-9._-]`.
    #[error("bad game id {0:?}: use lowercase letters, digits, '-', '_' and '.'")]
    BadGameId(String),
    /// No address is allowed to download.
    #[error("no allowed IP: list IPs and CIDRs, or `*` for everyone")]
    NoAllowedIp,
    /// An allowed address that is neither an IP nor a CIDR.
    #[error("bad allowed IP {0:?}: use an IP, a CIDR without host bits (10.0.0.0/8), or `*`")]
    BadAllowedIp(String),
    /// The system random source failed.
    #[error("reading the system random source")]
    Random(#[source] getrandom::Error),
    /// The server could not listen on its address.
    #[error("listening on {addr}")]
    Bind {
        /// The address.
        addr: String,
        /// The cause.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The admin key is shorter than the minimum, in characters.
    #[error("the admin key must be at least {0} characters; `gamefetch admin-key` prints one")]
    AdminKeyTooShort(usize),
    /// A worker thread could not be started.
    #[error("starting a thread")]
    Thread(#[source] std::io::Error),
    /// Command output could not be written.
    #[error("writing output")]
    Output(#[source] std::io::Error),
}

/// A `Result` with [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Adds the path to an I/O error.
pub(crate) trait IoContext<T> {
    /// Wraps the error as [`Error::Io`] for `path`.
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}
