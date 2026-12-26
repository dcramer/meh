use super::*;
use base64::engine::general_purpose::STANDARD;
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;
use tokio::{io::AsyncWriteExt, net::UnixStream};

struct Seen {
    port: u16,
    said: Arc<Mutex<Vec<String>>>,
}

impl Seen {
    async fn listens(answer: &'static str) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let said = Arc::<Mutex<Vec<String>>>::default();
        let hears = said.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let hears = hears.clone();
                tokio::spawn(async move {
                    let mut asked = vec![0; 4096];
                    let read = stream.read(&mut asked).await.unwrap();
                    let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                    hears.lock().unwrap().push(asked);
                    stream.write_all(answer.as_bytes()).await.unwrap();
                    if answer == STAYS_SILENT {
                        let _ = stream.read(&mut [0; 16]).await;
                    }
                });
            }
        });
        Self { port, said }
    }

    fn said(&self) -> Vec<String> {
        std::mem::take(&mut self.said.lock().unwrap())
    }
}

const STAYS_SILENT: &str = "";
const FINE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

async fn opened(around: Around) -> Opened {
    opened_at(None, around).await
}

async fn opened_at(socket: Option<&Path>, around: Around) -> Opened {
    open(leads(around), socket, ()).await.unwrap()
}

fn leads(around: Around) -> Leads {
    let ask = AskThroughDoor {
        thread: ThreadId::made_at(1),
        extension: "own:acme".parse().unwrap(),
        command: "acme".to_owned(),
        mark: String::new(),
        opened_for: String::new(),
        url: String::new(),
    };
    Leads {
        ask,
        hosts: ["acme.dev".to_owned()].into(),
        gateway_client: Box::new(|| None),
        around,
    }
}

async fn asks(opened: &Opened, head: &str, headers: BTreeMap<&str, String>) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, opened.port))
        .await
        .unwrap();
    let to = head.split(' ').nth(1).unwrap();
    let to = to.split_once("://").map_or(to, |(_, to)| to);
    let host = to.split('/').next().unwrap();
    let mut asked = format!("{head} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        asked += &format!("{name}: {value}\r\n");
    }
    stream
        .write_all(format!("{asked}\r\n").as_bytes())
        .await
        .unwrap();
    let mut said = String::new();
    let read = stream.read_to_string(&mut said);
    meh_testing::soon(read).await.unwrap();
    said
}

fn with_the_key(opened: &Opened) -> BTreeMap<&'static str, String> {
    [("Proxy-Authorization", key_for(&opened.key))].into()
}

#[tokio::test]
async fn nobody_gets_in_without_the_key_and_no_is_never_a_401() {
    let door = opened(Around::default()).await;
    for asked in [
        "GET http://acme.dev/",
        "CONNECT acme.dev:80",
        "CONNECT other.dev:443",
    ] {
        let said = asks(&door, asked, BTreeMap::new()).await;
        assert!(said.starts_with("HTTP/1.1 407 "), "{said}");
        let another = [("Proxy-Authorization", key_for("another"))].into();
        let said = asks(&door, asked, another).await;
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
    }
}

#[tokio::test]
async fn its_own_hosts_go_to_the_gateway_and_never_past_it() {
    let door = opened(Around::default()).await;
    let said = asks(&door, "GET http://ACME.dev/a", with_the_key(&door)).await;
    assert!(
        said.contains("this device isn't connected to the gateway"),
        "{said}"
    );
    for asked in ["CONNECT acme.dev:443", "GET http://acme.dev:8080/"] {
        let said = asks(&door, asked, with_the_key(&door)).await;
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
        assert!(
            said.contains("only behind this at http://acme.dev"),
            "{said}"
        );
    }
}

#[tokio::test]
async fn other_hosts_are_asked_from_here_without_the_key() {
    let (door, there) = (opened(Around::default()).await, Seen::listens(FINE).await);
    let mut headers = with_the_key(&door);
    headers.insert("Authorization", format!("Bearer {}", door.key));
    headers.insert("X-Own", "kept".to_owned());
    let asked = format!("GET http://127.0.0.1:{}/a?b=c", there.port);
    let said = asks(&door, &asked, headers).await;
    assert!(
        said.starts_with("HTTP/1.1 200 ") && said.ends_with("ok"),
        "{said}"
    );
    let [said] = there.said().try_into().unwrap();
    assert!(said.starts_with("GET /a?b=c HTTP/1.1\r\n"), "{said}");
    assert!(said.contains("x-own: kept"), "{said}");
    assert!(!said.contains(&door.key) && !said.to_lowercase().contains("authorization"));
}

#[tokio::test]
async fn the_key_stays_here_however_its_written() {
    let (door, there) = (opened(Around::default()).await, Seen::listens(FINE).await);
    let folder = meh_testing::Folder::new();
    let around = Around {
        https: Some(format!("http://127.0.0.1:{}", there.port)),
        ..Around::default()
    };
    let socket = folder.join("door");
    let over_the_socket = opened_at(Some(&socket), around).await;
    let written = |key: &str| {
        let coded = STANDARD.encode(format!("x-access-token:{key}"));
        let unpadded = coded.trim_end_matches('=').to_owned();
        [
            format!("basic {coded}"),
            format!("BASIC {coded}"),
            format!("Basic  {coded}"),
            format!("bAsIc \t {coded}"),
            format!("Basic {unpadded}"),
            format!("TOKEN {key}"),
        ]
    };
    for authorization in written(&door.key) {
        let mut headers = with_the_key(&door);
        headers.insert("Authorization", authorization.clone());
        let asked = format!("GET http://127.0.0.1:{}/a", there.port);
        asks(&door, &asked, headers).await;
        let [said] = there.said().try_into().unwrap();
        let said = said.to_lowercase();
        assert!(said.starts_with("get /a"), "{said}");
        assert!(!said.contains("authorization"), "{authorization}: {said}");
    }
    for authorization in written(&over_the_socket.key) {
        let asked = asked_of("acme.dev", Some(&authorization));
        let said = asks_the_socket(&socket, &asked).await;
        assert!(said.contains("isn't connected to the gateway"), "{said}");
    }
}

#[tokio::test]
async fn a_host_with_a_name_before_it_goes_nowhere() {
    let folder = meh_testing::Folder::new();
    let there = Seen::listens(FINE).await;
    let around = Around {
        https: Some(format!("http://127.0.0.1:{}", there.port)),
        ..Around::default()
    };
    let socket = folder.join("door");
    let door = opened_at(Some(&socket), around).await;
    let key = &door.key;
    for host in ["acme.dev", "files.dev", "files.dev:443"] {
        for named in [format!("meh:{key}@{host}"), format!("@{host}")] {
            let asked = asked_of(&named, Some(&format!("token {key}")));
            let said = asks_the_socket(&socket, &asked).await;
            assert!(said.starts_with("HTTP/1.1 400 "), "{named}: {said}");
        }
    }
    let past_it = format!("GET http://meh:{key}@127.0.0.1:{}/", there.port);
    let said = asks(&door, &past_it, with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 400 "), "{said}");
    assert_eq!(there.said(), [""; 0]);
}

#[tokio::test]
async fn somebodys_own_proxy_still_leads_to_other_hosts() {
    let proxy = Seen::listens(FINE).await;
    let its = format!("http://me:secret@127.0.0.1:{}", proxy.port);
    let there = Seen::listens(FINE).await;
    let around = Around {
        http: Some(its.clone()),
        https: Some(its),
        no: Some("127.0.0.1".to_owned()),
    };
    let door = opened(around).await;
    let said = asks(&door, "GET http://other.dev/a", with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 200 "), "{said}");
    let said = asks(&door, "CONNECT far.dev:443", with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 200 "), "{said}");
    let said = proxy.said();
    assert!(
        said[0].starts_with("GET http://other.dev/a HTTP/1.1"),
        "{said:?}"
    );
    assert!(
        said[1].starts_with("CONNECT far.dev:443 HTTP/1.1"),
        "{said:?}"
    );
    let own = STANDARD.encode("me:secret");
    assert!(
        said.iter()
            .all(|it| it.contains(&own) && !it.contains(&door.key))
    );
    let past_it = format!("GET http://127.0.0.1:{}/", there.port);
    asks(&door, &past_it, with_the_key(&door)).await;
    assert_eq!((there.said().len(), proxy.said().len()), (1, 0));
}

#[tokio::test]
async fn it_closes_with_the_run_and_cuts_what_still_goes_through() {
    let (door, there) = (
        opened(Around::default()).await,
        Seen::listens(STAYS_SILENT).await,
    );
    let (port, key) = (door.port, door.key.clone());
    let holds = meh_telemetry::blocking(move || hold(port, &key).map_err(|it| it.to_string()));
    let held = holds.await.unwrap().unwrap();
    let again = format!("CONNECT {ITSELF}:80");
    let said = asks(&door, &again, with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 403 "), "{said}");

    let mut goes = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let key = key_for(&door.key);
    let to = format!("127.0.0.1:{}", there.port);
    let asked =
        format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\nProxy-Authorization: {key}\r\n\r\n");
    goes.write_all(asked.as_bytes()).await.unwrap();
    let mut said = [0; 12];
    goes.read_exact(&mut said).await.unwrap();
    assert_eq!(&said, b"HTTP/1.1 200");

    drop(held);
    let mut rest = vec![];
    let _was_cut = meh_testing::soon(goes.read_to_end(&mut rest)).await;
    let is_closed = async || {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    };
    meh_testing::until(is_closed, |closed| *closed).await;
}

#[tokio::test(start_paused = true)]
async fn it_closes_when_nothing_ever_ran() {
    let door = opened(Around::default()).await;
    sleep(IS_HELD_WITHIN + Duration::from_secs(1)).await;
    let to = (Ipv4Addr::LOCALHOST, door.port);
    assert!(TcpStream::connect(to).await.is_err());
}

async fn asks_the_socket(at: &Path, asked: &str) -> String {
    let mut stream = UnixStream::connect(at).await.unwrap();
    stream.write_all(asked.as_bytes()).await.unwrap();
    let mut said = String::new();
    let read = stream.read_to_string(&mut said);
    meh_testing::soon(read).await.unwrap();
    said
}

fn asked_of(host: &str, authorization: Option<&str>) -> String {
    let key = authorization.map(|key| format!("Authorization: {key}\r\n"));
    let key = key.unwrap_or_default();
    format!("GET /a?b=c HTTP/1.1\r\nHost: {host}\r\n{key}Connection: close\r\n\r\n")
}

#[tokio::test]
async fn over_the_socket_its_own_hosts_need_the_key_too() {
    let folder = meh_testing::Folder::new();
    let socket = folder.join("door");
    let door = opened_at(Some(&socket), Around::default()).await;
    let asks = |host: &'static str, key: Option<String>| {
        let asked = asked_of(host, key.as_deref());
        let socket = socket.clone();
        async move { asks_the_socket(&socket, &asked).await }
    };
    let reaches_it = "this device isn't connected to the gateway";
    for key in [format!("token {}", door.key), key_for(&door.key)] {
        for host in ["acme.dev", "ACME.dev", "acme.dev:443"] {
            let said = asks(host, Some(key.clone())).await;
            assert!(said.contains(reaches_it), "{host}: {said}");
        }
    }
    for key in [None, Some("token another".to_owned())] {
        let said = asks("acme.dev", key).await;
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
        assert!(said.contains("needs the key"), "{said}");
    }
    let said = asks("acme.dev:8443", Some(format!("token {}", door.key))).await;
    assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
    let tunnel = "CONNECT acme.dev:443 HTTP/1.1\r\nHost: acme.dev:443\r\nConnection: close\r\n\r\n";
    let said = asks_the_socket(&socket, tunnel).await;
    assert!(said.starts_with("HTTP/1.1 400 "), "{said}");
}

#[tokio::test]
async fn over_the_socket_other_hosts_are_asked_encrypted_and_by_way_of_somebodys_own_proxy() {
    let folder = meh_testing::Folder::new();
    let (http, socks) = (Seen::listens(FINE).await, Seen::listens(FINE).await);
    for (at, seen) in [("http", &http), ("socks5h", &socks)] {
        let around = Around {
            https: Some(format!("{at}://127.0.0.1:{}", seen.port)),
            ..Around::default()
        };
        let socket = folder.join(at);
        let door = opened_at(Some(&socket), around).await;
        let asked = asked_of("files.dev", Some(&format!("token {}", door.key)));
        let said = asks_the_socket(&socket, &asked).await;
        assert!(said.contains("couldn't reach files.dev"), "{said}");
        let said = seen.said().concat();
        let begins = if at == "http" {
            "CONNECT files.dev:443"
        } else {
            "\u{5}"
        };
        assert!(said.starts_with(begins), "{at}: {said:?}");
        assert!(!said.contains(&door.key));
    }
}

#[tokio::test]
async fn a_folder_thats_too_deep_for_a_socket_says_so() {
    let folder = meh_testing::Folder::new();
    let deep = folder.join("a".repeat(120));
    let why = open(leads(Around::default()), Some(&deep), ())
        .await
        .err()
        .unwrap();
    assert!(why.contains("is too long a path"), "{why}");
}

fn door() -> Door {
    let around = Around::default();
    Door {
        key: String::new(),
        upstream: Upstream::new(&around).unwrap(),
        leads: leads(around),
        https_rewriter: StreamRewriter::downgrade_https_hosts(["acme.dev".to_owned()]),
        held: watch::Sender::new(Held::NotYet),
    }
}

#[test]
fn every_link_to_its_own_hosts_leads_back_here() {
    let mut headers = HeaderMap::new();
    for (name, value) in [
        (LINK, "<https://acme.dev/a?page=2>; rel=next"),
        (LINK, "<https://acme.dev/a?page=9>; rel=last"),
        (LINK, "<https://acme.dev>; rel=home"),
        (LINK, "<https://other.dev/a>; rel=help"),
        (LOCATION, "https://acme.dev/b"),
    ] {
        headers.append(name, HeaderValue::from_static(value));
    }
    door().leads_back_here(&mut headers);
    let links: Vec<_> = headers.get_all(LINK).iter().collect();
    let expected = [
        "<http://acme.dev/a?page=2>; rel=next",
        "<http://acme.dev/a?page=9>; rel=last",
        "<http://acme.dev>; rel=home",
        "<https://other.dev/a>; rel=help",
    ];
    assert_eq!(links, expected);
    assert_eq!(headers[LOCATION], "http://acme.dev/b");
}

#[tokio::test]
async fn a_request_that_names_two_hosts_goes_nowhere() {
    let folder = meh_testing::Folder::new();
    let (door, there) = (
        opened_at(Some(&folder.join("door")), Around::default()).await,
        Seen::listens(FINE).await,
    );
    let at = format!("127.0.0.1:{}", there.port);
    let key = key_for(&door.key);
    for (address, hosts) in [
        ("http://acme.dev/", vec![&*at]),
        (&format!("http://{at}/"), vec!["acme.dev"]),
        (&format!("http://{at}/"), vec![&at, &at]),
    ] {
        let hosts: String = hosts.iter().map(|it| format!("Host: {it}\r\n")).collect();
        let asked = format!(
            "GET {address} HTTP/1.1\r\n{hosts}Proxy-Authorization: {key}\r\nConnection: close\r\n\r\n"
        );
        let here = (Ipv4Addr::LOCALHOST, door.port);
        let mut stream = TcpStream::connect(here).await.unwrap();
        stream.write_all(asked.as_bytes()).await.unwrap();
        let mut said = String::new();
        let read = stream.read_to_string(&mut said);
        meh_testing::soon(read).await.unwrap();
        assert!(said.starts_with("HTTP/1.1 400 "), "{address}: {said}");
        assert!(said.contains("names two hosts"), "{address}: {said}");
    }
    assert_eq!(there.said(), [""; 0]);
}

#[tokio::test]
async fn a_run_thats_interrupted_before_it_has_the_door_closes_it() {
    let door = door();
    let itself = Target {
        host: ITSELF.to_owned(),
        port: 80,
        is_encrypted: false,
    };
    let after = door.leads_to(itself).await;
    assert!(*door.held.borrow() == Held::Is);
    drop(after);
    assert!(*door.held.borrow() == Held::Over);
}
