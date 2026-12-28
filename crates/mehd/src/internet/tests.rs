use super::*;
use axum::Router;
use meh_link::{address::is_usual, listen::encrypt, names::LookUp, tls::GatewayCertificate};
use std::{net::Ipv4Addr, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
};

impl Internet {
    pub fn led_by(
        builder: ClientBuilder,
        look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static,
        pretend: Option<SocketAddr>,
    ) -> Self {
        let look_up: LookUp = Arc::new(move |name| {
            let found = look_up(&name).into_iter().map(|at| at.parse().unwrap());
            let found: Vec<_> = found.collect();
            Box::pin(async move {
                match found.is_empty() {
                    true => Err(std::io::ErrorKind::NotFound.into()),
                    false => Ok(found),
                }
            })
        });
        Self::with(builder, Leads::By(Names::of(look_up, |_| false, pretend)))
    }

    pub async fn serves_over_tls(router: Router) -> SocketAddr {
        let certificate = GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let listener = encrypt(listener, config.into(), None).unwrap();
        let at = listener.address;
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        at
    }
}

#[test]
fn the_real_one_keeps_away_from_home_and_checks_certificates_itself() {
    const ALONE: &str = "MEH_TEST_HAS_NO_ROOTS";
    let own = "internet::tests::the_real_one_keeps_away_from_home_and_checks_certificates_itself";
    if std::env::var_os(ALONE).is_none() {
        let folder = meh_testing::TestDir::new();
        let none = folder.write("none.pem", "");
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", own]).env(ALONE, "yes");
        for name in PROXIES
            .iter()
            .chain(&["MEH_PRETEND_INTERNET", "SSL_CERT_DIR"])
        {
            again.env_remove(name);
        }
        let ended = again.env("SSL_CERT_FILE", &none).output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(
            ended.status.success() && said.contains("1 passed"),
            "{said}"
        );
        return;
    }
    if cfg!(target_os = "linux") {
        let left_to_the_system = tls::internet().build();
        assert!(left_to_the_system.is_err(), "it has no certificates");
    }
    let internet = Internet::usual();
    assert!(internet.client().is_some(), "it starts without any");
    let names = internet.names.expect("it looks names up itself");
    assert!(!names.lets(([127, 0, 0, 1], 443).into()));
}

#[test]
fn only_the_usual_port_of_a_name_will_do() {
    let may = |at: &str| is_usual(&Url::parse(at).unwrap());
    assert!(may("https://acme.dev/a.png") && may("https://acme.dev:443/a.png"));
    for at in [
        "https://acme.dev:8443/a.png",
        "https://acme.dev:80/a.png",
        "http://acme.dev/a.png",
        "http://acme.dev:443/a.png",
    ] {
        assert!(!may(at), "{at}");
    }
}

#[test]
fn a_proxy_looks_names_up_for_us() {
    let behind = |set: &str, to: &str| {
        let env = |name: &str| (name == set).then(|| OsString::from(to));
        the_proxy(env).is_some()
    };
    for name in PROXIES {
        assert!(behind(name, "http://127.0.0.1:9"), "{name}");
        assert!(!behind(name, ""), "{name}");
    }
    assert!(!behind("http_proxy", "http://127.0.0.1:9"));
    let through = |proxy: &str| Internet::with(tls::internet(), Leads::Through(proxy.into()));
    for fine in [
        "http://127.0.0.1:9",
        "127.0.0.1:9",
        "proxy.acme.dev:3128",
        "https://you:secret@proxy.acme.dev",
        "socks5h://you:secret@127.0.0.1",
        "SOCKS5://127.0.0.1:1080",
    ] {
        let internet = through(fine);
        assert!(internet.client().is_some() && !internet.looks_names_up_itself());
    }
    for not_one in [
        "http://",
        "socks://127.0.0.1:1080",
        "ftp://you:secret@127.0.0.1",
        "file:///etc",
        " ",
    ] {
        assert!(through(not_one).client().is_none(), "{not_one}");
    }
    let why = super::through(OsStr::new("file://you:secret@proxy/a")).unwrap_err();
    assert!(!why.to_string().contains("secret"), "{why}");
}

#[tokio::test]
async fn behind_a_proxy_nothing_goes_around_it() {
    const BEHIND: &str = "MEH_TEST_IS_BEHIND_A_PROXY";
    if std::env::var_os(BEHIND).is_some() {
        let internet = Internet::usual();
        let asks = internet.client().unwrap().get("https://localhost/");
        assert!(asks.send().await.is_err());
        return;
    }
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", proxy.local_addr().unwrap());
    let mut again = tokio::process::Command::new(std::env::current_exe().unwrap());
    again
        .args([
            "--exact",
            "internet::tests::behind_a_proxy_nothing_goes_around_it",
        ])
        .env_remove("MEH_PRETEND_INTERNET")
        .env(BEHIND, "yes")
        .env("NO_PROXY", "localhost")
        .env("no_proxy", "localhost");
    for name in PROXIES {
        again.env(name, &at);
    }
    let asked = async {
        let (stream, _) = proxy.accept().await.unwrap();
        let mut first = String::new();
        BufReader::new(stream).read_line(&mut first).await.unwrap();
        first
    };
    let mut again = again.stdout(Stdio::null()).spawn().unwrap();
    let asked = meh_testing::soon(async {
        tokio::select! {
            asked = asked => asked,
            ended = again.wait() => panic!("it went around it: {ended:?}"),
        }
    });
    assert_eq!(asked.await, "CONNECT localhost:443 HTTP/1.1\r\n");
    let ended = meh_testing::soon(again.wait()).await;
    assert!(ended.unwrap().success());
}

#[test]
fn a_connector_behind_a_proxy_is_left_to_the_proxy() {
    let leads = || Leads::By(Names::pretend(([127, 0, 0, 1], 443).into()));
    let looks_up = |proxies: ConnectorProxies, at: &str| {
        let internet = Internet {
            connector_proxies: proxies,
            ..Internet::with(tls::internet(), leads())
        };
        let names = internet.names_for_a_connector(&Url::parse(at).unwrap());
        names.is_some()
    };
    let (http, https) = ("http://mcp.example/", "https://mcp.example/");
    let none = ConnectorProxies::default();
    assert!(looks_up(none, http) && looks_up(none, https));
    let only_http = ConnectorProxies { http: true, ..none };
    assert!(!looks_up(only_http, http) && looks_up(only_http, https));
    let only_https = ConnectorProxies {
        https: true,
        ..none
    };
    assert!(looks_up(only_https, http) && !looks_up(only_https, https));
    let behind = Internet::with(tls::internet(), Leads::Through("http://127.0.0.1:9".into()));
    let at = Url::parse(http).unwrap();
    assert!(behind.names_for_a_connector(&at).is_none());
}
