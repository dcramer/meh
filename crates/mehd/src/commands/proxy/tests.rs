use super::*;
use base64::engine::general_purpose::STANDARD;
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;
use tokio::{io::AsyncWriteExt, net::UnixStream};

struct MockServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl MockServer {
    async fn listen(response: &'static str) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::<Mutex<Vec<String>>>::default();
        let captured = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let captured = captured.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0; 4096];
                    let read = stream.read(&mut buf).await.unwrap();
                    let received = String::from_utf8_lossy(&buf[..read]).into_owned();
                    captured.lock().unwrap().push(received);
                    stream.write_all(response.as_bytes()).await.unwrap();
                    if response == SILENT_RESPONSE {
                        let _ = stream.read(&mut [0; 16]).await;
                    }
                });
            }
        });
        Self { port, requests }
    }

    fn take_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

const SILENT_RESPONSE: &str = "";
const OK_RESPONSE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

async fn start_proxy(around: Around) -> StartedProxy {
    start_proxy_at(None, around).await
}

async fn start_proxy_at(socket: Option<&Path>, around: Around) -> StartedProxy {
    start(test_config(around), socket, ()).await.unwrap()
}

fn test_config(upstream_proxy: Around) -> ProxyConfig {
    let request_target = CommandProxyRequest {
        thread: ThreadId::made_at(1),
        extension: "own:acme".parse().unwrap(),
        command: "acme".to_owned(),
        mark: String::new(),
        opened_for: String::new(),
        url: String::new(),
    };
    ProxyConfig {
        request_target,
        hosts: ["acme.dev".to_owned()].into(),
        gateway_client: Box::new(|| None),
        upstream_proxy,
    }
}

async fn send_request(
    started: &StartedProxy,
    head: &str,
    headers: BTreeMap<&str, String>,
) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, started.port))
        .await
        .unwrap();
    let target = head.split(' ').nth(1).unwrap();
    let target = target
        .split_once("://")
        .map_or(target, |(_, target)| target);
    let host = target.split('/').next().unwrap();
    let mut request = format!("{head} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request += &format!("{name}: {value}\r\n");
    }
    stream
        .write_all(format!("{request}\r\n").as_bytes())
        .await
        .unwrap();
    let mut response = String::new();
    let read = stream.read_to_string(&mut response);
    meh_testing::soon(read).await.unwrap();
    response
}

fn proxy_auth_headers(started: &StartedProxy) -> BTreeMap<&'static str, String> {
    [("Proxy-Authorization", key_for(&started.key))].into()
}

#[tokio::test]
async fn nobody_gets_in_without_the_key_and_no_is_never_a_401() {
    let proxy = start_proxy(Around::default()).await;
    for request in [
        "GET http://acme.dev/",
        "CONNECT acme.dev:80",
        "CONNECT other.dev:443",
    ] {
        let response = send_request(&proxy, request, BTreeMap::new()).await;
        assert!(response.starts_with("HTTP/1.1 407 "), "{response}");
        let wrong_key = [("Proxy-Authorization", key_for("another"))].into();
        let response = send_request(&proxy, request, wrong_key).await;
        assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
    }
}

#[tokio::test]
async fn its_own_hosts_go_to_the_gateway_and_never_past_it() {
    let proxy = start_proxy(Around::default()).await;
    let response = send_request(&proxy, "GET http://ACME.dev/a", proxy_auth_headers(&proxy)).await;
    assert!(
        response.contains("this device isn't connected to the gateway"),
        "{response}"
    );
    for request in ["CONNECT acme.dev:443", "GET http://acme.dev:8080/"] {
        let response = send_request(&proxy, request, proxy_auth_headers(&proxy)).await;
        assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
        assert!(
            response.contains("only behind this at http://acme.dev"),
            "{response}"
        );
    }
}

#[tokio::test]
async fn other_hosts_are_asked_from_here_without_the_key() {
    let (proxy, upstream) = (
        start_proxy(Around::default()).await,
        MockServer::listen(OK_RESPONSE).await,
    );
    let mut headers = proxy_auth_headers(&proxy);
    headers.insert("Authorization", format!("Bearer {}", proxy.key));
    headers.insert("X-Own", "kept".to_owned());
    let request = format!("GET http://127.0.0.1:{}/a?b=c", upstream.port);
    let response = send_request(&proxy, &request, headers).await;
    assert!(
        response.starts_with("HTTP/1.1 200 ") && response.ends_with("ok"),
        "{response}"
    );
    let [received] = upstream.take_requests().try_into().unwrap();
    assert!(
        received.starts_with("GET /a?b=c HTTP/1.1\r\n"),
        "{received}"
    );
    assert!(received.contains("x-own: kept"), "{received}");
    assert!(!received.contains(&proxy.key) && !received.to_lowercase().contains("authorization"));
}

#[tokio::test]
async fn the_key_stays_here_however_its_written() {
    let (proxy, upstream) = (
        start_proxy(Around::default()).await,
        MockServer::listen(OK_RESPONSE).await,
    );
    let folder = meh_testing::TestDir::new();
    let around = Around {
        https: Some(format!("http://127.0.0.1:{}", upstream.port)),
        ..Around::default()
    };
    let socket = folder.join("door");
    let socket_proxy = start_proxy_at(Some(&socket), around).await;
    let auth_variants = |key: &str| {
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
    for authorization in auth_variants(&proxy.key) {
        let mut headers = proxy_auth_headers(&proxy);
        headers.insert("Authorization", authorization.clone());
        let request = format!("GET http://127.0.0.1:{}/a", upstream.port);
        send_request(&proxy, &request, headers).await;
        let [received] = upstream.take_requests().try_into().unwrap();
        let received = received.to_lowercase();
        assert!(received.starts_with("get /a"), "{received}");
        assert!(
            !received.contains("authorization"),
            "{authorization}: {received}"
        );
    }
    for authorization in auth_variants(&socket_proxy.key) {
        let request = socket_request("acme.dev", Some(&authorization));
        let response = send_socket_request(&socket, &request).await;
        assert!(
            response.contains("isn't connected to the gateway"),
            "{response}"
        );
    }
}

#[tokio::test]
async fn a_host_with_a_name_before_it_goes_nowhere() {
    let folder = meh_testing::TestDir::new();
    let upstream = MockServer::listen(OK_RESPONSE).await;
    let around = Around {
        https: Some(format!("http://127.0.0.1:{}", upstream.port)),
        ..Around::default()
    };
    let socket = folder.join("door");
    let proxy = start_proxy_at(Some(&socket), around).await;
    let key = &proxy.key;
    for host in ["acme.dev", "files.dev", "files.dev:443"] {
        for named in [format!("meh:{key}@{host}"), format!("@{host}")] {
            let request = socket_request(&named, Some(&format!("token {key}")));
            let response = send_socket_request(&socket, &request).await;
            assert!(response.starts_with("HTTP/1.1 400 "), "{named}: {response}");
        }
    }
    let request = format!("GET http://meh:{key}@127.0.0.1:{}/", upstream.port);
    let response = send_request(&proxy, &request, proxy_auth_headers(&proxy)).await;
    assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
    assert_eq!(upstream.take_requests(), [""; 0]);
}

#[tokio::test]
async fn somebodys_own_proxy_still_leads_to_other_hosts() {
    let upstream_proxy = MockServer::listen(OK_RESPONSE).await;
    let proxy_url = format!("http://me:secret@127.0.0.1:{}", upstream_proxy.port);
    let direct_target = MockServer::listen(OK_RESPONSE).await;
    let around = Around {
        http: Some(proxy_url.clone()),
        https: Some(proxy_url),
        no: Some("127.0.0.1".to_owned()),
    };
    let proxy = start_proxy(around).await;
    let response = send_request(&proxy, "GET http://other.dev/a", proxy_auth_headers(&proxy)).await;
    assert!(response.starts_with("HTTP/1.1 200 "), "{response}");
    let response = send_request(&proxy, "CONNECT far.dev:443", proxy_auth_headers(&proxy)).await;
    assert!(response.starts_with("HTTP/1.1 200 "), "{response}");
    let received = upstream_proxy.take_requests();
    assert!(
        received[0].starts_with("GET http://other.dev/a HTTP/1.1"),
        "{received:?}"
    );
    assert!(
        received[1].starts_with("CONNECT far.dev:443 HTTP/1.1"),
        "{received:?}"
    );
    let expected_auth = STANDARD.encode("me:secret");
    assert!(
        received
            .iter()
            .all(|it| it.contains(&expected_auth) && !it.contains(&proxy.key))
    );
    let bypass_request = format!("GET http://127.0.0.1:{}/", direct_target.port);
    send_request(&proxy, &bypass_request, proxy_auth_headers(&proxy)).await;
    assert_eq!(
        (
            direct_target.take_requests().len(),
            upstream_proxy.take_requests().len()
        ),
        (1, 0)
    );
}

#[tokio::test]
async fn it_closes_with_the_run_and_cuts_what_still_goes_through() {
    let (proxy, upstream) = (
        start_proxy(Around::default()).await,
        MockServer::listen(SILENT_RESPONSE).await,
    );
    let (port, key) = (proxy.port, proxy.key.clone());
    let keepalive =
        meh_telemetry::blocking(move || connect_keepalive(port, &key).map_err(|it| it.to_string()));
    let keepalive = keepalive.await.unwrap().unwrap();
    let duplicate = format!("CONNECT {KEEPALIVE_HOST}:80");
    let response = send_request(&proxy, &duplicate, proxy_auth_headers(&proxy)).await;
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");

    let mut tunnel = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let key = key_for(&proxy.key);
    let target = format!("127.0.0.1:{}", upstream.port);
    let request = format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nProxy-Authorization: {key}\r\n\r\n"
    );
    tunnel.write_all(request.as_bytes()).await.unwrap();
    let mut head = [0; 12];
    tunnel.read_exact(&mut head).await.unwrap();
    assert_eq!(&head, b"HTTP/1.1 200");

    drop(keepalive);
    let mut rest = vec![];
    let _was_cut = meh_testing::soon(tunnel.read_to_end(&mut rest)).await;
    let is_closed = async || {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    };
    meh_testing::until(is_closed, |closed| *closed).await;
}

#[tokio::test(start_paused = true)]
async fn it_closes_when_nothing_ever_ran() {
    let proxy = start_proxy(Around::default()).await;
    sleep(KEEPALIVE_TIMEOUT + Duration::from_secs(1)).await;
    let addr = (Ipv4Addr::LOCALHOST, proxy.port);
    assert!(TcpStream::connect(addr).await.is_err());
}

async fn send_socket_request(at: &Path, request: &str) -> String {
    let mut stream = UnixStream::connect(at).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    let read = stream.read_to_string(&mut response);
    meh_testing::soon(read).await.unwrap();
    response
}

fn socket_request(host: &str, authorization: Option<&str>) -> String {
    let auth = authorization.map(|key| format!("Authorization: {key}\r\n"));
    let auth = auth.unwrap_or_default();
    format!("GET /a?b=c HTTP/1.1\r\nHost: {host}\r\n{auth}Connection: close\r\n\r\n")
}

#[tokio::test]
async fn over_the_socket_its_own_hosts_need_the_key_too() {
    let folder = meh_testing::TestDir::new();
    let socket = folder.join("door");
    let proxy = start_proxy_at(Some(&socket), Around::default()).await;
    let send = |host: &'static str, key: Option<String>| {
        let request = socket_request(host, key.as_deref());
        let socket = socket.clone();
        async move { send_socket_request(&socket, &request).await }
    };
    let reaches_gateway = "this device isn't connected to the gateway";
    for key in [format!("token {}", proxy.key), key_for(&proxy.key)] {
        for host in ["acme.dev", "ACME.dev", "acme.dev:443"] {
            let response = send(host, Some(key.clone())).await;
            assert!(response.contains(reaches_gateway), "{host}: {response}");
        }
    }
    for key in [None, Some("token another".to_owned())] {
        let response = send("acme.dev", key).await;
        assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
        assert!(response.contains("needs the key"), "{response}");
    }
    let response = send("acme.dev:8443", Some(format!("token {}", proxy.key))).await;
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
    let tunnel = "CONNECT acme.dev:443 HTTP/1.1\r\nHost: acme.dev:443\r\nConnection: close\r\n\r\n";
    let response = send_socket_request(&socket, tunnel).await;
    assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
}

#[tokio::test]
async fn over_the_socket_other_hosts_are_asked_encrypted_and_by_way_of_somebodys_own_proxy() {
    let folder = meh_testing::TestDir::new();
    let (http, socks) = (
        MockServer::listen(OK_RESPONSE).await,
        MockServer::listen(OK_RESPONSE).await,
    );
    for (scheme, mock) in [("http", &http), ("socks5h", &socks)] {
        let around = Around {
            https: Some(format!("{scheme}://127.0.0.1:{}", mock.port)),
            ..Around::default()
        };
        let socket = folder.join(scheme);
        let proxy = start_proxy_at(Some(&socket), around).await;
        let request = socket_request("files.dev", Some(&format!("token {}", proxy.key)));
        let response = send_socket_request(&socket, &request).await;
        assert!(response.contains("couldn't reach files.dev"), "{response}");
        let received = mock.take_requests().concat();
        let expected_prefix = if scheme == "http" {
            "CONNECT files.dev:443"
        } else {
            "\u{5}"
        };
        assert!(
            received.starts_with(expected_prefix),
            "{scheme}: {received:?}"
        );
        assert!(!received.contains(&proxy.key));
    }
}

#[tokio::test]
async fn a_folder_thats_too_deep_for_a_socket_says_so() {
    let folder = meh_testing::TestDir::new();
    let deep = folder.join("a".repeat(120));
    let why = start(test_config(Around::default()), Some(&deep), ())
        .await
        .err()
        .unwrap();
    assert!(why.contains("is too long a path"), "{why}");
}

fn test_proxy() -> CommandProxy {
    let around = Around::default();
    CommandProxy {
        key: String::new(),
        upstream: Upstream::new(&around).unwrap(),
        config: test_config(around),
        https_rewriter: StreamRewriter::downgrade_https_hosts(["acme.dev".to_owned()]),
        keepalive: watch::Sender::new(KeepaliveState::Waiting),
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
    test_proxy().downgrade_link_and_location_headers(&mut headers);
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
    let folder = meh_testing::TestDir::new();
    let (proxy, upstream) = (
        start_proxy_at(Some(&folder.join("door")), Around::default()).await,
        MockServer::listen(OK_RESPONSE).await,
    );
    let addr = format!("127.0.0.1:{}", upstream.port);
    let key = key_for(&proxy.key);
    for (address, hosts) in [
        ("http://acme.dev/", vec![&*addr]),
        (&format!("http://{addr}/"), vec!["acme.dev"]),
        (&format!("http://{addr}/"), vec![&addr, &addr]),
    ] {
        let hosts: String = hosts.iter().map(|it| format!("Host: {it}\r\n")).collect();
        let request = format!(
            "GET {address} HTTP/1.1\r\n{hosts}Proxy-Authorization: {key}\r\nConnection: close\r\n\r\n"
        );
        let local = (Ipv4Addr::LOCALHOST, proxy.port);
        let mut stream = TcpStream::connect(local).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        let read = stream.read_to_string(&mut response);
        meh_testing::soon(read).await.unwrap();
        assert!(
            response.starts_with("HTTP/1.1 400 "),
            "{address}: {response}"
        );
        assert!(
            response.contains("names two hosts"),
            "{address}: {response}"
        );
    }
    assert_eq!(upstream.take_requests(), [""; 0]);
}

#[tokio::test]
async fn a_run_thats_interrupted_before_keepalive_closes_proxy() {
    let proxy = test_proxy();
    let target = Target {
        host: KEEPALIVE_HOST.to_owned(),
        port: 80,
        is_encrypted: false,
    };
    let action = proxy.handle_connect(target).await;
    assert!(*proxy.keepalive.borrow() == KeepaliveState::Active);
    drop(action);
    assert!(*proxy.keepalive.borrow() == KeepaliveState::Closed);
}
