mod egress;
mod git;
mod models;

use super::*;
use crate::{harness::on_device, open_files::lets_a_mac_open_enough, processes::Environment};
use axum::{Router, http::header::HOST};
use meh_proto::profile::{Account, Harness};
use meh_testing::{soon, until};
use std::net::{Ipv4Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SITE: &str = "files.acme.dev";
const REAL: &str = "sk-the-real-one";

struct FakeHost {
    branch: Mutex<Option<String>>,
    key: Mutex<Result<String, String>>,
    asked_for_a_key: Mutex<Vec<ProfileId>>,
    blocked: Mutex<Vec<(ThreadId, BlockedRequest)>>,
    pushed: Mutex<Vec<ThreadId>>,
    github: Option<git::GitHub>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self {
            branch: Mutex::new(Some("meh/own".to_owned())),
            key: Mutex::new(Ok(REAL.to_owned())),
            asked_for_a_key: Mutex::default(),
            blocked: Mutex::default(),
            pushed: Mutex::default(),
            github: None,
        }
    }
}

impl ProxyHost for FakeHost {
    fn gateway_client(&self) -> Option<GatewayClient> {
        None
    }

    fn branch(&self, _: ThreadId) -> Option<String> {
        self.branch.lock().unwrap().clone()
    }

    fn model_key(&self, profile: ProfileId) -> Reply<'_, String> {
        self.asked_for_a_key.lock().unwrap().push(profile);
        let key = self.key.lock().unwrap().clone();
        Box::pin(async move { key })
    }

    fn on_blocked(&self, thread: ThreadId, blocked: BlockedRequest) {
        self.blocked.lock().unwrap().push((thread, blocked));
    }

    fn on_git_push(&self, thread: ThreadId) {
        self.pushed.lock().unwrap().push(thread);
    }

    fn proxy_git(
        &self,
        request: GitRequest,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        let github = self.github.as_ref().expect("this one has no repository");
        Box::pin(github.answers(request))
    }
}

impl FakeHost {
    fn reasons(&self) -> Vec<(String, BlockReason)> {
        let blocked = self.blocked.lock().unwrap();
        let reasons = blocked
            .iter()
            .map(|(_, it)| (it.host.clone(), it.why.clone()));
        reasons.collect()
    }
}

struct RunningProxy {
    proxy: EgressProxy,
    port: u16,
    host: Arc<FakeHost>,
}

fn config(of: Harness, account: &Account) -> EgressProxyConfig {
    EgressProxyConfig {
        dev_server_port: None,
        thread: ThreadId::made_at(1),
        profile: ProfileId::made_at(2),
        repository: "acme/api".to_owned(),
        models: on_device(of).gets_to_its_models(account, None).unwrap(),
    }
}

fn with_a_key(of: Harness) -> EgressProxyConfig {
    config(of, &Account::key(REAL))
}

fn with_a_subscription() -> EgressProxyConfig {
    let person = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    config(Harness::ClaudeCode, &person)
}

async fn start_proxy(
    config: EgressProxyConfig,
    internet: Internet,
    host: FakeHost,
) -> RunningProxy {
    lets_a_mac_open_enough();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = Arc::new(host);
    let proxy = EgressProxy::start(
        ProxyListener::Tcp(listener),
        config,
        ProxyKeys::generate(),
        host.clone(),
        internet,
    );
    RunningProxy { proxy, port, host }
}

fn trusting() -> reqwest::ClientBuilder {
    meh_link::tls::internet()
        .http1_only()
        .tls_danger_accept_invalid_certs(true)
}

fn leads_to(at: SocketAddr) -> Internet {
    Internet::pretend(at, trusting())
}

impl RunningProxy {
    fn environment(&self) -> Environment {
        self.proxy.environment(self.port)
    }

    fn proof(&self) -> String {
        key_for(self.proxy.state.secret.as_ref().unwrap())
    }

    fn client(&self) -> reqwest::Client {
        let proxy = reqwest::Proxy::all(self.proxy.proxy_url(self.port)).unwrap();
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
