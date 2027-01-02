use super::super::super::{StartSignIn, State, start};
use super::*;
use crate::test_harness::{Adds, Bench, Laptop, connector};
use meh_link::shared::McpServer;
use std::net::IpAddr;

const ON_THE_INTERNET: &str = "mcp.example";
const COMPANY: &str = "mcp.corp.example";
const COMPANY_LOGIN: &str = "login.corp.example";
const MOVES: &str = "moves.example";
const IPV6_ONLY: &str = "six.example";
const NEARBY: &str = match cfg!(target_os = "macos") {
    true => "::1",
    false => "127.0.0.2",
};

struct World {
    sign_ins: Services,
    has_moved: Arc<AtomicBool>,
}

fn world() -> World {
    let has_moved = Arc::new(AtomicBool::new(false));
    let moved = has_moved.clone();
    let look_up = move |name: &str| match name {
        MOVES if moved.load(Ordering::SeqCst) => vec![NEARBY],
        ON_THE_INTERNET | MOVES => vec!["127.0.0.1"],
        COMPANY | COMPANY_LOGIN => vec![NEARBY],
        IPV6_ONLY => vec!["2606:4700::1"],
        _ => vec![],
    };
    let build = || meh_link::tls::internet().tls_danger_accept_invalid_certs(true);
    let pretend = Some(([127, 0, 0, 1], 443).into());
    let internet = Internet::led_by(build(), look_up, pretend);
    World {
        sign_ins: Services::through(build, internet, BuiltIn::default()),
        has_moved,
    }
}

async fn on_the_internet(host: &str, change: impl FnOnce(&mut Server)) -> Server {
    serve_encrypted(host, change).await
}

async fn nearby(host: &str, change: impl FnOnce(&mut Server)) -> Server {
    let ip: IpAddr = NEARBY.parse().unwrap();
    serve_encrypted_at(ip, host, change).await
}

impl World {
    async fn signs_in(&self, server: &Server) -> Result<Session> {
        let address = format!("{}/mcp", server.at);
        let begun = self.sign_ins.begin_at(&address, None, REDIRECT.into());
        let (_, attempt) = begun.await?;
        let back = format!("{REDIRECT}?code=the-code&state={}", attempt.state);
        self.sign_ins.finish(whose(), attempt, &back).await
    }
}

fn is_refused<T>(asked: Result<T>) -> bool {
    matches!(asked, Err(Error::LeadsNearby(_)))
}

fn from_before(session: &Session) -> Session {
    let mut before: Value = serde_json::from_str(&session.kept()).unwrap();
    before.as_object_mut().unwrap().remove("network");
    Session::read(&before.to_string()).unwrap()
}

#[tokio::test]
async fn a_server_on_the_internet_cant_lead_its_sign_in_to_the_local_network() {
    let world = world();
    let company = nearby(COMPANY, |_| {}).await;
    let addresses = [
        company.at.clone(),
        company.at.replace(COMPANY, &host_of(NEARBY)),
        "https://10.0.0.5".to_owned(),
        "https://192.168.1.1:8443".to_owned(),
        "https://169.254.169.254".to_owned(),
        "https://[fd00:ec2::254]".to_owned(),
    ];
    type Names = fn(&mut Server, &str);
    let names: [(&str, Names); 5] = [
        ("issuer", |server, at| server.issuer = format!("{at}/login")),
        ("authorization", |server, at| {
            server.also_says = json!({"authorization_endpoint": format!("{at}/authorize")});
        }),
        ("token", |server, at| {
            server.also_says = json!({"token_endpoint": format!("{at}/token")});
        }),
        ("registration", |server, at| {
            server.also_says = json!({"registration_endpoint": format!("{at}/register")});
        }),
        ("redirects", |server, at| {
            server.redirects_login_to = Some(format!("{at}/login"));
        }),
    ];
    for at in &addresses {
        for (what, name) in names {
            let server = on_the_internet(ON_THE_INTERNET, |server| name(server, at)).await;
            let refused = world.signs_in(&server).await;
            let refused = refused.err().map(|why| why.to_string()).unwrap_or_default();
            assert!(!refused.is_empty(), "{what} at {at}");
            assert_eq!(*company.heard.lock().unwrap(), Vec::<String>::new());
        }
    }
    let server = on_the_internet(ON_THE_INTERNET, |server| {
        server.metadata = format!("{}/its-metadata", company.at);
        server.also_says = json!({"revocation_endpoint": "https://10.0.0.5/revoke"});
    });
    let server = server.await;
    let session = world.signs_in(&server).await.unwrap();
    assert_eq!(session.network, Some(Network::Internet));
    assert_eq!(session.client.revocation_endpoint, None);
    assert_eq!(*company.heard.lock().unwrap(), Vec::<String>::new());
}

fn host_of(ip: &str) -> String {
    match ip.contains(':') {
        true => format!("[{ip}]"),
        false => ip.to_owned(),
    }
}

#[tokio::test]
async fn a_company_server_keeps_its_sign_in_on_its_own_network_or_on_the_internet() {
    let world = world();
    let logins = [
        nearby(COMPANY_LOGIN, |_| {}).await,
        on_the_internet(ON_THE_INTERNET, |_| {}).await,
    ];
    for login in logins {
        let server = nearby(COMPANY, |server| {
            server.issuer = format!("{}/login", login.at);
        });
        let server = server.await;
        let address = format!("{}/mcp", server.at);
        let checked = world.sign_ins.check_access(&address, None).await;
        let expected = Checked {
            access: ServerAccess::NeedsSignIn,
            network: Some(Network::Local),
        };
        assert_eq!(checked, expected);
        for is_from_before in [false, true] {
            let mut session = world.signs_in(&server).await.unwrap();
            assert_eq!(session.network, Some(Network::Local));
            session.client.revocation_endpoint = Some(format!("{}/revoke", login.at));
            if is_from_before {
                session = from_before(&session);
            }
            world.sign_ins.renew(whose(), &mut session).await.unwrap();
            assert_eq!(session.access(), Some("access-2"));
            let ended = world.sign_ins.revoke(whose(), &session, Ends::All).await;
            assert_eq!(ended.unwrap(), Ended::There);
        }
    }
}

#[tokio::test]
async fn a_company_server_that_answers_403_keeps_its_sign_in() {
    let world = world();
    let server = nearby(COMPANY, |server| {
        server.turned_away_with = StatusCode::FORBIDDEN
    })
    .await;
    let session = world.signs_in(&server).await.unwrap();
    let mut session = from_before(&session);
    world.sign_ins.renew(whose(), &mut session).await.unwrap();
    assert_eq!(session.network, Some(Network::Local));
}

#[tokio::test]
async fn a_name_that_leads_elsewhere_later_gets_nothing() {
    let world = world();
    let server = on_the_internet(MOVES, |_| {}).await;
    let mut session = world.signs_in(&server).await.unwrap();
    session.client.revocation_endpoint = Some(format!("{}/revoke", server.at));
    world.has_moved.store(true, Ordering::SeqCst);
    let ip: IpAddr = NEARBY.parse().unwrap();
    let port = Url::parse(&server.at).unwrap().port().unwrap();
    let there = serve_encrypted_on((ip, port).into(), MOVES, |_| {}).await;
    let renewed = world.sign_ins.renew(whose(), &mut session).await;
    let why = renewed.unwrap_err();
    assert!(why.passes(), "it's tried again later");
    assert!(
        why.to_string()
            .contains("now points to your gateway's local network"),
        "{why}"
    );
    assert_eq!(session.access(), Some("access-1"));
    let revoked = world.sign_ins.revoke(whose(), &session, Ends::All).await;
    assert!(is_refused(revoked));
    let address = format!("{}/mcp", server.at);
    let network = Some(Network::Internet);
    let begun = world.sign_ins.begin_at(&address, network, REDIRECT.into());
    assert!(is_refused(begun.await));
    assert_eq!(*there.heard.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn an_older_sign_in_goes_on_without_leading_nearby() {
    let world = world();
    let server = on_the_internet(ON_THE_INTERNET, |_| {}).await;
    let mut session = from_before(&world.signs_in(&server).await.unwrap());
    server.heard.lock().unwrap().clear();
    world.sign_ins.renew(whose(), &mut session).await.unwrap();
    assert_eq!(*server.heard.lock().unwrap(), ["/token"]);

    let company = nearby(COMPANY, |_| {}).await;
    let mut session = from_before(&world.signs_in(&server).await.unwrap());
    for at in [&*company.at, "https://10.0.0.5", "https://169.254.169.254"] {
        session.client.token_endpoint = format!("{at}/token");
        let renewed = world.sign_ins.renew(whose(), &mut session).await;
        assert!(is_refused(renewed), "{at}");
    }
    assert_eq!(*company.heard.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn a_page_that_isnt_a_sign_in_decides_nothing() {
    let world = world();
    for path in ["/free", "/not-there"] {
        let server = on_the_internet(ON_THE_INTERNET, |_| {}).await;
        let address = format!("{}{path}", server.at);
        let checked = world.sign_ins.check_access(&address, None).await;
        assert_ne!(checked.access, ServerAccess::NeedsSignIn, "{path}");
        assert_eq!(checked.network, None, "{path}");
    }
}

#[tokio::test]
async fn an_older_company_sign_in_goes_on_without_what_it_was_found_by() {
    let world = world();
    let company = nearby(COMPANY, |_| {}).await;
    let before = from_before(&world.signs_in(&company).await.unwrap());
    let mut before: Value = serde_json::from_str(&before.kept()).unwrap();
    before["server"] = format!("{}/not-there", company.at).into();
    let mut session = Session::read(&before.to_string()).unwrap();
    world.sign_ins.renew(whose(), &mut session).await.unwrap();
    assert_eq!(session.network, Some(Network::Local));
}

#[tokio::test]
async fn where_a_sign_in_ends_is_kept_if_nobody_can_say_where_it_leads() {
    let world = world();
    let ends_at = format!("https://{IPV6_ONLY}/revoke");
    let server = on_the_internet(ON_THE_INTERNET, |server| {
        server.also_says = json!({"revocation_endpoint": ends_at});
    });
    let session = world.signs_in(&server.await).await.unwrap();
    assert_eq!(session.client.revocation_endpoint, Some(ends_at));
}

#[tokio::test]
async fn a_connector_stays_on_its_network_as_soon_as_a_sign_in_begins() {
    let (world, bench) = (world(), Bench::new());
    let server = on_the_internet(ON_THE_INTERNET, |_| {}).await;
    let url = format!("{}/mcp", server.at);
    let gateway = &bench.gateway;
    gateway.with(|core| core.view().mine_mut::<State>().services = world.sign_ins.clone());
    let its = McpServer::Http {
        url: url.clone(),
        secrets: BTreeMap::new(),
        sign_in: true,
    };
    let (id, name) = (connector(), "Tracker".to_owned());
    let added = Adds::Connector {
        id,
        name,
        server: its,
    };
    gateway.set(added).unwrap();
    let laptop = Laptop::joins(gateway);
    let caller = gateway
        .lets_in(laptop.id, &[meh_link::api::Scope::Admin])
        .unwrap();
    let asked = StartSignIn {
        connector: id.into(),
        redirect: REDIRECT.into(),
    };
    start(gateway.clone(), caller, asked).await.unwrap();
    let network = gateway.with(|core| core.view().mine::<State>().network(id.into(), &url));
    assert_eq!(network, Some(Network::Internet));
}
