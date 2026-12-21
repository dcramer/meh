use super::*;
use axum::http::HeaderMap;
use meh_testing::{Folder, passes};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tokio_rustls::rustls::{ClientConfig, ClientConnection, RootCertStore, crypto::aws_lc_rs};

async fn a_site() -> SocketAddr {
    let says_who_was_asked = async |headers: HeaderMap| {
        let named = headers[HOST].to_str().unwrap().to_owned();
        assert!(!headers.contains_key(PROXY_AUTHORIZATION));
        format!("this is {named}")
    };
    serves_over_tls(Router::new().fallback(says_who_was_asked)).await
}

async fn opens_to_a_site() -> Opened {
    let internet = leads_to(a_site().await);
    opens(with_a_key(Harness::Codex), internet, Kept::default()).await
}

fn first_words_to(name: &str) -> Vec<u8> {
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    let name = name.to_owned().try_into().unwrap();
    let mut client = ClientConnection::new(Arc::new(config), name).unwrap();
    let mut said = vec![];
    client.write_tls(&mut said).unwrap();
    said
}

#[tokio::test]
async fn a_site_on_the_list_is_reached_and_another_isnt() {
    let opened = opens_to_a_site().await;
    let client = opened.client();
    let asks = client.get(format!("https://{LISTED}/a")).send();
    let said = soon(asks).await.unwrap().text().await.unwrap();
    assert_eq!(said, format!("this is {LISTED}"));
    for _ in 0..3 {
        let asks = client.get("https://elsewhere.dev/").send();
        soon(asks).await.unwrap_err();
    }
    let refused = opened.kept.refused.lock().unwrap().clone();
    let once = Refused {
        host: "elsewhere.dev".to_owned(),
        port: 443,
        why: Why::NotListed,
    };
    assert_eq!(refused, [(opened.door.inside.lodger.thread, once)]);
}

#[tokio::test]
async fn the_list_is_asked_for_each_time() {
    let opened = opens_to_a_site().await;
    let connects = async || opened.asks_to_connect("later.dev:443").await.1;
    assert_eq!(connects().await, 403);
    *opened.kept.sites.lock().unwrap() = vec![Site::tunnelled("later.dev")].into();
    assert_eq!(connects().await, 200);
}

#[tokio::test]
async fn nothing_on_the_list_opens_another_way_to_git_or_models() {
    let opened = opens_to_a_site().await;
    let own = ["github.com", "api.openai.com", "api.anthropic.com"];
    let beside = [
        "api.github.com",
        "gist.github.com",
        "eu.api.openai.com",
        "chatgpt.com",
    ];
    let wide = ["*.github.com", "*.openai.com", "*.anthropic.com"];
    let all = own.iter().chain(&beside).chain(&wide);
    let mut sites: Vec<_> = all.map(|host| Site::tunnelled(host)).collect();
    for site in &mut sites {
        site.ports = vec![80, 443, 8443];
    }
    *opened.kept.sites.lock().unwrap() = sites.into();
    for host in own.iter().chain(&beside) {
        for port in [443, 8443] {
            let to = format!("{host}:{port}");
            assert_eq!(opened.asks_to_connect(&to).await.1, 403, "{to}");
        }
    }
    assert_eq!(opened.asks_to_connect("GitHub.com:443").await.1, 403);
    assert_eq!(opened.asks_to_connect("api.anthropic.com:80").await.1, 403);
    assert_eq!(
        opened.asks_to_connect("codeload.github.com:443").await.1,
        200
    );
    let whys = opened.kept.whys();
    assert!(whys.iter().all(|(_, why)| *why == Why::OnlyThroughMeh));
}

#[tokio::test]
async fn a_claude_subscription_gets_its_own_tunnel_and_only_that() {
    let internet = leads_to(a_site().await);
    let opened = opens(with_a_subscription(), internet, Kept::default()).await;
    for own in ["api.anthropic.com:443", "platform.claude.com:443"] {
        assert_eq!(opened.asks_to_connect(own).await.1, 200, "{own}");
    }
    for other in [
        "api.anthropic.com:80",
        "api.openai.com:80",
        "api.openai.com:443",
    ] {
        assert_eq!(opened.asks_to_connect(other).await.1, 403, "{other}");
    }
    let plain = "POST http://api.anthropic.com/v1/messages HTTP/1.1\r\n\r\n";
    assert_eq!(opened.status(plain).await, 403, "meh never touches it");
    assert!(opened.kept.asked_for_a_key.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_address_another_port_or_an_odd_name_is_refused() {
    let opened = opens_to_a_site().await;
    for (to, why) in [
        ("127.0.0.1:443", Why::NotAName),
        ("[::1]:443", Why::NotAName),
        ("2130706433:443", Why::NotAName),
        ("0x7f.1:443", Why::NotAName),
        ("localhost:443", Why::NotAName),
        ("files.acme.dev.:443", Why::NotAName),
        ("files.acme.dev:80", Why::AnotherPort),
        ("files.acme.dev:22", Why::AnotherPort),
        ("files.acme.dev:7433", Why::AnotherPort),
    ] {
        assert_eq!(opened.asks_to_connect(to).await.1, 403, "{to}");
        assert_eq!(opened.kept.whys().last().unwrap().1, why, "{to}");
    }
    let plain = format!("GET http://{LISTED}/ HTTP/1.1\r\nhost: {LISTED}\r\n\r\n");
    assert_eq!(opened.status(&plain).await, 403);
    assert_eq!(opened.kept.whys().last().unwrap().1, Why::NotEncrypted);
}

#[tokio::test]
async fn a_rule_this_device_doesnt_know_refuses_only_its_site() {
    let opened = opens_to_a_site().await;
    let sites = json!([
        {"host": LISTED, "reach": {"kind": "tunnel"}},
        {"host": "rules.dev", "reach": {"kind": "requests", "rules": []}},
    ]);
    *opened.kept.sites.lock().unwrap() = serde_json::from_value(sites).unwrap();
    assert_eq!(opened.asks_to_connect("rules.dev:443").await.1, 403);
    assert_eq!(
        opened.kept.whys(),
        [("rules.dev".to_owned(), Why::UnknownRule)]
    );
    assert_eq!(
        opened.asks_to_connect(&format!("{LISTED}:443")).await.1,
        200
    );
}

#[tokio::test]
async fn requests_that_can_be_read_in_two_ways_are_refused() {
    let opened = opens_to_a_site().await;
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
    assert_eq!(opened.kept.whys(), []);
}

#[tokio::test]
async fn a_tunnel_only_carries_tls_for_the_site_it_was_opened_for() {
    let opened = opens_to_a_site().await;
    let to = format!("{LISTED}:443");
    for (words, why) in [
        (first_words_to("evil.dev"), Why::AnotherName),
        (first_words_to("127.0.0.1"), Why::NotEncrypted),
        (b"SSH-2.0-OpenSSH_9.6\r\n".to_vec(), Why::NotEncrypted),
        (
            b"GET / HTTP/1.1\r\nhost: evil.dev\r\n\r\n".to_vec(),
            Why::NotEncrypted,
        ),
    ] {
        let (mut stream, status) = opened.asks_to_connect(&to).await;
        assert_eq!(status, 200);
        stream.write_all(&words).await.unwrap();
        is_closed(&mut stream).await;
        let last = async || opened.kept.whys().last().cloned();
        until(last, |last| *last == Some((LISTED.to_owned(), why.clone()))).await;
        opened.door.inside.refused.lock().unwrap().clear();
    }
}

#[tokio::test]
async fn a_first_message_in_small_pieces_is_read_whole() {
    let opened = opens_to_a_site().await;
    let (mut stream, _) = opened.asks_to_connect(&format!("{LISTED}:443")).await;
    stream.set_nodelay(true).unwrap();
    for byte in first_words_to("Files.Acme.Dev") {
        stream.write_all(&[byte]).await.unwrap();
    }
    const HANDSHAKE: u8 = 22;
    assert_eq!(soon(stream.read_u8()).await.unwrap(), HANDSHAKE);
    assert_eq!(opened.kept.whys(), []);
}

#[tokio::test]
async fn one_that_leaves_without_a_word_isnt_reported() {
    let opened = opens_to_a_site().await;
    let (stream, _) = opened.asks_to_connect(&format!("{LISTED}:443")).await;
    drop(stream);
    let (mut stream, _) = opened.asks_to_connect("elsewhere.dev:443").await;
    stream.shutdown().await.unwrap();
    let whys = opened.kept.whys();
    assert_eq!(whys, [("elsewhere.dev".to_owned(), Why::NotListed)]);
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
        let opened = opens(with_a_key(Harness::Codex), internet, Kept::default()).await;
        let to = format!("{LISTED}:443");
        assert_eq!(opened.asks_to_connect(&to).await.1, 403, "{home}");
        let whys = opened.kept.whys();
        assert_eq!(whys, [(LISTED.to_owned(), Why::NotPublic)], "{home}");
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
    let opened = opens(with_a_key(Harness::Codex), internet, Kept::default()).await;
    let asks = opened.client().get(format!("https://{LISTED}/")).send();
    assert!(soon(asks).await.unwrap().status().is_success());
    assert_eq!(looked.load(SeqCst), 1);
    let to = format!("{LISTED}:443");
    assert_eq!(opened.asks_to_connect(&to).await.1, 403);
}

#[tokio::test]
async fn only_the_rooms_own_secret_opens_it() {
    let (one, other) = (opens_to_a_site().await, opens_to_a_site().await);
    let to = format!("{LISTED}:443");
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
    let folder = Folder::new();
    let at = folder.join("door");
    let listens = Listens::OnASocket(UnixListener::bind(&at).unwrap());
    let internet = leads_to(a_site().await);
    let room = with_a_key(Harness::Codex);
    let door = RoomDoor::open(
        listens,
        room,
        Keys::made(),
        Arc::new(Kept::default()),
        internet,
    );
    assert_eq!(door.proxy(4000), "http://127.0.0.1:4000");
    let mut stream = tokio::net::UnixStream::connect(&at).await.unwrap();
    let asks = format!("CONNECT {LISTED}:443 HTTP/1.1\r\n\r\n");
    stream.write_all(asks.as_bytes()).await.unwrap();
    assert_eq!(status_in(&head_of(&mut stream).await), 200);
}

#[tokio::test]
async fn there_is_an_end_to_how_many_are_open_and_to_a_quiet_one() {
    let opened = opens_to_a_site().await;
    let to = format!("{LISTED}:443");
    let mut all = vec![];
    for _ in 0..MOST_AT_ONCE {
        let (mut stream, status) = opened.asks_to_connect(&to).await;
        assert_eq!(status, 200);
        stream.write_all(&first_words_to(LISTED)).await.unwrap();
        soon(stream.read_u8()).await.unwrap();
        all.push(stream);
    }
    let answers = async || {
        let mut stream = opened.connects().await;
        status_in(&head_of(&mut stream).await)
    };
    assert_eq!(answers().await, 503);
    passes(QUIET_FOR + Duration::from_secs(1)).await;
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
async fn it_ends_with_its_room_and_so_does_what_goes_through() {
    let Opened { door, port, kept } = opens_to_a_site().await;
    let opened = Opened { door, port, kept };
    let (mut stream, _) = opened.asks_to_connect(&format!("{LISTED}:443")).await;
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
    let opened = opens_to_a_site().await;
    let inside = &opened.door.inside;
    for at in 0..1000 {
        inside.refuses(&format!("site-{at}.dev"), 443, Why::NotListed);
    }
    let long = Why::NotForModels(format!("GET /\n\u{1b}[31m{}", "a".repeat(10_000)));
    assert_eq!(opened.kept.whys().len(), 256);
    let Why::NotForModels(said) = inside.refuses("a.dev", 443, long).why else {
        panic!("it's still about models");
    };
    assert!(said.len() == 255 && said.starts_with("GET /[31m"), "{said}");
}
