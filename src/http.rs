//! The HTTP API: game indexes, manifests and chunks for allowed addresses.

use std::fs::File;
use std::io::{Read, Seek as _, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::time::Instant;

use serde_json::json;
use stdg_depot::Id;
use tiny_http::{Header, Method, Request, Response, ResponseBox, StatusCode};

use crate::admin::{Admin, AdminConfig, header_value};
use crate::allow::AllowedIps;
use crate::error::{Error, Result};
use crate::library::{Library, check_game};

/// A bound server.
pub struct Server {
    http: tiny_http::Server,
    lib: Library,
    allowed: AllowedIps,
    admin: Option<Admin>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("addr", &self.addr())
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Listens on `addr`, serving `lib` to `allowed` clients.
    pub fn bind(lib: Library, addr: &str, allowed: AllowedIps) -> Result<Self> {
        let http = listen(addr)
            .map_err(Into::into)
            .and_then(|listener| tiny_http::Server::from_listener(listener, None))
            .map_err(|source| Error::Bind {
                addr: addr.to_string(),
                source,
            })?;
        Ok(Self {
            http,
            lib,
            allowed,
            admin: None,
        })
    }

    /// Turns on the admin API under `/admin/`, and starts its publish worker.
    ///
    /// Without it, every `/admin/` request gets an empty 404.
    pub fn with_admin(mut self, config: AdminConfig) -> Result<Self> {
        self.admin = Some(Admin::new(config, &self.lib)?);
        Ok(self)
    }

    /// The address it listens on.
    pub fn addr(&self) -> Option<SocketAddr> {
        self.http.server_addr().to_ip()
    }

    /// Answers requests on `threads` threads, until the process ends.
    pub fn run(&self, threads: usize) {
        std::thread::scope(|s| {
            for _ in 0..threads.max(1) {
                s.spawn(|| {
                    while let Ok(mut req) = self.http.recv() {
                        let started = Instant::now();
                        let (resp, who) = self.answer(&mut req);
                        let status = resp.status_code().0;
                        let url = req.url().to_string();
                        if let Err(e) = req.respond(resp) {
                            tracing::debug!("{url}: {e}");
                        }
                        let ms = started.elapsed().as_millis();
                        if url.starts_with("/v1/chunks/") {
                            tracing::debug!("{who} {url} {status} {ms}ms");
                        } else {
                            tracing::info!("{who} {url} {status} {ms}ms");
                        }
                    }
                });
            }
        });
    }

    fn answer(&self, req: &mut Request) -> (ResponseBox, String) {
        let path = req.url().split('?').next().unwrap_or_default().to_string();
        if path == "/admin" || path.starts_with("/admin/") {
            return match &self.admin {
                Some(admin) => admin.answer(req, &self.lib, &path),
                None => (status(404), "-".into()),
            };
        }
        let path = path.as_str();
        if !matches!(req.method(), Method::Get | Method::Head) {
            return (status(405), "-".into());
        }
        // Liveness probe for Docker and proxies: any address, no library access.
        if path == "/healthz" {
            let resp = Response::from_string("ok").boxed();
            return (with(resp, "Content-Type", "text/plain"), "-".into());
        }
        let ip = client_ip(req);
        if !self.allowed.contains(ip) {
            tracing::warn!("{ip} is not an allowed IP");
            // The address seen, so players can tell the admin which to allow.
            let resp = Response::from_string(ip.to_string())
                .with_status_code(403)
                .boxed();
            return (with(resp, "Content-Type", "text/plain"), ip.to_string());
        }
        let parts: Vec<&str> = path.split('/').skip(1).collect();
        let range = header_value(req, "Range");
        let resp = match parts.as_slice() {
            ["v1", "games"] => self.games(),
            ["v1", "games", game] if check_game(game).is_ok() => {
                file(&self.lib.index_path(game), None, "application/json", false)
            }
            ["v1", "manifests", id] => match id.parse::<Id>() {
                Ok(id) => file(
                    &self.lib.manifest_path(&id),
                    range,
                    "application/json",
                    true,
                ),
                Err(_) => status(404),
            },
            ["v1", "chunks", id] => match id.parse::<Id>() {
                Ok(id) => file(&self.lib.chunk_path(&id), range, "application/zstd", true),
                Err(_) => status(404),
            },
            _ => status(404),
        };
        (resp, ip.to_string())
    }

    fn games(&self) -> ResponseBox {
        let mut list = Vec::new();
        for game in self.lib.games().unwrap_or_default() {
            if let Ok(Some(index)) = self.lib.index(&game) {
                let latest = index.versions.iter().find(|v| v.manifest == index.latest);
                list.push(json!({
                    "game": game,
                    "latest": index.latest,
                    "version": latest.map(|v| v.version.as_str()),
                    "size": latest.map(|v| v.size),
                }));
            }
        }
        let resp = Response::from_data(serde_json::to_vec(&list).unwrap_or_default()).boxed();
        with(resp, "Content-Type", "application/json")
    }
}

/// Listens on `addr`; accepted connections inherit `TCP_NODELAY`. Without it
/// the end of most answers waits for the client's delayed ACK, 40 ms each.
fn listen(addr: &str) -> std::io::Result<TcpListener> {
    let listener = TcpListener::bind(addr)?;
    socket2::SockRef::from(&listener).set_tcp_nodelay(true)?;
    Ok(listener)
}

/// The client's IP: the socket peer, or for a local proxy (loopback or
/// private peer) the last `X-Forwarded-For` entry, the one the proxy added.
pub(crate) fn client_ip(req: &Request) -> IpAddr {
    let peer = req
        .remote_addr()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), SocketAddr::ip)
        .to_canonical();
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

pub(crate) fn bearer(req: &Request) -> Option<&str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))?
        .value
        .as_str()
        .strip_prefix("Bearer ")
        .map(str::trim)
}

fn header(name: &str, value: &str) -> Option<Header> {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).ok()
}

pub(crate) fn with(resp: ResponseBox, name: &str, value: &str) -> ResponseBox {
    match header(name, value) {
        Some(h) => resp.with_header(h),
        None => resp,
    }
}

pub(crate) fn status(code: u16) -> ResponseBox {
    Response::empty(code).boxed()
}

/// A file, or a byte range of it; `immutable` content is named by its hash.
fn file(path: &Path, range: Option<&str>, kind: &str, immutable: bool) -> ResponseBox {
    let Ok(mut f) = File::open(path) else {
        return status(404);
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return status(500);
    };
    let mut headers: Vec<Header> = [("Content-Type", kind), ("Accept-Ranges", "bytes")]
        .into_iter()
        .filter_map(|(n, v)| header(n, v))
        .collect();
    if immutable {
        headers.extend(header(
            "Cache-Control",
            "private, max-age=31536000, immutable",
        ));
    }
    let Some(range) = range else {
        return Response::new(
            StatusCode(200),
            headers,
            Box::new(f) as Box<dyn Read + Send>,
            usize::try_from(len).ok(),
            None,
        )
        .boxed();
    };
    let Some((start, end)) = parse_range(range, len) else {
        return with(status(416), "Content-Range", &format!("bytes */{len}"));
    };
    if f.seek(SeekFrom::Start(start)).is_err() {
        return status(500);
    }
    headers.extend(header(
        "Content-Range",
        &format!("bytes {start}-{end}/{len}"),
    ));
    let count = end - start + 1;
    Response::new(
        StatusCode(206),
        headers,
        Box::new(f.take(count)) as Box<dyn Read + Send>,
        usize::try_from(count).ok(),
        None,
    )
    .boxed()
}

/// `bytes=a-b`, `bytes=a-` or `bytes=-n`, as an inclusive range within `len`.
fn parse_range(range: &str, len: u64) -> Option<(u64, u64)> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = match (start.trim(), end.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.checked_sub(n.min(len))?, len.checked_sub(1)?)
        }
        (a, "") => (a.parse().ok()?, len.checked_sub(1)?),
        (a, b) => (
            a.parse().ok()?,
            b.parse::<u64>().ok()?.min(len.checked_sub(1)?),
        ),
    };
    (start <= end && end < len).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::{listen, parse_range};

    #[test]
    fn connections_send_without_delay() {
        let listener = listen("127.0.0.1:0").expect("listen");
        let addr = listener.local_addr().expect("addr");
        let _client = std::net::TcpStream::connect(addr).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");
        assert!(accepted.nodelay().expect("option"));
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=5-1", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }
}
