use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

use stdg_depot::{Id, Manifest};

use crate::http::Server;
use crate::library::Library;

pub(crate) fn noise(seed: &str, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    let mut state = Id::of(seed.as_bytes()).0;
    for block in out.chunks_mut(32) {
        state = Id::of(&state).0;
        block.copy_from_slice(&state[..block.len()]);
    }
    out
}

pub(crate) fn game_dir(root: &Path, seed: &str) {
    std::fs::create_dir_all(root.join("data")).expect("mkdir");
    std::fs::write(root.join("data/big.pak"), noise("big", 3 << 20)).expect("write");
    std::fs::write(root.join("save.cfg"), noise(seed, 1000)).expect("write");
}

#[test]
fn publish_adds_only_new_chunks_and_gc_drops_old_ones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let lib = Library::open(&dir.path().join("lib")).expect("open");
    let game = dir.path().join("game");
    game_dir(&game, "v1");
    let first = lib.publish("demo", "1", &game, 2).expect("publish");
    assert!(first.new_chunks >= 2 && !first.unchanged);
    assert!(lib.publish("demo", "1", &game, 2).expect("again").unchanged);

    game_dir(&game, "v2");
    let second = lib.publish("demo", "2", &game, 2).expect("publish");
    assert_eq!(second.new_chunks, 1);
    let index = lib.index("demo").expect("index").expect("some");
    assert_eq!(index.latest, second.manifest);
    assert_eq!(index.versions.len(), 2);

    let gone = lib.gc(1).expect("gc");
    assert_eq!((gone.versions, gone.manifests, gone.chunks), (1, 1, 1));
    let kept = lib.manifest(&second.manifest).expect("manifest");
    for c in kept.unique_chunks() {
        assert!(lib.chunk_path(&c.id).exists());
    }
    assert!(lib.publish("Bad/Name", "1", &game, 1).is_err());
}

/// A request through a local proxy, for the client at `ip`.
fn get(server: &Server, path: &str, ip: Option<&str>, range: Option<&str>) -> (u16, Vec<u8>) {
    let addr = server.addr().expect("addr");
    let mut s = TcpStream::connect(addr).expect("connect");
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n");
    if let Some(ip) = ip {
        write!(req, "X-Forwarded-For: 10.9.9.9, {ip}\r\n").expect("fmt");
    }
    if let Some(r) = range {
        write!(req, "Range: {r}\r\n").expect("fmt");
    }
    req += "\r\n";
    s.write_all(req.as_bytes()).expect("send");
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).expect("read");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("headers");
    let head = String::from_utf8_lossy(&raw[..split]);
    let code = head[9..12].parse().expect("status");
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = unchunk(&body);
    }
    (code, body)
}

pub(crate) fn unchunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .expect("size line");
        let size =
            usize::from_str_radix(std::str::from_utf8(&data[..line]).expect("utf8").trim(), 16)
                .expect("hex");
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&data[line + 2..line + 2 + size]);
        data = &data[line + 4 + size..];
    }
}

fn serve(lib: Library, allowed: &str) -> Arc<Server> {
    let allowed = allowed.parse().expect("allowed");
    let server = Arc::new(Server::bind(lib, "127.0.0.1:0", allowed).expect("bind"));
    let runner = Arc::clone(&server);
    std::thread::spawn(move || runner.run(2));
    server
}

#[test]
fn serves_games_to_allowed_ips_without_a_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let lib = Library::open(&dir.path().join("lib")).expect("open");
    let game = dir.path().join("a");
    game_dir(&game, "a");
    let server = serve(lib.clone(), "203.0.113.0/24");
    let player = Some("203.0.113.7");
    assert_eq!(
        get(&server, "/v1/games", player, None),
        (200, b"[]".to_vec())
    );

    // A publish shows at once.
    let demo = lib
        .publish("demo", "1", &game, 2)
        .expect("publish")
        .manifest;
    let (code, body) = get(&server, "/v1/games", player, None);
    assert_eq!(code, 200);
    let list: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(list.as_array().map(Vec::len), Some(1));
    assert_eq!(list[0]["latest"], demo.to_string());
    assert_eq!(get(&server, "/v1/games/demo", player, None).0, 200);

    let (code, bytes) = get(&server, &format!("/v1/manifests/{demo}"), player, None);
    assert_eq!(code, 200);
    let manifest = Manifest::from_bytes(&bytes, &demo).expect("manifest");
    let chunk = manifest.files[0].chunks[0];
    let url = format!("/v1/chunks/{}", chunk.id);
    let (code, packed) = get(&server, &url, player, None);
    assert_eq!(code, 200);
    stdg_depot::unpack(&packed, &chunk).expect("unpack");
    let (code, part) = get(&server, &url, player, Some("bytes=10-19"));
    assert_eq!((code, part.as_slice()), (206, &packed[10..20]));

    let absent = Id::of(b"absent");
    for path in [
        "/v1/games/other".to_string(),
        "/v1/games/../chunks".to_string(),
        format!("/v1/manifests/{absent}"),
        format!("/v1/chunks/{absent}"),
    ] {
        assert_eq!(get(&server, &path, player, None).0, 404, "{path}");
    }

    // Anyone else is told the address to allow, and nothing more.
    let stranger = Some("198.51.100.1");
    for path in ["/v1/games", "/v1/games/demo", url.as_str(), "/nope"] {
        assert_eq!(
            get(&server, path, stranger, None),
            (403, b"198.51.100.1".to_vec()),
            "{path}"
        );
    }
    // Without a proxy, the peer's own address counts.
    assert_eq!(
        get(&server, "/v1/games", None, None),
        (403, b"127.0.0.1".to_vec())
    );
}

#[test]
fn healthz_answers_any_address() {
    let dir = tempfile::tempdir().expect("tempdir");
    let lib = Library::open(&dir.path().join("lib")).expect("open");
    let server = serve(lib, "203.0.113.0/24");
    assert_eq!(get(&server, "/healthz", None, None), (200, b"ok".to_vec()));
    assert_eq!(get(&server, "/healthz/x", None, None).0, 403);
}
