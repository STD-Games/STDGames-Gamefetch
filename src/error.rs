//! The crate's error type.

use std::path::{Path, PathBuf};

/// What can go wrong in a library, token or server operation.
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
    /// `tokens.toml` is not valid.
    #[error("{}", path.display())]
    Toml {
        /// The token file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: toml::de::Error,
    },
    /// The token file could not be serialised.
    #[error("writing the token file")]
    TomlWrite(#[from] toml::ser::Error),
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
    /// More games than an access table can index.
    #[error("too many games")]
    TooManyGames,
    /// `token add` with a name already taken.
    #[error("user {0:?} exists; remove it first")]
    UserExists(String),
    /// `token remove` with an unknown name.
    #[error("no user {0:?}")]
    NoUser(String),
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
