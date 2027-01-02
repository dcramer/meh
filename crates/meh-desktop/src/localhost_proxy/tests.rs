use super::{
    Connect, LocalhostProxies, Loopback, MOST_LISTENERS, RemotePort, access::ENTRY_PATH,
    is_answered,
};
use meh_client::local_host::LocalHost;
use meh_link::{
    pairing::DeviceKind,
    shared::{Device, State},
    tunnel::Tunnel,
};
use meh_proto::id::DeviceId;
use serde_json::json;
use std::{
    net::Ipv4Addr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _, copy_bidirectional},
    net::{TcpListener, TcpStream},
};

const PAGE: &str = "http://localhost:5173/app?a=1#top";

#[derive(Clone)]
struct DevServer {
    port: u16,
    heard: Arc<Mutex<Vec<String>>>,
    connections: Arc<AtomicUsize>,
}

impl DevServer {
    async fn start(answer: &'static str) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server = Self {
            port: listener.local_addr().unwrap().port(),
            heard: Arc::default(),
            connections: Arc::default(),
        };
        let its = server.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                its.connections.fetch_add(1, Relaxed);
                let heard = its.heard.clone();
                tokio::spawn(async move {
                    while let Some(head) = head(&mut stream).await {
                        let upgrades = head.contains("upgrade: websocket");
                        heard.lock().unwrap().push(head);
                        if upgrades {
                            let agreed = "HTTP/1.1 101 Switching Protocols\r\nconnection: Upgrade\r\nupgrade: websocket\r\n\r\n";
                            stream.write_all(agreed.as_bytes()).await.unwrap();
                            let mut said = [0; 4];
                            stream.read_exact(&mut said).await.unwrap();
                            said.reverse();
                            stream.write_all(&said).await.unwrap();
                            return;
                        }
                        stream.write_all(answer.as_bytes()).await.unwrap();
                    }
                });
            }
        });
        server
    }

    fn connect(&self) -> Connect {
        let port = self.port;
        Arc::new(move || {
            Box::pin(async move {
                let server = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
                let mut server = server.map_err(|error| error.to_string())?;
                let (near, outgoing) = Tunnel::begin();
                let (far, incoming) = Tunnel::begin();
                let mut far = far.open(outgoing);
                tokio::spawn(async move { copy_bidirectional(&mut server, &mut far).await });
                Ok(near.open(incoming))
            })
        })
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }
}

async fn head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.ok()?);
    }
    Some(String::from_utf8(head).unwrap().to_ascii_lowercase())
}

fn device(at: u64) -> DeviceId {
    serde_json::from_value(json!(format!("{at:026}"))).unwrap()
}

fn host(name: &str) -> LocalHost {
    let its: Device = serde_json::from_value(json!({
        "name": name, "kind": DeviceKind::Computer,
        "key": meh_link::keys::DeviceKey::generate().public(), "gateway": null,
    }))
    .unwrap();
    let mut state = State::default();
    state.devices.insert(device(1), its);
    LocalHost::of(&state, device(1)).unwrap()
}

fn remote(at: u64, port: u16, connect: Connect) -> RemotePort {
    RemotePort {
        device: device(at),
        port,
        host: host("atlas"),
        connect,
    }
}

struct Browser {
    port: u16,
    cookie: String,
}

const PAGE_LOAD: &str =
    "Sec-Fetch-Site: none\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\n";

impl Browser {
    async fn ask(&self, target: &str, headers: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port))
            .await
            .unwrap();
        let response = self.ask_on(&mut stream, target, headers).await;
        (stream, response)
    }

    async fn ask_on(&self, stream: &mut TcpStream, target: &str, headers: &str) -> String {
        let Self { port, cookie } = self;
        let host = match headers.contains("Host: ") {
            true => String::new(),
            false => format!("Host: atlas.meh.localhost:{port}\r\n"),
        };
        let asked = format!("GET {target} HTTP/1.1\r\n{host}Cookie: {cookie}\r\n{headers}\r\n");
        stream.write_all(asked.as_bytes()).await.unwrap();
        head(stream).await.unwrap_or_default()
    }

    async fn status(&self, headers: &str) -> String {
        let (_, response) = self.ask("/app", headers).await;
        response.split(' ').nth(1).unwrap_or_default().to_owned()
    }

    async fn enters(entry: &str) -> (Self, String) {
        let bare = entry.strip_prefix("http://atlas.meh.localhost:").unwrap();
        let (port, path) = bare.split_once('/').unwrap();
        let mut browser = Self {
            port: port.parse().unwrap(),
            cookie: String::new(),
        };
        let (_, response) = browser.ask(&format!("/{path}"), PAGE_LOAD).await;
        let cookie = response.split("set-cookie: ").nth(1);
        let cookie = cookie.and_then(|rest| rest.split(';').next());
        browser.cookie = cookie.unwrap_or_default().to_owned();
        (browser, response)
    }
}

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";

#[tokio::test]
async fn a_page_opens_once_from_its_link_and_then_by_its_cookie() {
    let server = DevServer::start(OK).await;
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let entry = entry.unwrap();
    let (browser, response) = Browser::enters(&entry).await;
    let port = browser.port;
    assert!(response.starts_with("http/1.1 303"), "{response}");
    let to = format!("location: http://atlas.meh.localhost:{port}/app?a=1#top\r\n");
    assert!(response.contains(&to), "{response}");
    assert!(response.contains("; httponly; samesite=lax; path=/\r\n"));
    assert_eq!(server.connections.load(Relaxed), 0, "nothing was asked yet");

    let (again, response) = Browser::enters(&entry).await;
    assert!(response.starts_with("http/1.1 403"), "a link works once");
    assert_eq!(again.status(PAGE_LOAD).await, "403");
    assert_eq!(server.connections.load(Relaxed), 0);

    assert_eq!(browser.status(PAGE_LOAD).await, "200");
}

#[tokio::test]
async fn only_the_page_itself_and_the_person_get_in() {
    let server = DevServer::start(OK).await;
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let (browser, _) = Browser::enters(&entry.unwrap()).await;
    let port = browser.port;
    let own = format!("http://atlas.meh.localhost:{port}");
    for allowed in [
        String::new(),
        "Sec-Fetch-Site: same-origin\r\n".into(),
        format!("Origin: {own}\r\nSec-Fetch-Site: same-origin\r\n"),
        "Origin: null\r\nSec-Fetch-Site: same-origin\r\n".into(),
        PAGE_LOAD.replace("none", "cross-site"),
    ] {
        assert_eq!(browser.status(&allowed).await, "200", "{allowed}");
    }
    let heard = server.heard().len();
    for refused in [
        "Origin: https://evil.example\r\n".to_owned(),
        "Origin: null\r\n".into(),
        format!("Origin: {own}0\r\n"),
        format!("Origin: {own}\r\nOrigin: https://evil.example\r\n"),
        "Sec-Fetch-Site: cross-site\r\n".into(),
        "Sec-Fetch-Site: same-site\r\nSec-Fetch-Mode: cors\r\n".into(),
        PAGE_LOAD
            .replace("none", "same-site")
            .replace("document", "iframe"),
        format!("Host: localhost:{port}\r\n"),
        format!("Host: 127.0.0.1:{port}\r\n"),
        format!("Host: evil.example:{port}\r\n"),
        format!("Host: atlas.meh.localhost:{port}\r\nHost: evil.example\r\n"),
    ] {
        let status = browser.status(&refused).await;
        assert!(["403", "400"].contains(&&*status), "{status}: {refused}");
    }
    let stranger = Browser {
        port,
        cookie: format!("meh-proxy-{port}=guess"),
    };
    assert_eq!(stranger.status(PAGE_LOAD).await, "403");
    assert_eq!(server.heard().len(), heard, "none of those reached it");
}

#[tokio::test]
async fn the_server_sees_its_own_address_and_none_of_mehs_cookies() {
    let answer = "HTTP/1.1 302 Found\r\nlocation: http://localhost:5173/in?x\r\n\
        set-cookie: a=1; Domain=localhost; Path=/\r\nset-cookie: b=2\r\ncontent-length: 0\r\n\r\n";
    let server = DevServer::start(answer).await;
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let (mut browser, _) = Browser::enters(&entry.unwrap()).await;
    let own = format!("http://atlas.meh.localhost:{}", browser.port);
    browser.cookie = format!("theme=dark; {}; meh-proxy-9=other", browser.cookie);
    let headers = format!("Origin: {own}\r\nReferer: {own}/app\r\n");
    let (_, response) = browser.ask("/app?a=1", &headers).await;
    let to = format!("location: {own}/in?x\r\n");
    assert!(response.contains(&to), "{response}");
    assert!(
        response.contains("set-cookie: a=1; path=/\r\n"),
        "{response}"
    );
    assert!(response.contains("set-cookie: b=2\r\n"), "{response}");
    let heard = server.heard().remove(0);
    for line in [
        "get /app?a=1 http/1.1\r\n",
        "host: localhost:5173\r\n",
        "origin: http://localhost:5173\r\n",
        "referer: http://localhost:5173/app\r\n",
        "cookie: theme=dark\r\n",
    ] {
        assert!(heard.contains(line), "{line} in {heard}");
    }
    let another = format!("{own}0/app");
    browser.ask("/b", &format!("Referer: {another}\r\n")).await;
    let heard = server.heard().pop().unwrap();
    assert!(
        heard.contains(&format!("referer: {another}\r\n")),
        "{heard}"
    );
}

#[tokio::test]
async fn live_reload_goes_both_ways() {
    let server = DevServer::start(OK).await;
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let (browser, _) = Browser::enters(&entry.unwrap()).await;
    let origin = format!("Origin: http://atlas.meh.localhost:{}\r\n", browser.port);
    let upgrade = format!("{origin}Connection: Upgrade\r\nUpgrade: websocket\r\n");
    let (mut stream, response) = browser.ask("/hmr", &upgrade).await;
    assert!(response.starts_with("http/1.1 101"), "{response}");
    stream.write_all(b"ping").await.unwrap();
    let mut said = [0; 4];
    stream.read_exact(&mut said).await.unwrap();
    assert_eq!(&said, b"gnip");
}

#[tokio::test]
async fn one_connection_is_used_again_and_replaced_once_its_over() {
    let server = DevServer::start(OK).await;
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let (browser, _) = Browser::enters(&entry.unwrap()).await;
    let (mut stream, _) = browser.ask("/a", "").await;
    browser.ask_on(&mut stream, "/b", "").await;
    assert_eq!(server.connections.load(Relaxed), 1);

    let closes = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";
    let server = DevServer::start(closes).await;
    let entry = proxies.open(remote(1, 5173, server.connect()), PAGE).await;
    let (browser, _) = Browser::enters(&entry.unwrap()).await;
    for _ in 0..2 {
        assert_eq!(browser.status("").await, "200");
    }
    assert_eq!(server.connections.load(Relaxed), 2);
}

#[tokio::test]
async fn what_goes_wrong_is_said_on_the_page() {
    let refuses: Connect = Arc::new(|| Box::pin(async { Err("nothing <listens>".to_owned()) }));
    let proxies = LocalhostProxies::default();
    let entry = proxies.open(remote(1, 5173, refuses), PAGE).await;
    let (browser, _) = Browser::enters(&entry.unwrap()).await;
    let (mut stream, response) = browser.ask("/app", "Connection: close\r\n").await;
    assert!(response.starts_with("http/1.1 502"), "{response}");
    let mut page = String::new();
    stream.read_to_string(&mut page).await.unwrap();
    assert!(page.contains("Couldn't load this page: nothing &lt;listens>."));
}

#[tokio::test]
async fn a_taken_port_gives_way_and_both_loopbacks_answer() {
    let server = DevServer::start(OK).await;
    assert!(is_answered(server.port).await);
    let other = Loopback::bind(server.port).await.unwrap();
    assert_ne!(other.port, server.port);
    let free = other.port;
    let has_v6 = other.v6.is_some();
    drop(other);
    let own = Loopback::bind(free).await.unwrap();
    assert_eq!((own.port, own.v6.is_some()), (free, has_v6));
}

#[tokio::test]
async fn a_port_keeps_one_listener_and_the_oldest_makes_room() {
    let server = DevServer::start(OK).await;
    let proxies = LocalhostProxies::default();
    let origin = |entry: String| entry.split(ENTRY_PATH).next().unwrap().to_owned();
    let open = async |at: u64| {
        let entry = proxies.open(remote(at, 9, server.connect()), PAGE).await;
        origin(entry.unwrap())
    };
    let first = open(1).await;
    assert_eq!(open(1).await, first);
    for at in 2..=MOST_LISTENERS as u64 + 1 {
        assert_ne!(open(at).await, first);
    }
    let listeners = proxies.0.lock().await;
    assert_eq!(listeners.len(), MOST_LISTENERS);
    assert!(listeners.iter().all(|its| its.device != device(1)));
}
