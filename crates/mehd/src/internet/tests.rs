use super::*;

impl Internet {
    pub fn led_by(
        builder: ClientBuilder,
        look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static,
        pretend: Option<SocketAddr>,
    ) -> Self {
        let names = Names {
            pretend,
            ..far_away(names(look_up))
        };
        Self::with(builder, Some(names))
    }
}

#[test]
fn the_real_one_keeps_away_from_home_and_checks_certificates_itself() {
    const ALONE: &str = "MEH_TEST_HAS_NO_ROOTS";
    let own = "internet::tests::the_real_one_keeps_away_from_home_and_checks_certificates_itself";
    if std::env::var_os(ALONE).is_none() {
        let folder = meh_testing::Folder::new();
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
    assert!(internet.client.is_some(), "it starts without any");
    let names = internet.names.expect("it looks names up itself");
    assert!((names.is_nearby)([127, 0, 0, 1].into()));
    assert_eq!(names.pretend, None);
}

fn names(look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static) -> LookUp {
    Arc::new(move |name| {
        let found = look_up(&name).into_iter().map(|at| at.parse().unwrap());
        let found = found.collect();
        Box::pin(async move { Ok(found) })
    })
}

fn far_away(look_up: LookUp) -> Names {
    Names {
        look_up,
        is_nearby: |_| false,
        pretend: None,
    }
}

async fn led_to(names: &Names, name: &str) -> Vec<String> {
    let found = names.resolve(name.parse().unwrap()).await;
    let found = found.map(|all| all.map(|at| at.to_string()).collect());
    found.unwrap_or_default()
}

#[tokio::test]
async fn only_public_addresses_of_a_name_are_left() {
    let mixed = names(|name| match name {
        "both.example" => vec![
            "10.0.0.5",
            "8.8.8.8",
            "::ffff:8.8.4.4",
            "2606:4700::1",
            "fd00::1",
        ],
        "out.example" => vec!["8.8.8.8", "1.1.1.1"],
        "home.example" => vec!["192.168.1.1", "100.100.1.1", "::1", "fe80::1"],
        _ => vec![],
    });
    let mut names = far_away(mixed);
    let both = led_to(&names, "both.example").await;
    assert_eq!(both, ["8.8.8.8:443", "[2606:4700::1]:443"]);
    assert!(led_to(&names, "home.example").await.is_empty());
    assert!(led_to(&names, "gone.example").await.is_empty());
    names.is_nearby = |address| address.is_ipv6();
    assert!(!names.only_leads_out("both.example").await);
    assert!(!names.only_leads_out("home.example").await);
    assert!(!names.only_leads_out("gone.example").await);
    assert!(names.only_leads_out("out.example").await);
    let both = led_to(&names, "both.example").await;
    assert_eq!(both, ["8.8.8.8:443"], "the other is on its own network");
}

#[tokio::test]
async fn an_address_that_is_translated_to_one_at_home_is_left() {
    let of = |translated: &'static str| {
        far_away(names(move |name| match name {
            "ipv4only.arpa" => vec!["192.0.0.170", translated],
            _ => vec![
                "8.8.8.8",
                "2a02:8070::10.0.0.5",
                "2a02:8070::8.8.4.4",
                "2606:4700::1",
            ],
        }))
    };
    let found = led_to(&of("2a02:8070::192.0.0.170"), "acme.dev").await;
    let public = [
        "8.8.8.8:443",
        "[2a02:8070::808:404]:443",
        "[2606:4700::1]:443",
    ];
    assert_eq!(found, public);
    let found = led_to(&of("192.0.0.171"), "acme.dev").await;
    assert_eq!(found.len(), 4, "nothing is translated here");
    let silent: LookUp = Arc::new(|name| {
        Box::pin(async move {
            match name.as_str() {
                "ipv4only.arpa" => Err(io::Error::other("no answer")),
                _ => Ok(["8.8.8.8", "2606:4700::1"]
                    .map(|at| at.parse().unwrap())
                    .into()),
            }
        })
    });
    let found = led_to(&far_away(silent), "acme.dev").await;
    assert_eq!(found, ["8.8.8.8:443"], "nobody can say what the other is");
}

#[tokio::test]
async fn an_address_that_is_translated_to_this_network_is_left() {
    let mut names = far_away(names(|name| match name {
        "ipv4only.arpa" => vec!["2a02:8070::192.0.0.170"],
        _ => vec!["2a02:8070::8.8.4.4", "2a02:8070::8.8.8.8"],
    }));
    names.is_nearby = |address| address == IpAddr::from([8, 8, 4, 4]);
    let found = led_to(&names, "acme.dev").await;
    assert_eq!(found, ["[2a02:8070::808:808]:443"]);
}

#[tokio::test]
async fn a_name_that_only_leads_out_is_looked_up_once() {
    let looked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let looks = looked.clone();
    let names = far_away(names(move |_| {
        looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        vec!["8.8.8.8"]
    }));
    assert!(names.only_leads_out("acme.dev").await);
    assert_eq!(looked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn only_the_usual_port_of_a_public_address_will_do() {
    let names = far_away(names(|_| vec![]));
    let lets = |at: &str| names.lets(at.parse().unwrap());
    assert!(lets("8.8.8.8:443") && lets("[2606:4700::1]:443"));
    assert!(!lets("8.8.8.8:8443") && !lets("8.8.8.8:80") && !lets("10.0.0.5:443"));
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
    let behind =
        |set: &str, to: &str| is_behind_a_proxy(|name| (name == set).then(|| OsString::from(to)));
    for name in PROXIES {
        assert!(behind(name, "http://127.0.0.1:9"), "{name}");
        assert!(!behind(name, ""), "{name}");
    }
    assert!(!behind("http_proxy", "http://127.0.0.1:9"));
    let internet = Internet::with(tls::internet(), None);
    assert!(internet.client().is_some() && !internet.looks_names_up_itself());
}
