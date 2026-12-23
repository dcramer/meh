use super::*;
use meh_link::names::LookUp;
use std::sync::Arc;

impl Internet {
    pub fn led_by(
        builder: ClientBuilder,
        look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static,
        pretend: Option<SocketAddr>,
    ) -> Self {
        let look_up: LookUp = Arc::new(move |name| {
            let found = look_up(&name).into_iter().map(|at| at.parse().unwrap());
            let found = found.collect();
            Box::pin(async move { Ok(found) })
        });
        Self::with(builder, Some(Names::of(look_up, |_| false, pretend)))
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
