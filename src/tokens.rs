//! Who may download which games: `tokens.toml`, holding token hashes only.

use std::path::Path;

use serde::{Deserialize, Serialize};
use stdg_depot::Id;

use crate::error::{Error, IoContext as _, Result};
use crate::library::write_atomic;

/// The token file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    /// One entry per user.
    #[serde(default, rename = "user")]
    pub users: Vec<User>,
}

/// A user and the games they may download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// A name for logs and `token list`.
    pub name: String,
    /// BLAKE3 of the token.
    pub token: Id,
    /// Game ids, or `"*"` for all.
    pub games: Vec<String>,
}

impl User {
    /// Whether this user may download `game`.
    pub fn may(&self, game: &str) -> bool {
        self.games.iter().any(|g| g == "*" || g == game)
    }
}

impl Tokens {
    /// Reads `path`; missing means no users.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|source| Error::Toml {
                path: path.to_path_buf(),
                source,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).at(path),
        }
    }

    /// Writes `path`, readable by the server's user only.
    pub fn save(&self, path: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        write_atomic(path, toml::to_string(self)?.as_bytes()).at(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).at(path)?;
        Ok(())
    }

    /// The user holding `token`.
    pub fn user(&self, token: &str) -> Option<&User> {
        let hash = Id::of(token.as_bytes());
        self.users.iter().find(|u| u.token == hash)
    }

    /// Adds `name` with a new token, returned once.
    pub fn add(&mut self, name: &str, games: Vec<String>) -> Result<String> {
        if self.users.iter().any(|u| u.name == name) {
            return Err(Error::UserExists(name.to_string()));
        }
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(Error::Random)?;
        let token = format!("stdg_{}", Id(raw));
        self.users.push(User {
            name: name.to_string(),
            token: Id::of(token.as_bytes()),
            games,
        });
        Ok(token)
    }

    /// Removes `name`; false if absent.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.users.len();
        self.users.retain(|u| u.name != name);
        self.users.len() != before
    }
}
