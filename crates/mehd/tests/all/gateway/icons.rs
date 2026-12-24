use super::*;
use axum::{Router, body::Body, extract::Request, http::Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    api::{
        extensions::GetDrawing,
        icons::{GetIcon, LookForIcons},
    },
    icons::sum_of,
    listen::encrypt,
    tls,
};
use mehd::gateway::icons::popular_sites;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};
use tokio::{net::TcpListener, sync::watch};

const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAPElEQVR4nO3OsRUAEBBEQRQiEui/GoFII3RAQGYmvnf7QwB+F08HveZ5M1Da2G6km+cvCBAgQIAAAQIAFm8oBCBqwZYgAAAAAElFTkSuQmCC";

const BLUE: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAMUlEQVR42u3OMQ0AMAgAQZR0xr8evFAJDExt7pLfPwJgcLJ6kwEDBgwYMGDg/QHgexd2ByEf/5GlDQAAAABJRU5ErkJggg==";

#[derive(Clone)]
struct Sites {
    at: SocketAddr,
    icons: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    asked: Arc<Mutex<Vec<String>>>,
    is_open: watch::Sender<bool>,
}

impl Sites {
    async fn serve() -> Self {
        let certificate = tls::GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = encrypt(listener, config.into(), None).unwrap();
        let sites = Self {
            at: listener.address,
            icons: Arc::default(),
            asked: Arc::default(),
            is_open: watch::Sender::new(true),
        };
        let its = sites.clone();
        let router = Router::new().fallback(move |request: Request| its.clone().answer(request));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        sites
    }

    async fn answer(self, request: Request) -> Response<Body> {
        let named = request.headers().get("host");
        let named = named.map(|host| host.to_str().unwrap().to_owned());
        let host = request.uri().host().map(str::to_owned).or(named).unwrap();
        self.asked.lock().unwrap().push(host.clone());
        let mut is_open = self.is_open.subscribe();
        is_open.wait_for(|is_open| *is_open).await.unwrap();
        let icon = self.icons.lock().unwrap().get(&host).cloned();
        let is_there = request.uri().path() == "/favicon.ico" && icon.is_some();
        Response::builder()
            .status(if is_there { 200 } else { 404 })
            .body(icon.unwrap_or_default().into())
            .unwrap()
    }

    fn put(&self, host: &str) {
        let is_ours = popular_sites().any(|site| site == host);
        self.put_as(host, if is_ours { RED } else { BLUE });
    }

    fn put_as(&self, host: &str, icon: &str) {
        let icon = STANDARD.decode(icon).unwrap();
        self.icons.lock().unwrap().insert(host.to_owned(), icon);
    }

    fn internet(&self) -> Internet {
        let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
        Internet::pretend(self.at, trusting)
    }

    fn asked(&self) -> BTreeSet<String> {
        self.asked.lock().unwrap().drain(..).collect()
    }

    async fn were_asked(&self, host: &str) {
        let asked = async || self.asked.lock().unwrap().clone();
        meh_testing::until(asked, |asked| asked.iter().any(|it| it == host)).await;
    }
}

fn server_at(url: &str) -> McpServer {
    McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    }
}

fn connector(server: McpServer) -> (ConnectorId, Asks) {
    let id = ConnectorId::made_at(1);
    let name = format!("One {id}");
    (id, Asks::Connector { id, name, server })
}

async fn news_of(app: &Client) -> (Stream<News>, Index) {
    let news = app.follow(FollowNews::OURS).await.unwrap();
    (news, Index::default())
}

async fn look(app: &Client) {
    app.ask(LookForIcons {}).await.unwrap();
}

fn ours() -> BTreeSet<String> {
    popular_sites().map(str::to_owned).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn icons_are_asked_for_when_someone_looks_and_then_kept() {
    let sites = Sites::serve().await;
    let net = Net::on(sites.internet()).await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let (mut news, mut index) = news_of(&app).await;
    popular_sites().for_each(|site| sites.put(site));
    sites.put("mcp.acme.dev");
    let (_, acme) = connector(server_at("https://mcp.acme.dev/mcp"));
    change(&app, [acme]).await;
    until(&mut news, &mut index, |index| !index.icons.is_empty()).await;
    assert_eq!(sites.asked(), ["mcp.acme.dev".to_owned()].into());

    look(&app).await;
    let all = ours().len() + 1;
    until(&mut news, &mut index, |index| index.icons.len() == all).await;
    assert_eq!(sites.asked(), ours());

    let icon = &index.icons["mcp.acme.dev"];
    let get = |sum: &str| app.file(GetIcon { sum: sum.into() });
    let picture = get(&icon.sum).await.unwrap();
    assert_eq!(picture.mime, "image/png");
    assert_eq!(sum_of(&picture.bytes.0), icon.sum);
    let Err(ClientError::Refused { code, .. }) = get("abc").await else {
        panic!("there's no such icon");
    };
    assert_eq!(code, ErrorCode::Gone);
    let (own, key) = (net.gateway.id(), net.gateway.key().clone());
    let there = Elsewhere {
        internet: sites.internet(),
        ..nowhere()
    };
    let again = Gateway::open_with(&net.dir.join("atlas"), own, key, "atlas", there);
    let again = again.unwrap();
    assert_eq!(again.index().icons, index.icons);
    look(&app).await;
    assert!(sites.asked().is_empty(), "they're good for a month");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gets_the_drawing_of_every_agent_and_provider() {
    let remote = remote_in(Net::new().await).await;
    let (_, index) = remote.ready().await;
    let state = &index.state;
    let shipped = state.about_each().map(|(_, its)| its.into_owned());
    let shipped = shipped.filter(|its| its.agent.is_some() || its.provider.is_some());
    let icons = shipped.flat_map(|its| {
        [
            its.icon.clone(),
            its.provider.map_or(its.icon, |its| its.icon),
        ]
    });
    let icons: BTreeSet<_> = icons.map(Option::unwrap).collect();
    assert!(icons.len() > 4 && icons.contains("radius"));
    for icon in icons {
        let sum = index.drawings[&icon].clone();
        let png = remote.app.file(GetDrawing { sum: sum.clone() }).await;
        let png = png.unwrap();
        assert_eq!(png.mime, "image/png");
        assert_eq!(sum_of(&png.bytes.0), sum, "{icon}");
    }
    let Err(ClientError::Refused { code, .. }) =
        remote.app.file(GetDrawing { sum: "abc".into() }).await
    else {
        panic!("there's no such drawing");
    };
    assert_eq!(code, ErrorCode::Gone);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_was_added_is_asked_for() {
    let sites = Sites::serve().await;
    let remote = remote_in(Net::on(sites.internet()).await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let app = &remote.app;
    sites.put("acme.dev");
    let command = McpServer::Command {
        command: "npx".into(),
        args: vec!["-y".into(), "acme.dev".into()],
        secrets: vec![],
    };
    let local = connector(server_at("https://10.0.0.5:8080/mcp")).1;
    let unencrypted = connector(server_at("http://mcp.other.dev/mcp")).1;
    change(app, [connector(command).1, local, unencrypted]).await;
    change(app, [connector(server_at("https://mcp.acme.dev/mcp")).1]).await;
    until(&mut news, &mut index, |index| !index.icons.is_empty()).await;
    let asked = ["acme.dev", "mcp.acme.dev"].map(str::to_owned);
    assert_eq!(sites.asked(), asked.into());
    let names: Vec<_> = index.icons.keys().collect();
    assert_eq!(names, ["mcp.acme.dev"], "it's still known by its own host");

    let worker = remote.client.ask(LookForIcons {}).await;
    assert!(worker.is_err(), "a device that runs threads can't ask");
    assert!(sites.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_connector_takes_its_icon_with_it() {
    let sites = Sites::serve().await;
    let net = Net::on(sites.internet()).await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let (mut news, mut index) = news_of(&app).await;
    for host in ["mcp.acme.dev", "linear.app", "mcp.slow.dev"] {
        sites.put(host);
    }
    let (acme, add_acme) = connector(server_at("https://mcp.acme.dev/mcp"));
    let (linear, add_linear) = connector(server_at("https://mcp.linear.app/mcp"));
    change(&app, [add_acme, add_linear]).await;
    until(&mut news, &mut index, |index| index.icons.len() == 2).await;
    let sum = index.icons["linear.app"].sum.clone();
    let gone = [acme, linear].map(Asks::RemoveConnector);
    change(&app, gone).await;
    until(&mut news, &mut index, |index| index.icons.len() == 1).await;
    assert!(index.icons.contains_key("linear.app"), "it's on our list");
    assert_eq!(index.icons["linear.app"].sum, sum);

    sites.asked();
    sites.is_open.send_replace(false);
    let (slow, add) = connector(server_at("https://mcp.slow.dev/mcp"));
    change(&app, [add]).await;
    sites.were_asked("mcp.slow.dev").await;
    change(&app, [Asks::RemoveConnector(slow)]).await;
    sites.is_open.send_replace(true);
    sites.put("mcp.last.dev");
    change(&app, [connector(server_at("https://mcp.last.dev/mcp")).1]).await;
    until(&mut news, &mut index, |index| {
        index.icons.contains_key("mcp.last.dev")
    })
    .await;
    let names = |index: &Index| index.icons.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&index), ["linear.app", "mcp.last.dev"]);

    sites.asked();
    change(&app, [connector(server_at("https://mcp.acme.dev/mcp")).1]).await;
    until(&mut news, &mut index, |index| index.icons.len() == 3).await;
    assert_eq!(
        sites.asked(),
        ["mcp.acme.dev".to_owned()].into(),
        "it was forgotten"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connector_that_goes_while_it_waits_its_turn_is_never_asked() {
    let sites = Sites::serve().await;
    let net = Net::on(sites.internet()).await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let (mut news, mut index) = news_of(&app).await;
    popular_sites().for_each(|site| sites.put(site));
    sites.is_open.send_replace(false);
    look(&app).await;
    let asked = async || sites.asked.lock().unwrap().len();
    meh_testing::until(asked, |asked| *asked == 6).await;
    let (waits, add) = connector(server_at("https://mcp.waits.dev/mcp"));
    change(&app, [add]).await;
    change(&app, [Asks::RemoveConnector(waits)]).await;
    sites.is_open.send_replace(true);
    let all = ours().len();
    until(&mut news, &mut index, |index| index.icons.len() == all).await;
    sites.put("mcp.last.dev");
    change(&app, [connector(server_at("https://mcp.last.dev/mcp")).1]).await;
    until(&mut news, &mut index, |index| index.icons.len() == all + 1).await;
    let asked = sites.asked();
    assert!(!asked.contains("mcp.waits.dev"), "{asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connector_that_comes_back_meanwhile_gets_its_icon() {
    let sites = Sites::serve().await;
    let net = Net::on(sites.internet()).await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let (mut news, mut index) = news_of(&app).await;
    sites.put("mcp.slow.dev");
    sites.is_open.send_replace(false);
    let add = || connector(server_at("https://mcp.slow.dev/mcp"));
    let (slow, first) = add();
    change(&app, [first]).await;
    sites.were_asked("mcp.slow.dev").await;
    change(&app, [Asks::RemoveConnector(slow)]).await;
    change(&app, [add().1]).await;
    sites.is_open.send_replace(true);
    until(&mut news, &mut index, |index| !index.icons.is_empty()).await;
    let asked = sites.asked.lock().unwrap().clone();
    assert!(
        asked.len() <= 2,
        "the first was given up when it went: {asked:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_of_a_known_services_icon_goes_even_when_it_was_found_first() {
    let sites = Sites::serve().await;
    let net = Net::on(sites.internet()).await;
    net.works();
    let app = net.join("laptop", DeviceKind::App).await;
    let (mut news, mut index) = news_of(&app).await;
    sites.put("linear.app");
    sites.put("mcp.acme.dev");
    sites.put_as("copylinear.app", RED);
    let (_, copy) = connector(server_at("https://copylinear.app/mcp"));
    let (_, acme) = connector(server_at("https://mcp.acme.dev/mcp"));
    change(&app, [copy, acme]).await;
    until(&mut news, &mut index, |index| index.icons.len() == 2).await;
    let (_, linear) = connector(server_at("https://mcp.linear.app/mcp"));
    change(&app, [linear]).await;
    let has_linears = |index: &Index| index.icons.contains_key("linear.app");
    until(&mut news, &mut index, has_linears).await;
    let names: Vec<_> = index.icons.keys().collect();
    assert_eq!(names, ["linear.app", "mcp.acme.dev"]);

    let (_, later) = connector(server_at("https://mcp.later.dev/mcp"));
    sites.put_as("othercopy.dev", RED);
    sites.put("mcp.later.dev");
    let (_, copy) = connector(server_at("https://othercopy.dev/mcp"));
    change(&app, [copy]).await;
    sites.were_asked("othercopy.dev").await;
    change(&app, [later]).await;
    let has_later = |index: &Index| index.icons.contains_key("mcp.later.dev");
    until(&mut news, &mut index, has_later).await;
    assert!(!index.icons.contains_key("othercopy.dev"));
}
