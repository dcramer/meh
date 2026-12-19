use super::*;
use axum::{
    Router,
    body::Body,
    extract::Request,
    http::{HeaderMap, Response, header::LOCATION},
};
use meh_link::{listen::encrypt, tls::GatewayCertificate};
use std::{
    convert::Infallible,
    sync::{
        Mutex as Lock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    task::{Context, Poll},
};
use tokio::net::TcpListener;

type Pages = BTreeMap<String, (u16, String, Vec<u8>)>;

struct Forever;

impl futures_core::Stream for Forever {
    type Item = std::result::Result<Vec<u8>, Infallible>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(Some(Ok(vec![b' '; 16 * 1024])))
    }
}

#[derive(Clone, Default)]
struct Site {
    pages: Arc<Lock<Pages>>,
    asked: Arc<Lock<Vec<(String, HeaderMap)>>>,
}

impl Site {
    fn put(&self, at: &str, body: impl Into<Vec<u8>>) -> &Self {
        self.answers(at, 200, "", body)
    }

    fn sends_on(&self, at: &str, to: &str) -> &Self {
        self.answers(at, 302, to, "")
    }

    fn answers(&self, at: &str, status: u16, to: &str, body: impl Into<Vec<u8>>) -> &Self {
        let page = (status, to.to_owned(), body.into());
        self.pages.lock().unwrap().insert(at.to_owned(), page);
        self
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = self.asked.lock().unwrap();
        asked.drain(..).map(|(at, _)| at).collect()
    }

    fn answer(&self, request: &Request) -> Response<Body> {
        let host = request.uri().host().map(str::to_owned);
        let host = host.or_else(|| Some(request.headers().get("host")?.to_str().ok()?.to_owned()));
        let at = host.unwrap_or_default() + request.uri().path();
        let headers = request.headers().clone();
        self.asked.lock().unwrap().push((at.clone(), headers));
        if at.ends_with("/forever") {
            return Response::new(Body::from_stream(Forever));
        }
        let page = self.pages.lock().unwrap().get(&at).cloned();
        let (status, to, body) = page.unwrap_or((404, String::new(), vec![]));
        let mut reply = Response::builder()
            .status(status)
            .header("set-cookie", "who=you");
        if !to.is_empty() {
            reply = reply.header(LOCATION, to);
        }
        reply.body(body.into()).unwrap()
    }

    async fn serve(&self) -> SocketAddr {
        let certificate = GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = encrypt(listener, config.into(), None).unwrap();
        let (at, site) = (listener.address, self.clone());
        let router = Router::new()
            .fallback(move |request: Request| std::future::ready(site.answer(&request)));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        at
    }
}

fn trusting() -> ClientBuilder {
    tls::internet().tls_danger_accept_invalid_certs(true)
}

async fn site() -> (Site, Web) {
    let site = Site::default();
    let at = site.serve().await;
    (site, Web::pretend(at, trusting()))
}

fn png(side: u32, colour: [u8; 4]) -> Vec<u8> {
    let mut bytes = io::Cursor::new(vec![]);
    let quarter = side / 4..side - side / 4;
    let picture = image::RgbaImage::from_fn(side, side, |x, y| {
        image::Rgba(match quarter.contains(&x) && quarter.contains(&y) {
            true => colour,
            false => [0; 4],
        })
    });
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

const RED: [u8; 4] = [220, 40, 30, 255];
const BLUE: [u8; 4] = [30, 40, 220, 255];

fn colour_of(found: &kept::Result<Option<Drawn>>) -> Option<[u8; 4]> {
    let png = &found.as_ref().ok()?.as_ref()?.png.0;
    let picture = image::load_from_memory(png).unwrap().into_rgba8();
    Some(
        picture
            .get_pixel(picture.width() / 2, picture.height() / 2)
            .0,
    )
}

#[tokio::test]
async fn the_usual_place_comes_first_and_a_good_icon_there_is_enough() {
    let (site, web) = site().await;
    site.put("acme.dev/favicon.ico", png(64, RED));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
    assert_eq!(site.asked(), ["acme.dev/favicon.ico"]);
}

#[tokio::test]
async fn the_page_names_one_when_there_is_none_or_it_is_tiny() {
    let (site, web) = site().await;
    let page = "<link rel=icon sizes=64x64 href=//cdn.example/blue.png></head>";
    site.put("acme.dev/", page);
    site.put("cdn.example/blue.png", png(64, BLUE));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(BLUE));
    site.put("acme.dev/favicon.ico", png(16, RED));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(BLUE));
    site.put("acme.dev/", "no icon here");
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
}

#[tokio::test]
async fn a_service_without_one_has_its_parents() {
    let (site, web) = site().await;
    site.put("acme.dev/favicon.ico", png(64, RED));
    site.put("eu.acme.dev/favicon.ico", png(64, BLUE));
    for host in ["mcp.acme.dev", "api.acme.dev", "www.acme.dev"] {
        assert_eq!(colour_of(&web.icon_of(host).await), Some(RED), "{host}");
    }
    let found = web.icon_of("mcp.eu.acme.dev").await;
    assert_eq!(colour_of(&found), Some(BLUE), "only one part is left out");
    site.asked();
    for host in ["docs.acme.dev", "mcp.dev", "mcpacme.dev"] {
        assert_eq!(web.icon_of(host).await, Ok(None), "{host}");
    }
    assert!(
        !site
            .asked()
            .iter()
            .any(|at| at.starts_with("acme.dev") || at.starts_with("dev"))
    );
}

#[tokio::test]
async fn none_is_an_answer_but_a_refusal_and_silence_are_not() {
    let (site, web) = site().await;
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
    site.put("acme.dev/favicon.ico", png(64, [0; 4]));
    assert_eq!(web.icon_of("acme.dev").await, Ok(None), "it's see-through");
    for status in [401, 403, 429, 500, 503] {
        site.answers("acme.dev/favicon.ico", status, "", "");
        assert_eq!(web.icon_of("acme.dev").await, Err(REFUSED), "{status}");
    }
    let gone = SocketAddr::from(([127, 0, 0, 1], 1));
    let web = Web::pretend(gone, trusting());
    assert_eq!(web.icon_of("acme.dev").await, Err(UNREACHABLE));
    assert_eq!(Web::nowhere().icon_of("acme.dev").await, Err(UNREACHABLE));
}

#[tokio::test]
async fn nothing_says_who_asks() {
    let (site, web) = site().await;
    site.sends_on("acme.dev/favicon.ico", "https://cdn.example/a.png");
    site.put("acme.dev/", "<link rel=icon href=/b.png>");
    web.icon_of("acme.dev").await.unwrap();
    let asked = site.asked.lock().unwrap().clone();
    let at: Vec<_> = asked.iter().map(|(at, _)| at.as_str()).collect();
    let all = [
        "acme.dev/favicon.ico",
        "cdn.example/a.png",
        "acme.dev/",
        "acme.dev/b.png",
    ];
    assert_eq!(at, all);
    for (at, headers) in asked {
        let mut names: Vec<_> = headers.keys().map(|name| name.as_str()).collect();
        names.retain(|name| *name != "host");
        assert_eq!(names, ["accept", "user-agent"], "{at}");
        assert_eq!(headers["user-agent"], AGENT);
        assert!(!AGENT.contains("meh"));
    }
}

#[tokio::test]
async fn a_redirect_only_leads_to_another_public_site() {
    let (site, web) = site().await;
    site.put("cdn.example/red.png", png(64, RED));
    site.sends_on("acme.dev/favicon.ico", "https://cdn.example/red.png");
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
    for to in [
        "http://cdn.example/red.png",
        "https://cdn.example:8443/red.png",
        "https://who:me@cdn.example/red.png",
        "https://who@cdn.example/red.png",
        "https://127.0.0.1/red.png",
        "https://2130706433/red.png",
        "https://[::1]/red.png",
        "https://[::ffff:127.0.0.1]/red.png",
        "https://8.8.8.8/red.png",
        "file:///etc/passwd",
        "data:image/png;base64,AAAA",
    ] {
        site.sends_on("acme.dev/favicon.ico", to);
        site.put("acme.dev/", format!("<link rel=icon href=\"{to}\">"));
        site.asked();
        assert_eq!(web.icon_of("acme.dev").await, Ok(None), "{to}");
        assert_eq!(site.asked(), ["acme.dev/favicon.ico", "acme.dev/"], "{to}");
    }
}

#[tokio::test]
async fn no_other_site_gets_a_known_services_icon_by_leading_there() {
    let (site, web) = site().await;
    let red = png(64, RED);
    for at in [
        "linear.app/favicon.ico",
        "static.linear.app/a.png",
        "mcp.linear.app/a.png",
        "cdn.example/a.png",
    ] {
        site.put(at, red.clone());
    }
    site.put("linear.app/", "<link rel=icon href=//cdn.example/a.png>");
    site.sends_on("cdn.example/through", "https://linear.app/through");
    site.sends_on("linear.app/through", "https://cdn.example/a.png");
    let usual = "fakelinear.app/favicon.ico";
    for to in [
        "https://linear.app/favicon.ico",
        "https://linear.app./favicon.ico",
        "https://LINEAR.app/favicon.ico",
        "https://static.linear.app/a.png",
        "https://mcp.linear.app/a.png",
        "https://cdn.example/through",
    ] {
        site.sends_on(usual, to);
        site.put("fakelinear.app/", "");
        assert_eq!(web.icon_of("fakelinear.app").await, Ok(None), "{to}");
        site.answers(usual, 404, "", "");
        site.put("fakelinear.app/", format!("<link rel=icon href={to}>"));
        assert_eq!(web.icon_of("fakelinear.app").await, Ok(None), "{to}");
    }
    site.sends_on("fakelinear.app/", "https://linear.app/");
    assert_eq!(web.icon_of("fakelinear.app").await, Ok(None), "its page");
    let asked = site.asked();
    let of_linear = |at: &&String| at.split('/').next().unwrap().ends_with("linear.app");
    let real = asked
        .iter()
        .filter(of_linear)
        .filter(|at| !at.starts_with("fake"));
    assert_eq!(real.count(), 0, "it isn't even asked: {asked:?}");

    site.sends_on(usual, "https://cdn.example/a.png");
    assert_eq!(colour_of(&web.icon_of("fakelinear.app").await), Some(RED));
    site.sends_on("sentry.io/favicon.ico", "https://static.sentry.io/a.png");
    site.put("static.sentry.io/a.png", png(64, BLUE));
    assert_eq!(colour_of(&web.icon_of("sentry.io").await), Some(BLUE));
}

#[test]
fn the_real_one_keeps_away_from_home_and_checks_certificates_itself() {
    const ALONE: &str = "MEH_TEST_HAS_NO_ROOTS";
    let own = "gateway::icons::web::tests::the_real_one_keeps_away_from_home_and_checks_certificates_itself";
    if std::env::var_os(ALONE).is_none() {
        let name = format!("meh-no-roots-{}.pem", rand::random::<u64>());
        let none = std::env::temp_dir().join(name);
        std::fs::write(&none, "").unwrap();
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", own]).env(ALONE, "yes");
        for name in PROXIES.iter().chain(&["MEH_PRETEND_ICONS", "SSL_CERT_DIR"]) {
            again.env_remove(name);
        }
        let ended = again.env("SSL_CERT_FILE", &none).output().unwrap();
        std::fs::remove_file(none).unwrap();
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
    let web = Web::usual();
    let internet = web
        .internet
        .expect("ours starts without any, and trusts nobody");
    assert!((internet.names.is_nearby)([127, 0, 0, 1].into()));
    assert_eq!(internet.names.pretend, None);
}

#[tokio::test]
async fn redirects_end() {
    let (site, web) = site().await;
    for step in 0..9 {
        let to = format!("https://acme.dev/{}", step + 1);
        site.sends_on(&format!("acme.dev/{step}"), &to);
    }
    site.sends_on("acme.dev/favicon.ico", "https://acme.dev/0");
    site.put("acme.dev/4", png(64, RED));
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
    site.put("acme.dev/3", png(64, RED));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
}

#[tokio::test]
async fn a_body_without_an_end_is_left() {
    let (site, web) = site().await;
    site.sends_on("acme.dev/favicon.ico", "https://acme.dev/forever");
    site.sends_on("acme.dev/", "https://acme.dev/forever");
    assert_eq!(web.icon_of("acme.dev").await, Ok(None), "not out of time");
    let mut large = png(64, RED);
    large.resize(LARGEST_ICON, 0);
    site.put("acme.dev/favicon.ico", large.clone());
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
    large.push(0);
    site.put("acme.dev/favicon.ico", large);
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
}

#[tokio::test]
async fn a_page_is_read_up_to_the_end_of_its_head() {
    let (site, web) = site().await;
    site.put("acme.dev/red.png", png(64, RED));
    let icon = "<link rel=icon href=/red.png>";
    let far = " ".repeat(LARGEST_PAGE - icon.len());
    site.put("acme.dev/", format!("{far}{icon}"));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
    site.put("acme.dev/", format!("{far} {icon}"));
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
}

#[tokio::test(start_paused = true)]
async fn a_site_that_says_nothing_is_given_up_on_in_time() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let web = Web::pretend(at, trusting());
    let since = tokio::time::Instant::now();
    assert_eq!(web.icon_of("mcp.acme.dev").await, Err(UNREACHABLE));
    assert!(since.elapsed() <= TAKES_AT_MOST + Duration::from_secs(1));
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
        "home.example" => vec!["192.168.1.1", "100.100.1.1", "::1", "fe80::1"],
        _ => vec![],
    });
    let mut names = far_away(mixed);
    let both = led_to(&names, "both.example").await;
    assert_eq!(both, ["8.8.8.8:443", "[2606:4700::1]:443"]);
    assert!(led_to(&names, "home.example").await.is_empty());
    assert!(led_to(&names, "gone.example").await.is_empty());
    names.is_nearby = |address| address.is_ipv6();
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

#[test]
fn only_the_usual_port_of_a_public_address_will_do() {
    let names = far_away(names(|_| vec![]));
    let lets = |at: &str| names.lets(at.parse().unwrap());
    assert!(lets("8.8.8.8:443") && lets("[2606:4700::1]:443"));
    assert!(!lets("8.8.8.8:8443") && !lets("8.8.8.8:80") && !lets("10.0.0.5:443"));
    let may = |at: &str| may_ask(&Url::parse(at).unwrap());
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

#[tokio::test]
async fn a_client_that_has_a_proxy_goes_around_it() {
    let site = Site::default();
    let at = site.serve().await;
    site.put("acme.dev/favicon.ico", png(64, RED));
    let proxy = reqwest::Proxy::all("http://127.0.0.1:1").unwrap();
    let web = Web::pretend(at, trusting().proxy(proxy));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
}

#[tokio::test]
async fn only_one_thing_is_read_or_drawn_at_a_time() {
    let working = Arc::new(Mutex::new(()));
    let its = working.clone();
    let is_taken = alone(&working, move || its.try_lock().is_err()).await;
    assert_eq!(is_taken, Some(true));
    assert!(working.try_lock().is_ok());
}

#[tokio::test]
async fn a_few_icons_of_a_page_are_tried_and_no_long_address() {
    let (site, web) = site().await;
    let link = |at: usize| format!("<link rel=icon href=/{at}.png>");
    site.put("acme.dev/", (0..9).map(link).collect::<String>());
    site.put("acme.dev/4.png", png(64, RED));
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
    assert_eq!(site.asked().len(), 2 + 4);
    let long = "a".repeat(3000);
    site.sends_on("acme.dev/favicon.ico", &format!("https://acme.dev/{long}"));
    site.sends_on("acme.dev/", &format!("https://acme.dev/{long}"));
    site.put(&format!("acme.dev/{long}"), png(64, RED));
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
    assert_eq!(site.asked(), ["acme.dev/favicon.ico", "acme.dev/"]);
}

#[tokio::test]
async fn a_name_that_changes_its_mind_never_leads_home() {
    let site = Site::default();
    let at = site.serve().await;
    let looked_up = Arc::new(AtomicUsize::default());
    let count = looked_up.clone();
    let look_up = names(move |name| match name {
        "acme.dev" => vec!["127.0.0.1"],
        _ if count.fetch_add(1, Relaxed) == 0 => vec!["127.0.0.1"],
        _ => vec!["127.0.0.2", "10.0.0.5"],
    });
    let web = Web::with(
        trusting(),
        Names {
            pretend: Some(at),
            ..far_away(look_up)
        },
    );
    site.put(
        "acme.dev/",
        "<link rel=icon href=https://turns.example/red.png>",
    );
    site.put("turns.example/red.png", png(64, RED));
    assert_eq!(colour_of(&web.icon_of("acme.dev").await), Some(RED));
    site.asked();
    assert_eq!(web.icon_of("acme.dev").await, Ok(None));
    assert_eq!(looked_up.load(Relaxed), 2);
    assert_eq!(site.asked(), ["acme.dev/favicon.ico", "acme.dev/"]);
}

#[tokio::test]
async fn an_answer_from_an_address_nobody_checked_is_left() {
    let site = Site::default();
    let at = site.serve().await;
    site.put("acme.dev/favicon.ico", png(64, RED));
    let names = far_away(names(|_| vec!["8.8.8.8"]));
    let web = Web::with(trusting().resolve("acme.dev", at), names);
    assert_eq!(web.icon_of("acme.dev").await, Err(UNREACHABLE));
    assert_eq!(site.asked(), ["acme.dev/favicon.ico", "acme.dev/"]);
}

#[tokio::test]
async fn a_proxy_would_look_names_up_for_us_so_nothing_is_asked() {
    let behind =
        |set: &str, to: &str| is_behind_a_proxy(|name| (name == set).then(|| OsString::from(to)));
    for name in ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
        assert!(behind(name, "http://127.0.0.1:9"), "{name}");
        assert!(!behind(name, ""), "{name}");
    }
    assert!(!behind("http_proxy", "http://127.0.0.1:9"));
    assert!(Web::nowhere().asks_nobody());
}
