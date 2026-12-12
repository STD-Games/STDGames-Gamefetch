//! The admin API over real HTTP, against a server bound on 127.0.0.1.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::{AdminConfig, AdminKey, Ticket, now};
use crate::http::Server;
use crate::library::Library;
use crate::tests::{game_dir, noise, unchunk};
use crate::tokens::Tokens;

const KEY: &str = "0123456789abcdef0123456789abcdef-test";
const ORIGIN: &str = "https://admin.example.org";
const UPLOAD: &str = "00112233445566778899aabbccddeeff";

struct Resp {
    code: u16,
    head: String,
    body: Vec<u8>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (n, v) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("json body")
    }
}

struct Env {
    dir: TempDir,
    server: Arc<Server>,
}

impl Env {
    fn start(admin: bool) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = Library::open(&dir.path().join("lib")).expect("open");
        let mut server = Server::bind(lib, "127.0.0.1:0").expect("bind");
        if admin {
            server = server
                .with_admin(AdminConfig {
                    key: AdminKey::new(KEY.into()).expect("key"),
                    import: Some(dir.path().join("import")),
                    origin: Some(format!("{ORIGIN}/")),
                })
                .expect("admin");
        }
        let server = Arc::new(server);
        let runner = Arc::clone(&server);
        std::thread::spawn(move || runner.run(4));
        Self { dir, server }
    }

    fn import(&self) -> PathBuf {
        self.dir.path().join("import")
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Resp {
        let addr = self.server.addr().expect("addr");
        let mut s = TcpStream::connect(addr).expect("connect");
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n");
        if !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("Content-Length"))
        {
            write!(req, "Content-Length: {}\r\n", body.len()).expect("fmt");
        }
        for (n, v) in headers {
            write!(req, "{n}: {v}\r\n").expect("fmt");
        }
        req += "\r\n";
        s.write_all(req.as_bytes()).expect("send");
        s.write_all(body).expect("send body");
        s.shutdown(Shutdown::Write).expect("shutdown");
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).expect("read");
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("headers");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let code = head[9..12].parse().expect("status");
        let mut body = raw[split + 4..].to_vec();
        if head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            body = unchunk(&body);
        }
        Resp { code, head, body }
    }

    /// An admin call with the key.
    fn admin(&self, method: &str, path: &str, body: Option<&Value>) -> Resp {
        let auth = format!("Bearer {KEY}");
        let body = body.map(ToString::to_string).unwrap_or_default();
        self.send(method, path, &[("Authorization", &auth)], body.as_bytes())
    }

    /// An upload call with `ticket`.
    fn upload(
        &self,
        method: &str,
        path: &str,
        ticket: &str,
        extra: &[(&str, &str)],
        body: &[u8],
    ) -> Resp {
        let auth = format!("Ticket {ticket}");
        let mut headers = vec![("Authorization", auth.as_str())];
        headers.extend_from_slice(extra);
        self.send(method, path, &headers, body)
    }

    fn put(&self, ticket: &str, file: &str, range: &str, body: &[u8]) -> Resp {
        let url = format!("/admin/v1/uploads/{UPLOAD}/files/{file}");
        self.upload("PUT", &url, ticket, &[("Content-Range", range)], body)
    }

    fn wait_job(&self, id: &str) -> Value {
        let started = Instant::now();
        loop {
            let job = self.admin("GET", &format!("/admin/v1/jobs/{id}"), None);
            assert_eq!(job.code, 200);
            let job = job.json();
            if job["state"] == "done" || job["state"] == "failed" {
                return job;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "job stuck");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn ticket(upload: &str, version: &str, expiry: u64) -> String {
    Ticket {
        upload: upload.into(),
        game: "demo".into(),
        version: version.into(),
        expiry,
    }
    .sign(&AdminKey::new(KEY.into()).expect("key"))
}

#[test]
fn admin_routes_are_404_without_a_key() {
    let env = Env::start(false);
    let resp = env.admin("GET", "/admin/v1/games", None);
    assert_eq!((resp.code, resp.body.len()), (404, 0));
    let t = ticket(UPLOAD, "1", now() + 60);
    assert_eq!(env.put(&t, "a", "bytes 0-0/1", b"x").code, 404);
    let url = format!("/admin/v1/uploads/{UPLOAD}/finish");
    assert_eq!(
        env.send("OPTIONS", &url, &[("Origin", ORIGIN)], b"").code,
        404
    );
    assert_eq!(env.send("GET", "/v1/games", &[], b"").code, 401);
}

#[test]
fn a_bad_key_gets_401_then_429() {
    let env = Env::start(true);
    assert_eq!(env.admin("GET", "/admin/v1/games", None).code, 200);
    let bad = env.send("GET", "/admin/v1/games", &[], b"");
    assert_eq!(bad.code, 401);
    assert!(bad.json()["error"].is_string());
    for _ in 0..9 {
        let wrong = format!("Bearer {KEY}x");
        let resp = env.send("GET", "/admin/v1/games", &[("Authorization", &wrong)], b"");
        assert_eq!(resp.code, 401);
    }
    // Ten failures: even the right key is refused for a minute.
    assert_eq!(env.admin("GET", "/admin/v1/games", None).code, 429);
}

#[test]
fn tokens_are_added_listed_and_removed() {
    let env = Env::start(true);
    let body = json!({ "name": "alice", "games": ["demo"] });
    let added = env.admin("POST", "/admin/v1/tokens", Some(&body));
    assert_eq!(added.code, 201);
    let token = added.json()["token"].as_str().expect("token").to_string();
    assert!(token.starts_with("stdg_"));
    let tokens = Tokens::load(&env.dir.path().join("lib/tokens.toml")).expect("load");
    assert!(tokens.user(&token).is_some_and(|u| u.may("demo")));

    assert_eq!(env.admin("POST", "/admin/v1/tokens", Some(&body)).code, 409);
    let bad = json!({ "name": "bob", "games": ["Bad/Game"] });
    assert_eq!(env.admin("POST", "/admin/v1/tokens", Some(&bad)).code, 400);
    let list = env.admin("GET", "/admin/v1/tokens", None);
    assert_eq!(list.json(), json!([{ "name": "alice", "games": ["demo"] }]));

    assert_eq!(
        env.admin("DELETE", "/admin/v1/tokens/alice", None).code,
        204
    );
    assert_eq!(
        env.admin("DELETE", "/admin/v1/tokens/alice", None).code,
        404
    );
    assert_eq!(env.admin("GET", "/admin/v1/tokens", None).json(), json!([]));
}

#[test]
fn publish_jobs_run_and_the_game_is_served() {
    let env = Env::start(true);
    game_dir(&env.import().join("demo-1"), "v1");
    std::fs::create_dir_all(env.import().join(".uploads/x")).expect("mkdir");
    let imports = env.admin("GET", "/admin/v1/imports", None);
    assert_eq!(imports.code, 200);
    let imports = imports.json();
    assert_eq!(imports.as_array().map(Vec::len), Some(1));
    assert_eq!(imports[0]["name"], "demo-1");
    assert_eq!(imports[0]["files"], 2);
    assert_eq!(imports[0]["size"], (3 << 20) + 1000);

    let missing = json!({ "game": "demo", "version": "1", "import": "nope" });
    assert_eq!(
        env.admin("POST", "/admin/v1/publish", Some(&missing)).code,
        404
    );
    let bad = json!({ "game": "Demo", "version": "1", "import": "demo-1" });
    assert_eq!(env.admin("POST", "/admin/v1/publish", Some(&bad)).code, 400);
    let sneaky = json!({ "game": "demo", "version": "1", "import": "../lib" });
    assert_eq!(
        env.admin("POST", "/admin/v1/publish", Some(&sneaky)).code,
        400
    );

    let body = json!({ "game": "demo", "version": "1", "import": "demo-1", "delete_import": true });
    let queued = env.admin("POST", "/admin/v1/publish", Some(&body));
    assert_eq!(queued.code, 202);
    let id = queued.json()["job"].as_str().expect("id").to_string();
    let job = env.wait_job(&id);
    assert_eq!(job["state"], "done", "{job}");
    assert_eq!(
        (job["game"].clone(), job["version"].clone()),
        (json!("demo"), json!("1"))
    );
    assert!(
        job["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("demo 1: "))
    );
    assert!(!env.import().join("demo-1").exists());
    assert_eq!(env.admin("GET", "/admin/v1/jobs/nope", None).code, 404);

    let games = env.admin("GET", "/admin/v1/games", None).json();
    assert_eq!(games[0]["game"], "demo");
    assert_eq!(games[0]["versions"][0]["version"], "1");
    assert_eq!(games[0]["versions"][0]["size"], (3 << 20) + 1000);

    // The download API picks the game up within its 2 s reload.
    let token = env
        .admin(
            "POST",
            "/admin/v1/tokens",
            Some(&json!({ "name": "p", "games": ["*"] })),
        )
        .json()["token"]
        .as_str()
        .expect("token")
        .to_string();
    let auth = format!("Bearer {token}");
    let started = Instant::now();
    loop {
        let resp = env.send("GET", "/v1/games", &[("Authorization", &auth)], b"");
        if resp.code == 200 && resp.json()[0]["game"] == "demo" {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "not served");
        std::thread::sleep(Duration::from_millis(200));
    }

    let gc = env.admin("POST", "/admin/v1/gc", Some(&json!({ "keep": 1 })));
    assert_eq!(gc.code, 200);
    assert_eq!(gc.json()["versions"], 0);
}

#[test]
fn imports_are_deleted_by_safe_name_only() {
    let env = Env::start(true);
    std::fs::create_dir_all(env.import().join("old build")).expect("mkdir");
    assert_eq!(env.admin("DELETE", "/admin/v1/imports/..", None).code, 400);
    assert_eq!(
        env.admin("DELETE", "/admin/v1/imports/.uploads", None).code,
        400
    );
    assert_eq!(
        env.admin("DELETE", "/admin/v1/imports/a%2Fb", None).code,
        400
    );
    assert_eq!(
        env.admin("DELETE", "/admin/v1/imports/old%20build", None)
            .code,
        204
    );
    assert!(!env.import().join("old build").exists());
    assert_eq!(
        env.admin("DELETE", "/admin/v1/imports/old%20build", None)
            .code,
        404
    );
}

#[test]
fn bad_tickets_get_401() {
    let env = Env::start(true);
    let file = |t: &str| env.put(t, "a.bin", "bytes 0-0/1", b"x").code;
    assert_eq!(file("garbage"), 401);
    assert_eq!(file(&ticket(UPLOAD, "1", now() - 1)), 401);
    let other = ticket("ffeeddccbbaa99887766554433221100", "1", now() + 60);
    assert_eq!(file(&other), 401);
    let good = ticket(UPLOAD, "1", now() + 60);
    let mut tampered = good.clone();
    let last = if tampered.ends_with('0') { "1" } else { "0" };
    tampered.replace_range(tampered.len() - 1.., last);
    assert_eq!(file(&tampered), 401);
    let other_game = good.replacen(":demo:", ":demo2:", 1);
    assert_eq!(file(&other_game), 401);
    let url = format!("/admin/v1/uploads/{UPLOAD}/files/a.bin");
    let no_auth = env.send("PUT", &url, &[("Content-Range", "bytes 0-0/1")], b"x");
    assert_eq!(no_auth.code, 401);
    assert_eq!(file(&good), 204);
}

#[test]
fn upload_paths_and_chunks_are_checked() {
    let env = Env::start(true);
    let t = ticket(UPLOAD, "2", now() + 3600);
    for bad in [
        "..",
        "a/../b",
        "/etc/passwd",
        "a%5Cb",
        "a%2Fb",
        "a%00b",
        "a/./b",
    ] {
        let resp = env.put(&t, bad, "bytes 0-0/1", b"x");
        assert_eq!(resp.code, 400, "{bad}");
    }
    let resp = env.put(&t, "a", "bytes 0-9/5", &[0; 10]);
    assert_eq!(resp.code, 400);
    assert_eq!(env.put(&t, "a", "bytes 0-9/100", &[0; 5]).code, 400);

    // A chunk over 16 MiB is refused before its body is read.
    let big = (16 << 20) + 1;
    let range = format!("bytes 0-{}/{}", big - 1, big);
    let url = format!("/admin/v1/uploads/{UPLOAD}/files/big.bin");
    let len = big.to_string();
    let headers = [
        ("Content-Range", range.as_str()),
        ("Content-Length", len.as_str()),
    ];
    assert_eq!(env.upload("PUT", &url, &t, &headers, b"").code, 413);
    assert!(
        !env.import()
            .join(".uploads")
            .join(UPLOAD)
            .join("big.bin")
            .exists()
    );
}

#[test]
fn uploads_resume_finish_and_publish() {
    let env = Env::start(true);
    let t = ticket(UPLOAD, "2", now() + 3600);
    let data = noise("upload", 3000);
    let file = "data/my%20file.bin";
    let head = |env: &Env| {
        let url = format!("/admin/v1/uploads/{UPLOAD}/files/{file}");
        let resp = env.upload("HEAD", &url, &t, &[], b"");
        assert_eq!(resp.code, 200);
        resp.header("Upload-Offset").map(str::to_string)
    };
    assert_eq!(head(&env).as_deref(), Some("0"));
    let first = env.put(&t, file, "bytes 0-999/3000", &data[..1000]);
    assert_eq!(first.code, 204);
    assert_eq!(first.header("Upload-Offset"), Some("1000"));
    assert_eq!(head(&env).as_deref(), Some("1000"));

    let again = env.put(&t, file, "bytes 0-999/3000", &data[..1000]);
    assert_eq!(again.code, 409);
    assert_eq!(again.header("Upload-Offset"), Some("1000"));
    let skip = env.put(&t, file, "bytes 2000-2999/3000", &data[2000..]);
    assert_eq!(
        (skip.code, skip.header("Upload-Offset")),
        (409, Some("1000"))
    );

    let tail = env.put(&t, file, "bytes 1000-2999/3000", &data[1000..]);
    assert_eq!(
        (tail.code, tail.header("Upload-Offset")),
        (204, Some("3000"))
    );
    assert_eq!(head(&env).as_deref(), Some("3000"));
    let empty = env.put(&t, "empty.cfg", "bytes */0", b"");
    assert_eq!(
        (empty.code, empty.header("Upload-Offset")),
        (204, Some("0"))
    );

    let finish = format!("/admin/v1/uploads/{UPLOAD}/finish");
    let wrong = json!({ "files": [
        { "path": "data/my file.bin", "size": 2999 },
        { "path": "empty.cfg", "size": 0 },
    ] });
    let resp = env.upload("POST", &finish, &t, &[], wrong.to_string().as_bytes());
    assert_eq!(resp.code, 409);
    assert!(
        resp.json()["error"]
            .as_str()
            .is_some_and(|e| e.contains("2999"))
    );
    let missing = json!({ "files": [{ "path": "nope.bin", "size": 1 }] });
    let resp = env.upload("POST", &finish, &t, &[], missing.to_string().as_bytes());
    assert_eq!(resp.code, 409);
    let absolute = json!({ "files": [{ "path": "/etc/passwd", "size": 1 }] });
    let resp = env.upload("POST", &finish, &t, &[], absolute.to_string().as_bytes());
    assert_eq!(resp.code, 400);

    let right = json!({ "files": [
        { "path": "data/my file.bin", "size": 3000 },
        { "path": "empty.cfg", "size": 0 },
    ] });
    let resp = env.upload("POST", &finish, &t, &[], right.to_string().as_bytes());
    assert_eq!(resp.code, 200);
    assert_eq!(resp.json(), json!({ "import": "demo-2" }));
    let moved = env.import().join("demo-2");
    assert_eq!(
        std::fs::read(moved.join("data/my file.bin")).expect("read"),
        data
    );
    assert!(!env.import().join(".uploads").join(UPLOAD).exists());
    let resp = env.upload("POST", &finish, &t, &[], right.to_string().as_bytes());
    assert_eq!(resp.code, 409);

    // A second upload of the same version cannot overwrite the first.
    let second = "0f".repeat(16);
    let t2 = ticket(&second, "2", now() + 3600);
    let url = format!("/admin/v1/uploads/{second}/files/x");
    let resp = env.upload("PUT", &url, &t2, &[("Content-Range", "bytes */0")], b"");
    assert_eq!(resp.code, 204);
    let url = format!("/admin/v1/uploads/{second}/finish");
    let resp = env.upload("POST", &url, &t2, &[], br#"{"files":[]}"#);
    assert_eq!(resp.code, 409);

    let body = json!({ "game": "demo", "version": "2", "import": "demo-2" });
    let queued = env.admin("POST", "/admin/v1/publish", Some(&body));
    assert_eq!(queued.code, 202);
    let job = env.wait_job(queued.json()["job"].as_str().expect("id"));
    assert_eq!(job["state"], "done", "{job}");
    assert!(moved.exists(), "kept without delete_import");
    let games = env.admin("GET", "/admin/v1/games", None).json();
    assert_eq!(games[0]["versions"][0]["size"], 3000);
}

#[test]
fn staged_paths_never_follow_symlinks() {
    let env = Env::start(true);
    let outside = env.dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("mkdir");
    let staging = env.import().join(".uploads").join(UPLOAD);
    std::fs::create_dir_all(&staging).expect("mkdir");
    std::os::unix::fs::symlink(&outside, staging.join("evil")).expect("symlink");
    std::os::unix::fs::symlink(outside.join("f"), staging.join("f")).expect("symlink");

    let t = ticket(UPLOAD, "1", now() + 60);
    assert_eq!(env.put(&t, "evil/x", "bytes 0-0/1", b"x").code, 400);
    assert_eq!(env.put(&t, "f", "bytes 0-0/1", b"x").code, 400);
    let url = format!("/admin/v1/uploads/{UPLOAD}/files/evil/x");
    assert_eq!(env.upload("HEAD", &url, &t, &[], b"").code, 400);
    assert!(!outside.join("x").exists() && !outside.join("f").exists());
}

#[test]
fn cors_only_on_upload_routes_for_the_admin_origin() {
    let env = Env::start(true);
    let url = format!("/admin/v1/uploads/{UPLOAD}/files/a.bin");
    let pre = env.send("OPTIONS", &url, &[("Origin", ORIGIN)], b"");
    assert_eq!(pre.code, 204);
    assert_eq!(pre.header("Access-Control-Allow-Origin"), Some(ORIGIN));
    assert_eq!(
        pre.header("Access-Control-Allow-Methods"),
        Some("PUT, HEAD, POST")
    );
    assert_eq!(
        pre.header("Access-Control-Allow-Headers"),
        Some("Authorization, Content-Range, Content-Type")
    );
    assert_eq!(pre.header("Access-Control-Max-Age"), Some("600"));

    let foreign = env.send("OPTIONS", &url, &[("Origin", "https://evil.example")], b"");
    assert_eq!(foreign.header("Access-Control-Allow-Origin"), None);

    let t = ticket(UPLOAD, "1", now() + 60);
    let origin = [("Origin", ORIGIN), ("Content-Range", "bytes 0-0/1")];
    let put = env.upload("PUT", &url, &t, &origin, b"x");
    assert_eq!(put.code, 204);
    assert_eq!(put.header("Access-Control-Allow-Origin"), Some(ORIGIN));
    assert_eq!(
        put.header("Access-Control-Expose-Headers"),
        Some("Upload-Offset")
    );
    assert_eq!(put.header("Vary"), Some("Origin"));
    // Errors carry them too, so the browser can read Upload-Offset.
    let conflict = env.upload("PUT", &url, &t, &origin, b"x");
    assert_eq!(conflict.code, 409);
    assert_eq!(conflict.header("Access-Control-Allow-Origin"), Some(ORIGIN));

    let other = [
        ("Origin", "https://evil.example"),
        ("Content-Range", "bytes 1-1/2"),
    ];
    let put = env.upload("PUT", &url, &t, &other, b"y");
    assert_eq!(put.code, 204);
    assert_eq!(put.header("Access-Control-Allow-Origin"), None);
    assert_eq!(put.header("Vary"), None);

    let auth = format!("Bearer {KEY}");
    let api = env.send(
        "GET",
        "/admin/v1/games",
        &[("Authorization", &auth), ("Origin", ORIGIN)],
        b"",
    );
    assert_eq!(api.code, 200);
    assert_eq!(api.header("Access-Control-Allow-Origin"), None);
    let api = env.send("OPTIONS", "/admin/v1/games", &[("Origin", ORIGIN)], b"");
    assert_eq!(api.header("Access-Control-Allow-Origin"), None);
}
