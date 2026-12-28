use super::super::serving;
use crate::{
    gateway::{
        Gateway, Keep, While,
        bench::{Adds, Bench, connector},
        shared::sign_ins::{self, Access, Network},
    },
    internet::Internet,
};
use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use meh_link::{api::connectors::RemoveConnector, shared::McpServer, tls};
use meh_proto::id::ConnectorId;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::net::TcpListener;
use url::Url;

const ON_THE_INTERNET: &str = "127.0.0.1";
const NEARBY: &str = match cfg!(target_os = "macos") {
    true => "::1",
    false => "127.0.0.2",
};

fn answers(asked: &Value) -> Response {
    let result = match asked["method"].as_str().unwrap() {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
            "serverInfo": {"name": "tracker", "version": "1"}}),
        "tools/list" => json!({"tools": []}),
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})).into_response()
}

type Meanwhile = Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>;

struct Place {
    port: u16,
    asked: Arc<AtomicUsize>,
    meanwhile: Meanwhile,
}

impl Place {
    async fn at(ip: &str, port: u16) -> Self {
        let ip: IpAddr = ip.parse().unwrap();
        let listener = TcpListener::bind((ip, port)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(AtomicUsize::new(0));
        let counts = asked.clone();
        let meanwhile = Meanwhile::default();
        let happens = meanwhile.clone();
        let router = Router::new().route(
            "/mcp",
            post(async move |Json(asked): Json<Value>| {
                counts.fetch_add(1, Ordering::SeqCst);
                if let Some(happens) = happens.get() {
                    happens();
                }
                answers(&asked)
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            port,
            asked,
            meanwhile,
        }
    }

    fn times_asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

struct Office {
    bench: Bench,
    is_nearby: Arc<AtomicBool>,
    url: String,
    connector: ConnectorId,
}

impl Office {
    fn with(host: &str, port: u16, is_nearby: bool) -> Self {
        let is_nearby = Arc::new(AtomicBool::new(is_nearby));
        let nearby = is_nearby.clone();
        let look_up = move |name: &str| match name {
            "mcp.example" if nearby.load(Ordering::SeqCst) => vec![NEARBY],
            "mcp.example" => vec![ON_THE_INTERNET],
            _ => vec![],
        };
        let pretend = Some(([127, 0, 0, 1], 443).into());
        let internet = Internet::led_by(tls::internet(), look_up, pretend);
        let office = Self {
            bench: Bench::on(internet),
            is_nearby,
            url: format!("http://{host}:{port}/mcp"),
            connector: connector(),
        };
        office.adds();
        office
    }

    fn adds(&self) {
        let server = McpServer::Http {
            url: self.url.clone(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let (id, name) = (self.connector, "Tracker".to_owned());
        let gateway = &self.bench.gateway;
        gateway.set(Adds::Connector { id, name, server }).unwrap();
    }

    async fn looks(&self) -> Result<(), String> {
        let looked = serving::look_again(&self.bench.gateway, self.connector.into()).await;
        looked.map_err(|why| why.to_string())
    }

    fn access(&self) -> Access {
        self.access_in(&self.bench.gateway, &self.url)
    }

    fn access_in(&self, gateway: &Gateway, url: &str) -> Access {
        let whose = self.connector.into();
        let (clients, network) =
            gateway.with(|core| sign_ins::connector_clients(&core.view(), whose, url));
        clients.access(&Url::parse(url).unwrap(), network)
    }
}

#[tokio::test]
async fn a_connector_on_the_internet_isnt_followed_to_the_local_network() {
    let service = Place::at(ON_THE_INTERNET, 0).await;
    let nearby = Place::at(NEARBY, service.port).await;
    let office = Office::with("mcp.example", service.port, false);
    assert_eq!(office.access(), Access::Undecided);
    office.looks().await.unwrap();
    assert_eq!(office.access(), Access::Guarded);
    office.is_nearby.store(true, Ordering::SeqCst);
    let why = office.looks().await.unwrap_err();
    let wanted = "mcp.example leads to your gateway's local network now, so meh didn't connect. If \
                  you moved it there, remove this connector and add it again";
    assert_eq!(why, wanted);
    assert_eq!(nearby.times_asked(), 0);
    let again = office.bench.opened_again_online();
    assert_eq!(office.access_in(&again, &office.url), Access::Guarded);
    office.is_nearby.store(false, Ordering::SeqCst);
    office.looks().await.unwrap();
}

#[tokio::test]
async fn one_that_moved_is_followed_once_its_added_again() {
    let service = Place::at(ON_THE_INTERNET, 0).await;
    let nearby = Place::at(NEARBY, service.port).await;
    let mut office = Office::with("mcp.example", service.port, false);
    office.looks().await.unwrap();
    office.is_nearby.store(true, Ordering::SeqCst);
    let connector = office.connector;
    office
        .bench
        .gateway
        .set(RemoveConnector { connector })
        .unwrap();
    office.connector = ConnectorId::made_at(9);
    office.adds();
    assert_eq!(office.access(), Access::Undecided);
    office.looks().await.unwrap();
    assert_eq!(office.access(), Access::Open);
    assert!(nearby.times_asked() > 0);
}

#[tokio::test]
async fn a_company_server_works_by_its_name_and_by_its_address() {
    let nearby = Place::at(NEARBY, 0).await;
    let office = Office::with("mcp.example", nearby.port, true);
    office.looks().await.unwrap();
    assert_eq!(office.access(), Access::Open);
    let again = office.bench.opened_again_online();
    assert_eq!(office.access_in(&again, &office.url), Access::Open);

    let written = Place::at("0.0.0.0", 0).await;
    let office = Office::with("0.0.0.0", written.port, false);
    office.looks().await.unwrap();
    assert_eq!(office.access(), Access::Open);
}

fn is_on_the_internet(gateway: &Gateway, id: ConnectorId, url: &str) {
    let decided = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            sign_ins::decides_network(step, id, url, Some(Network::Internet))
        })
    });
    decided.unwrap();
}

#[tokio::test]
async fn a_connection_that_was_decided_otherwise_meanwhile_isnt_used() {
    let nearby = Place::at(NEARBY, 0).await;
    let office = Office::with("mcp.example", nearby.port, true);
    let (gateway, id) = (office.bench.gateway.clone(), office.connector);
    let url = office.url.clone();
    let decides = move || is_on_the_internet(&gateway, id, &url);
    assert!(nearby.meanwhile.set(Box::new(decides)).is_ok());
    let why = office.looks().await.unwrap_err();
    assert!(why.contains("so meh didn't connect"), "{why}");
    assert_eq!(office.access(), Access::Guarded);
}

#[tokio::test]
async fn nothing_is_decided_until_it_works() {
    let office = Office::with("mcp.example", 1, false);
    assert_eq!(
        office.looks().await.unwrap_err(),
        "couldn't reach mcp.example"
    );
    office.is_nearby.store(true, Ordering::SeqCst);
    assert_eq!(
        office.looks().await.unwrap_err(),
        "couldn't reach mcp.example"
    );
    assert_eq!(office.access(), Access::Undecided);
}

#[tokio::test]
async fn a_clouds_metadata_is_never_a_connector() {
    for host in [
        "169.254.169.254",
        "[fd00:ec2::254]",
        "[::ffff:169.254.169.254]",
    ] {
        let office = Office::with(host, 80, false);
        let why = office.looks().await.unwrap_err();
        assert!(why.contains("meh never connects there"), "{host}: {why}");
        assert!(!why.contains("add it again"), "{host}: {why}");
    }
}

#[tokio::test]
async fn another_address_is_decided_anew() {
    let office = Office::with("mcp.example", 1, false);
    let gateway = &office.bench.gateway;
    let decides = |url: &str| is_on_the_internet(gateway, office.connector, url);
    decides("http://elsewhere.example/mcp");
    assert_eq!(office.access(), Access::Undecided, "that isn't its address");
    decides(&office.url);
    assert_eq!(office.access(), Access::Guarded);
    let there = "http://other.example/mcp";
    assert_eq!(office.access_in(gateway, there), Access::Undecided);
}
