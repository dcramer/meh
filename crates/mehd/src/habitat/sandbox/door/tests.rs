mod git;
mod models;
mod sites;

use super::*;
use crate::{harness::model_service::gets_to_its_models, processes::Environment};
use axum::Router;
use meh_link::{listen::encrypt, sites::Site, tls::GatewayCertificate};
use meh_proto::profile::{Account, Harness};
use meh_testing::{soon, until};
use std::net::{Ipv4Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LISTED: &str = "files.acme.dev";
const REAL: &str = "sk-the-real-one";

struct Kept {
    sites: Mutex<Sites>,
    branch: Mutex<Option<String>>,
    key: Mutex<Result<String, String>>,
    asked_for_a_key: Mutex<Vec<(ThreadId, ProfileId)>>,
    refused: Mutex<Vec<(ThreadId, Refused)>>,
    pushed: Mutex<Vec<ThreadId>>,
    github: Option<git::GitHub>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            sites: Mutex::new(vec![Site::tunnelled(LISTED)].into()),
            branch: Mutex::new(Some("meh/own".to_owned())),
            key: Mutex::new(Ok(REAL.to_owned())),
            asked_for_a_key: Mutex::default(),
            refused: Mutex::default(),
            pushed: Mutex::default(),
            github: None,
        }
    }
}

impl Keeper for Kept {
    fn sites(&self) -> Sites {
        self.sites.lock().unwrap().clone()
    }

    fn way(&self) -> Option<Way> {
        None
    }

    fn branch(&self, _: ThreadId) -> Option<String> {
        self.branch.lock().unwrap().clone()
    }

    fn model_key(&self, room: ThreadId, profile: ProfileId) -> Reply<'_, String> {
        self.asked_for_a_key.lock().unwrap().push((room, profile));
        let key = self.key.lock().unwrap().clone();
        Box::pin(async move { key })
    }

    fn refused(&self, room: ThreadId, refused: Refused) {
        self.refused.lock().unwrap().push((room, refused));
    }

    fn pushed(&self, room: ThreadId) {
        self.pushed.lock().unwrap().push(room);
    }

    fn carries(&self, errand: Errand) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        let github = self.github.as_ref().expect("this one has no repository");
        Box::pin(github.answers(errand))
    }
}

impl Kept {
    fn whys(&self) -> Vec<(String, Why)> {
        let refused = self.refused.lock().unwrap();
        let whys = refused
            .iter()
            .map(|(_, it)| (it.host.clone(), it.why.clone()));
        whys.collect()
    }
}

struct Opened {
    door: RoomDoor,
    port: u16,
    kept: Arc<Kept>,
}

fn room(of: Harness, account: &Account) -> Lodger {
    Lodger {
        port: None,
        thread: ThreadId::made_at(1),
        profile: ProfileId::made_at(2),
        repository: "acme/api".to_owned(),
        models: gets_to_its_models(of, account).unwrap(),
    }
}

fn with_a_key(of: Harness) -> Lodger {
    room(of, &Account::key(REAL))
}

fn with_a_subscription() -> Lodger {
    let person = Account::Subscription {
        email: None,
        plan: None,
    };
    room(Harness::ClaudeCode, &person)
}

async fn opens(lodger: Lodger, internet: Internet, kept: Kept) -> Opened {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let kept = Arc::new(kept);
    let door = RoomDoor::open(
        Listens::OnAPort(listener),
        lodger,
        Keys::made(),
        kept.clone(),
        internet,
    );
    Opened { door, port, kept }
}

async fn serves_over_tls(router: Router) -> SocketAddr {
    let certificate = GatewayCertificate::generate().unwrap();
    let config = Arc::new(certificate.server_config().unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let listener = encrypt(listener, config.into(), None).unwrap();
    let at = listener.address;
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    at
}

fn trusting() -> reqwest::ClientBuilder {
    meh_link::tls::internet()
        .http1_only()
        .tls_danger_accept_invalid_certs(true)
}

fn leads_to(at: SocketAddr) -> Internet {
    Internet::pretend(at, trusting())
}

impl Opened {
    fn environment(&self) -> Environment {
        self.door.environment(self.port)
    }

    fn proof(&self) -> String {
        key_for(self.door.inside.secret.as_ref().unwrap())
    }

    fn client(&self) -> reqwest::Client {
        let proxy = reqwest::Proxy::all(self.door.proxy(self.port)).unwrap();
        trusting().proxy(proxy).build().unwrap()
    }

    async fn connects(&self) -> TcpStream {
        TcpStream::connect((Ipv4Addr::LOCALHOST, self.port))
            .await
            .unwrap()
    }

    async fn says(&self, head: &str) -> (TcpStream, String) {
        let mut stream = self.connects().await;
        let proof = format!("\r\nproxy-authorization: {}\r\n", self.proof());
        let head = head.replacen("\r\n", &proof, 1);
        stream.write_all(head.as_bytes()).await.unwrap();
        let answer = head_of(&mut stream).await;
        (stream, answer)
    }

    async fn status(&self, head: &str) -> u16 {
        status_in(&self.says(head).await.1)
    }

    async fn asks_to_connect(&self, to: &str) -> (TcpStream, u16) {
        let (stream, answer) = self
            .says(&format!("CONNECT {to} HTTP/1.1\r\nhost: {to}\r\n\r\n"))
            .await;
        (stream, status_in(&answer))
    }
}

async fn head_of(stream: &mut (impl AsyncRead + Unpin)) -> String {
    let mut said = vec![];
    while !said.ends_with(b"\r\n\r\n") {
        match soon(stream.read_u8()).await {
            Ok(byte) => said.push(byte),
            Err(_) => break,
        }
    }
    String::from_utf8(said).unwrap()
}

fn status_in(answer: &str) -> u16 {
    let status = answer.split(' ').nth(1).and_then(|it| it.parse().ok());
    status.unwrap_or_else(|| panic!("that's no answer: {answer:?}"))
}

async fn is_closed(stream: &mut (impl AsyncRead + Unpin)) {
    let mut rest = vec![];
    let _ = soon(stream.read_to_end(&mut rest)).await;
    assert!(rest.is_empty(), "{:?}", String::from_utf8_lossy(&rest));
}
