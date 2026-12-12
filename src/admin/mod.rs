//! The remote admin API under `/admin/v1/`, off unless an admin key is set.
//!
//! JSON routes take `Authorization: Bearer <admin key>`; upload routes take
//! `Authorization: Ticket <ticket>` (see [`Ticket`]) and answer CORS requests
//! from the configured admin origin. `docs/admin-api.md` describes each route.

mod auth;
mod imports;
mod jobs;
mod uploads;

use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tiny_http::{Method, Request, Response, ResponseBox};

pub use self::auth::{AdminKey, MIN_KEY_LEN, Ticket};
use self::auth::{Limiter, is_version};
use self::jobs::Jobs;
use self::uploads::Uploads;
use crate::error::{Error, Result};
use crate::library::{Library, check_game};
use crate::tokens::Tokens;

/// The largest JSON body accepted.
const MAX_JSON: u64 = 64 << 10;

/// Settings of the admin API.
#[derive(Debug, Clone)]
pub struct AdminConfig {
    /// The shared secret: `Authorization: Bearer` key and ticket signing key.
    pub key: AdminKey,
    /// The import dir: folders to publish, and staged uploads in `.uploads/`.
    pub import: Option<PathBuf>,
    /// The origin browsers upload from, e.g. `https://admin.example.org`.
    pub origin: Option<String>,
}

/// The admin API's state.
#[derive(Debug)]
pub(crate) struct Admin {
    config: AdminConfig,
    limiter: Limiter,
    jobs: Jobs,
    uploads: Uploads,
    tokens: Mutex<()>,
}

/// A JSON answer, or an error one; both become a response.
#[derive(Debug)]
pub(crate) struct Reply {
    status: u16,
    body: Option<Vec<u8>>,
    headers: Vec<(&'static str, String)>,
}

/// What a route returns; `Err` lets handlers stop early with `?`.
pub(crate) type Answer<T = Reply> = std::result::Result<T, Reply>;

impl Reply {
    pub(crate) fn empty(status: u16) -> Self {
        Self {
            status,
            body: None,
            headers: Vec::new(),
        }
    }

    pub(crate) fn json(status: u16, value: &impl serde::Serialize) -> Self {
        Self {
            status,
            body: Some(serde_json::to_vec(value).unwrap_or_default()),
            headers: Vec::new(),
        }
    }

    pub(crate) fn error(status: u16, message: impl std::fmt::Display) -> Self {
        Self::json(status, &json!({ "error": message.to_string() }))
    }

    pub(crate) fn header(mut self, name: &'static str, value: String) -> Self {
        self.headers.push((name, value));
        self
    }

    fn into_response(self) -> ResponseBox {
        let mut resp = match self.body {
            Some(body) => crate::http::with(
                Response::from_data(body)
                    .with_status_code(self.status)
                    .boxed(),
                "Content-Type",
                "application/json",
            ),
            None => crate::http::status(self.status),
        };
        resp = crate::http::with(resp, "Cache-Control", "no-store");
        for (name, value) in &self.headers {
            resp = crate::http::with(resp, name, value);
        }
        resp
    }
}

impl From<Error> for Reply {
    fn from(e: Error) -> Self {
        match e {
            Error::BadGameId(_) => Self::error(400, e),
            Error::UserExists(_) => Self::error(409, e),
            Error::NoUser(_) => Self::error(404, e),
            e => {
                let message = chain(&e);
                tracing::warn!("admin: {message}");
                Self::error(500, message)
            }
        }
    }
}

/// An error and its sources, joined by `: `.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out = format!("{out}: {s}");
        source = s.source();
    }
    out
}

/// The value of header `name`.
pub(crate) fn header_value<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

/// The client's IP: the socket peer, or for a local proxy (loopback or
/// private peer) the last `X-Forwarded-For` entry, the one the proxy added.
fn client_ip(req: &Request) -> IpAddr {
    let peer = req
        .remote_addr()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), std::net::SocketAddr::ip);
    let local = match peer {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    let forwarded = header_value(req, "X-Forwarded-For")
        .and_then(|v| v.rsplit(',').next())
        .and_then(|ip| ip.trim().parse().ok());
    match forwarded {
        Some(ip) if local => ip,
        _ => peer,
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Reads a JSON body of at most [`MAX_JSON`] bytes.
fn read_json<T: DeserializeOwned>(req: &mut Request) -> Answer<T> {
    let mut body = Vec::new();
    req.as_reader()
        .take(MAX_JSON + 1)
        .read_to_end(&mut body)
        .map_err(|e| Reply::error(400, format!("reading the body: {e}")))?;
    if body.len() as u64 > MAX_JSON {
        return Err(Reply::error(400, "body over 64 KiB"));
    }
    serde_json::from_slice(&body).map_err(|e| Reply::error(400, format!("bad JSON: {e}")))
}

#[derive(Debug, Deserialize)]
struct PublishBody {
    game: String,
    version: String,
    import: String,
    #[serde(default)]
    delete_import: bool,
}

#[derive(Debug, Deserialize)]
struct GcBody {
    #[serde(default = "default_keep")]
    keep: usize,
}

fn default_keep() -> usize {
    2
}

#[derive(Debug, Deserialize)]
struct TokenBody {
    name: String,
    games: Vec<String>,
}

impl Admin {
    /// Starts the publish worker; creates the import dir if set.
    pub(crate) fn new(mut config: AdminConfig, lib: &Library) -> Result<Self> {
        if let Some(dir) = &config.import {
            std::fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.clone(),
                source,
            })?;
        }
        if let Some(origin) = &mut config.origin {
            while origin.ends_with('/') {
                origin.pop();
            }
        }
        Ok(Self {
            config,
            limiter: Limiter::default(),
            jobs: Jobs::start(lib.clone())?,
            uploads: Uploads::default(),
            tokens: Mutex::new(()),
        })
    }

    /// Answers a request under `/admin/`; also returns who made it, for the log.
    pub(crate) fn answer(
        &self,
        req: &mut Request,
        lib: &Library,
        path: &str,
    ) -> (ResponseBox, String) {
        let parts: Vec<&str> = path.split('/').skip(1).collect();
        if let ["admin", "v1", "uploads", upload, rest @ ..] = parts.as_slice() {
            return self.upload(req, upload, rest);
        }
        let reply = self.api(req, lib, &parts).unwrap_or_else(|e| e);
        let who = if reply.status == 401 || reply.status == 429 {
            "-"
        } else {
            "admin"
        };
        (reply.into_response(), who.into())
    }

    /// The Bearer-key JSON routes.
    fn api(&self, req: &mut Request, lib: &Library, parts: &[&str]) -> Answer {
        let ip = client_ip(req);
        if self.limiter.blocked(ip) {
            return Err(Reply::error(
                429,
                "too many failed attempts; retry in a minute",
            ));
        }
        let key = crate::http::bearer(req).filter(|k| self.config.key.matches(k));
        if key.is_none() {
            self.limiter.fail(ip);
            tracing::warn!("admin: bad key from {ip}");
            return Err(Reply::error(401, "missing or wrong admin key")
                .header("WWW-Authenticate", "Bearer".into()));
        }
        let ["admin", "v1", route @ ..] = parts else {
            return Err(Reply::error(404, "no such route"));
        };
        match (req.method(), route) {
            (Method::Get, ["games"]) => Self::games(lib),
            (Method::Get, ["imports"]) => Ok(Reply::json(200, &imports::list(self.import()?)?)),
            (Method::Delete, ["imports", name]) => self.delete_import(name),
            (Method::Post, ["publish"]) => self.publish(req),
            (Method::Get, ["jobs", id]) => self
                .jobs
                .get(id)
                .map(|job| Reply::json(200, &job))
                .ok_or_else(|| Reply::error(404, "no such job")),
            (Method::Post, ["gc"]) => {
                let body: GcBody = read_json(req)?;
                let done = lib.gc(body.keep)?;
                tracing::info!("admin: gc kept {} versions per game", body.keep);
                Ok(Reply::json(
                    200,
                    &json!({
                        "versions": done.versions,
                        "manifests": done.manifests,
                        "chunks": done.chunks,
                        "bytes": done.bytes,
                    }),
                ))
            }
            (Method::Get, ["tokens"]) => {
                let tokens = Tokens::load(&lib.tokens_path())?;
                let list: Vec<_> = tokens
                    .users
                    .iter()
                    .map(|u| json!({ "name": u.name, "games": u.games }))
                    .collect();
                Ok(Reply::json(200, &list))
            }
            (Method::Post, ["tokens"]) => self.add_token(req, lib),
            (Method::Delete, ["tokens", name]) => self.remove_token(lib, name),
            _ => Err(Reply::error(404, "no such route")),
        }
    }

    fn import(&self) -> Answer<&Path> {
        self.config
            .import
            .as_deref()
            .ok_or_else(|| Reply::error(404, "no import dir configured (GAMEFETCH_IMPORT)"))
    }

    fn games(lib: &Library) -> Answer {
        let mut list = Vec::new();
        for game in lib.games()? {
            if let Some(index) = lib.index(&game)? {
                list.push(index);
            }
        }
        Ok(Reply::json(200, &list))
    }

    fn delete_import(&self, name: &str) -> Answer {
        let name = uploads::percent_decode(name)
            .filter(|n| imports::name_ok(n))
            .ok_or_else(|| Reply::error(400, "bad import name"))?;
        if !imports::delete(&self.import()?.join(&name))? {
            return Err(Reply::error(404, format!("no import {name:?}")));
        }
        tracing::info!("admin: deleted import {name}");
        Ok(Reply::empty(204))
    }

    fn publish(&self, req: &mut Request) -> Answer {
        let body: PublishBody = read_json(req)?;
        check_game(&body.game)?;
        if !is_version(&body.version) {
            return Err(Reply::error(400, "bad version: use 1-64 of [A-Za-z0-9._-]"));
        }
        if !imports::name_ok(&body.import) {
            return Err(Reply::error(400, "bad import name"));
        }
        let dir = self.import()?.join(&body.import);
        if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return Err(Reply::error(404, format!("no import {:?}", body.import)));
        }
        let id = self
            .jobs
            .submit(&body.game, &body.version, dir, body.delete_import)?;
        tracing::info!(
            "admin: queued publish {id} of {} {} from {}",
            body.game,
            body.version,
            body.import
        );
        Ok(Reply::json(202, &json!({ "job": id })))
    }

    fn add_token(&self, req: &mut Request, lib: &Library) -> Answer {
        let body: TokenBody = read_json(req)?;
        let name_ok = !body.name.trim().is_empty()
            && body.name.chars().count() <= 64
            && !body.name.chars().any(char::is_control);
        if !name_ok {
            return Err(Reply::error(400, "bad name: 1-64 printable characters"));
        }
        if body.games.is_empty() {
            return Err(Reply::error(
                400,
                "no games: list game ids, or \"*\" for all",
            ));
        }
        for game in body.games.iter().filter(|g| *g != "*") {
            check_game(game)?;
        }
        let _lock = self.tokens.lock().unwrap_or_else(PoisonError::into_inner);
        let path = lib.tokens_path();
        let mut tokens = Tokens::load(&path)?;
        let token = tokens.add(&body.name, body.games)?;
        tokens.save(&path)?;
        tracing::info!("admin: added user {:?}", body.name);
        Ok(Reply::json(201, &json!({ "token": token })))
    }

    fn remove_token(&self, lib: &Library, name: &str) -> Answer {
        let name = uploads::percent_decode(name).ok_or_else(|| Reply::error(400, "bad name"))?;
        let _lock = self.tokens.lock().unwrap_or_else(PoisonError::into_inner);
        let path = lib.tokens_path();
        let mut tokens = Tokens::load(&path)?;
        if !tokens.remove(&name) {
            return Err(Error::NoUser(name).into());
        }
        tokens.save(&path)?;
        tracing::info!("admin: removed user {name:?}");
        Ok(Reply::empty(204))
    }

    /// The ticket upload routes, with CORS for the admin origin.
    fn upload(&self, req: &mut Request, upload: &str, rest: &[&str]) -> (ResponseBox, String) {
        let cors = header_value(req, "Origin")
            .zip(self.config.origin.as_deref())
            .is_some_and(|(given, allowed)| given == allowed);
        let origin = self.config.origin.clone().unwrap_or_default();
        if *req.method() == Method::Options {
            let mut reply = Reply::empty(204);
            if cors {
                reply = reply
                    .header("Access-Control-Allow-Origin", origin)
                    .header("Access-Control-Allow-Methods", "PUT, HEAD, POST".into())
                    .header(
                        "Access-Control-Allow-Headers",
                        "Authorization, Content-Range, Content-Type".into(),
                    )
                    .header("Access-Control-Max-Age", "600".into());
            }
            return (reply.into_response(), "-".into());
        }
        let mut reply = self.upload_route(req, upload, rest).unwrap_or_else(|e| e);
        if cors {
            reply = reply
                .header("Access-Control-Allow-Origin", origin)
                .header("Access-Control-Expose-Headers", "Upload-Offset".into())
                .header("Vary", "Origin".into());
        }
        let who = if reply.status == 401 { "-" } else { "upload" };
        (reply.into_response(), who.into())
    }

    fn upload_route(&self, req: &mut Request, upload: &str, rest: &[&str]) -> Answer {
        let ticket = header_value(req, "Authorization")
            .and_then(|v| v.strip_prefix("Ticket "))
            .and_then(|t| Ticket::verify(t.trim(), &self.config.key, now()))
            .filter(|t| t.upload == upload)
            .ok_or_else(|| Reply::error(401, "missing, expired or wrong upload ticket"))?;
        let import = self.import()?;
        match (req.method(), rest) {
            (Method::Put, ["files", path @ ..]) => self.uploads.put(req, import, upload, path),
            (Method::Head, ["files", path @ ..]) => Uploads::head(import, upload, path),
            (Method::Post, ["finish"]) => {
                let body = read_json(req)?;
                self.uploads.finish(import, &ticket, &body)
            }
            _ => Err(Reply::error(404, "no such route")),
        }
    }
}

#[cfg(test)]
mod tests;
