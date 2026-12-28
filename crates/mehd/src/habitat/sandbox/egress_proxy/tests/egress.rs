use super::*;
use axum::http::HeaderMap;
use meh_testing::{TestDir, passes};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

async fn a_site() -> SocketAddr {
    let says_who_was_asked = async |headers: HeaderMap| {
        let named = headers[HOST].to_str().unwrap().to_owned();
        assert!(!headers.contains_key(PROXY_AUTHORIZATION));
        format!("this is {named}")
    };
    Internet::serves_over_tls(Router::new().fallback(says_who_was_asked)).await
}

async fn listens() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let at = listener.local_addr().unwrap();
    (listener, at)
}

async fn start_proxy_to_site() -> RunningProxy {
    let internet = leads_to(a_site().await);
    start_proxy(with_a_key(Harness::Codex), internet, FakeHost::default()).await
}

#[tokio::test]
async fn any_site_is_reached_also_on_another_port() {
    let opened = start_proxy_to_site().await;
    for at in [SITE, "files.acme.dev:8443", "github.com", "api.openai.com"] {
        let asks = opened.client().get(format!("https://{at}/a")).send();
        let said = soon(asks).await.unwrap().text().await.unwrap();
        assert_eq!(said, format!("this is {at}"));
    }
    assert_eq!(opened.host.reasons(), []);
}

#[tokio::test]
async fn whats_said_in_a_tunnel_is_passed_on_as_it_is() {
    let (listener, at) = listens().await;
    let opened = start_proxy(
        with_a_key(Harness::Codex),
        leads_to(at),
        FakeHost::default(),
    )
    .await;
    let (mut here, status) = opened.asks_to_connect("db.acme.dev:5432").await;
    assert_eq!(status, 200);
    let (mut there, _) = soon(listener.accept()).await.unwrap();
    here.write_all(b"no tls").await.unwrap();
    let mut heard = [0; 6];
    soon(there.read_exact(&mut heard)).await.unwrap();
    assert_eq!(&heard, b"no tls");
}

#[tokio::test]
async fn plain_http_request_strips_proxy_authorization_header() {
    let (listener, at) = listens().await;
    let echoes = async |request: axum::extract::Request| {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        assert!(!parts.headers.contains_key(PROXY_AUTHORIZATION));
        let host = parts.headers[HOST].to_str().unwrap();
        let body = String::from_utf8_lossy(&body);
        format!("{} {} at {host}: {body}", parts.method, parts.uri)
    };
    let router = Router::new().fallback(echoes);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let opened = start_proxy(
        with_a_key(Harness::Codex),
        leads_to(at),
        FakeHost::default(),
    )
    .await;
    let asks = opened.client().post(format!("http://{SITE}/a?b=c"));
    let answer = soon(asks.body("hello").send()).await.unwrap();
    assert_eq!(
        answer.text().await.unwrap(),
        format!("POST /a?b=c at {SITE}: hello")
    );
}

#[tokio::test]
async fn strips_hop_by_hop_headers_in_both_directions() {
    let (listener, at) = listens().await;
    let opened = start_proxy(
        with_a_key(Harness::Codex),
        leads_to(at),
        FakeHost::default(),
    )
    .await;
    let site = async {
        let (mut there, _) = listener.accept().await.unwrap();
        let heard = head_of(&mut there).await;
        let answer = "HTTP/1.1 200 OK\r\nconnection: x-hop\r\nx-hop: 1\r\nx-kept: 2\r\n\
             content-length: 0\r\n\r\n";
        there.write_all(answer.as_bytes()).await.unwrap();
        heard
    };
    let asked = format!(
        "GET http://{SITE} HTTP/1.1\r\nhost: {SITE}\r\nconnection: close, X-Secret\r\n\
         x-secret: 1\r\nte: trailers\r\nupgrade: h2c\r\nx-mine: 2\r\n\r\n"
    );
    let ((_, answer), heard) = soon(async { tokio::join!(opened.says(&asked), site) }).await;
    let heard = heard.to_lowercase();
    assert!(
        heard.starts_with("get / http/1.1\r\n") && heard.contains("x-mine: 2"),
        "{heard}"
    );
    for hop in ["x-secret", "te:", "upgrade", "connection"] {
        assert!(!heard.contains(hop), "{hop} in {heard}");
    }
    assert!(
        answer.contains("x-kept: 2") && !answer.contains("x-hop"),
        "{answer}"
    );
}

#[tokio::test]
async fn an_address_at_home_is_refused_as_a_name_is() {
    let looks_up = |name: &str| match name {
        "8.8.8.8" => vec!["8.8.8.8"],
        _ => vec!["127.0.0.1"],
    };
    let internet = Internet::led_by(trusting(), looks_up, None);
    let opened = start_proxy(with_a_key(Harness::Codex), internet, FakeHost::default()).await;
    for to in ["127.0.0.1", "2130706433", "0x7f.1", "localhost", "nas"] {
        for port in [22, 80, 443, 7433] {
            let status = opened.asks_to_connect(&format!("{to}:{port}")).await.1;
            assert_eq!(status, 403, "{to}:{port}");
        }
        let plain = format!("GET http://{to}:7433/ HTTP/1.1\r\nhost: {to}:7433\r\n\r\n");
        assert_eq!(opened.status(&plain).await, 403, "{to}");
    }
    let reasons = opened.host.reasons();
    assert!(
        reasons
            .iter()
            .all(|(_, why)| *why == BlockReason::NotPublic)
    );
}

#[tokio::test]
async fn requests_that_can_be_read_in_two_ways_are_refused() {
    let opened = start_proxy_to_site().await;
    for odd in [
        "CONNECT files.acme.dev:443 HTTP/1.1\r\nhost: evil.dev:443\r\n\r\n",
        "CONNECT files.acme.dev:443 HTTP/1.1\r\nhost: files.acme.dev:8443\r\n\r\n",
        "CONNECT files.acme.dev:443 HTTP/1.1\r\nhost: files.acme.dev\r\nhost: evil.dev\r\n\r\n",
        "CONNECT files.acme.dev:443 HTTP/1.1\r\nhost: me@files.acme.dev\r\n\r\n",
        "CONNECT files.acme.dev:443 HTTP/1.1\r\ncontent-length: 5\r\n\r\nhello",
        "CONNECT files.acme.dev:443 HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n",
        "CONNECT me@files.acme.dev:443 HTTP/1.1\r\n\r\n",
        "CONNECT files.acme.dev HTTP/1.1\r\n\r\n",
        "CONNECT files.acme.dev:99999 HTTP/1.1\r\n\r\n",
        "GET / HTTP/1.1\r\nhost: github.com\r\n\r\n",
        "GET https://github.com/acme/api.git/info/refs HTTP/1.1\r\nhost: github.com\r\n\r\n",
        "GET http://github.com/acme/api.git/info/refs HTTP/1.1\r\nhost: files.acme.dev\r\n\r\n",
        "GET http://me@github.com/acme/api.git/info/refs HTTP/1.1\r\n\r\n",
        "GET http://github.com:99999/acme/api.git/info/refs HTTP/1.1\r\n\r\n",
        "GET ftp://github.com/acme/api.git/info/refs HTTP/1.1\r\n\r\n",
    ] {
        assert_eq!(opened.status(odd).await, 400, "{odd}");
    }
    assert_eq!(opened.host.reasons(), []);
}

#[tokio::test]
async fn a_name_that_leads_home_is_refused() {
    for home in [
        "127.0.0.1",
        "10.0.0.5",
        "192.168.1.1",
        "169.254.169.254",
        "168.63.129.16",
        "100.100.100.100",
        "0.0.0.0",
        "::1",
        "fd00:ec2::254",
        "fe80::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.5",
        "64:ff9b::a00:5",
        "2002:7f00:1::",
    ] {
        let internet = Internet::led_by(trusting(), move |_| vec![home], None);
        let opened = start_proxy(with_a_key(Harness::Codex), internet, FakeHost::default()).await;
        let to = format!("{SITE}:443");
        assert_eq!(opened.asks_to_connect(&to).await.1, 403, "{home}");
        let reasons = opened.host.reasons();
        assert_eq!(
            reasons,
            [(SITE.to_owned(), BlockReason::NotPublic)],
            "{home}"
        );
    }
}

#[tokio::test]
async fn a_name_that_changes_is_looked_up_once_and_that_address_is_used() {
    let at = a_site().await;
    let looked = Arc::new(AtomicUsize::new(0));
    let looks = looked.clone();
    let changes = move |_: &str| match looks.fetch_add(1, SeqCst) {
        0 => vec!["10.0.0.5", "127.0.0.1"],
        _ => vec!["10.0.0.5"],
    };
    let internet = Internet::led_by(trusting(), changes, Some(at));
    let opened = start_proxy(with_a_key(Harness::Codex), internet, FakeHost::default()).await;
    let asks = opened.client().get(format!("https://{SITE}/")).send();
    assert!(soon(asks).await.unwrap().status().is_success());
    assert_eq!(looked.load(SeqCst), 1);
    let to = format!("{SITE}:443");
    assert_eq!(opened.asks_to_connect(&to).await.1, 403);
}

#[tokio::test]
async fn requires_matching_proxy_authorization_secret() {
    let (one, other) = (start_proxy_to_site().await, start_proxy_to_site().await);
    let to = format!("{SITE}:443");
    for proof in [
        None,
        Some(other.proof()),
        Some(key_for("")),
        Some("Basic".to_owned()),
    ] {
        let mut stream = one.connects().await;
        let proof = proof.map(|it| format!("proxy-authorization: {it}\r\n"));
        let proof = proof.unwrap_or_default();
        let asks = format!("CONNECT {to} HTTP/1.1\r\nhost: {to}\r\n{proof}\r\n");
        stream.write_all(asks.as_bytes()).await.unwrap();
        assert_eq!(status_in(&head_of(&mut stream).await), 407, "{proof}");
    }
    assert_eq!(one.asks_to_connect(&to).await.1, 200);
}

#[tokio::test]
async fn a_socket_says_whose_it_is_so_it_needs_no_secret() {
    let folder = TestDir::new();
    let at = folder.join("door");
    let listener = ProxyListener::Unix(UnixListener::bind(&at).unwrap());
    let internet = leads_to(a_site().await);
    let cfg = with_a_key(Harness::Codex);
    let proxy = EgressProxy::start(
        listener,
        cfg,
        ProxyKeys::generate(),
        Arc::new(FakeHost::default()),
        internet,
    );
    assert_eq!(proxy.proxy_url(4000), "http://127.0.0.1:4000");
    let mut stream = tokio::net::UnixStream::connect(&at).await.unwrap();
    let asks = format!("CONNECT {SITE}:443 HTTP/1.1\r\n\r\n");
    stream.write_all(asks.as_bytes()).await.unwrap();
    assert_eq!(status_in(&head_of(&mut stream).await), 200);
}

#[tokio::test]
async fn there_is_an_end_to_how_many_are_open_and_to_a_quiet_one() {
    let opened = start_proxy_to_site().await;
    let to = format!("{SITE}:443");
    let mut all = vec![];
    for _ in 0..MAX_CONCURRENT_CONNECTIONS {
        let (stream, status) = opened.asks_to_connect(&to).await;
        assert_eq!(status, 200);
        all.push(stream);
    }
    let answers = async || {
        let mut stream = opened.connects().await;
        status_in(&head_of(&mut stream).await)
    };
    assert_eq!(answers().await, 503);
    passes(IDLE_TIMEOUT + Duration::from_secs(1)).await;
    let mut rest = vec![];
    let _ = soon(all[0].read_to_end(&mut rest)).await;
    let connects = async || {
        let mut stream = opened.connects().await;
        let asks = format!("CONNECT {to} HTTP/1.1\r\n\r\n");
        let _ = stream.write_all(asks.as_bytes()).await;
        head_of(&mut stream).await
    };
    until(connects, |answer| answer.starts_with("HTTP/1.1 407")).await;
}

#[tokio::test]
async fn dropping_proxy_closes_active_tunnels_and_listener() {
    let RunningProxy { proxy, port, host } = start_proxy_to_site().await;
    let opened = RunningProxy { proxy, port, host };
    let (mut stream, _) = opened.asks_to_connect(&format!("{SITE}:443")).await;
    drop(opened);
    is_closed(&mut stream).await;
    let connects = async || {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    };
    until(connects, |is_gone| *is_gone).await;
}

#[tokio::test]
async fn what_is_refused_cant_fill_the_thread() {
    let opened = start_proxy_to_site().await;
    let state = &opened.proxy.state;
    for at in 0..1000 {
        state.record_blocked(&format!("site-{at}.dev"), 443, BlockReason::NotPublic);
    }
    let long = BlockReason::NotForModels(format!("GET /\n\u{1b}[31m{}", "a".repeat(10_000)));
    assert_eq!(opened.host.reasons().len(), 256);
    let BlockReason::NotForModels(said) = state.record_blocked("a.dev", 443, long).why else {
        panic!("it's still about models");
    };
    assert!(said.len() == 255 && said.starts_with("GET /[31m"), "{said}");
}
