use super::{Asks, ClientError, Result, builder, built, put_first, send};
use crate::{
    api::{Endpoint, members::MakeChallenge},
    listen::is_itself,
};
use reqwest::Method;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, watch},
    task::JoinSet,
    time::{Instant, sleep, timeout},
};

const HEAD_START: Duration = Duration::from_millis(250);
const RACE: Duration = Duration::from_secs(20);
const QUIET: Duration = Duration::from_secs(10);
const PONG: Duration = Duration::from_secs(15);
const PROMPT: Duration = Duration::from_secs(3);
const BETWEEN_LOOKS: Duration = Duration::from_secs(1);
pub const IN_FLIGHT_PER_STREAM: u32 = 128 * 1024;
const IN_FLIGHT: u32 = 256 * 1024;

pub(super) struct ActiveEndpoint {
    pub address: String,
    pub http: reqwest::Client,
    pub number: u64,
}

pub(super) struct EndpointPool {
    tls: rustls::ClientConfig,
    addresses: std::sync::Mutex<Vec<String>>,
    on_a_vpn: std::sync::Mutex<Vec<String>>,
    held: Mutex<Option<Arc<ActiveEndpoint>>>,
    live: watch::Sender<u64>,
    hints: watch::Sender<u64>,
    looked: Mutex<Option<Instant>>,
    made: AtomicU64,
}

pub(super) fn keeps_alive(client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    client
        .http2_keep_alive_interval(QUIET)
        .http2_keep_alive_timeout(PONG)
        .http2_keep_alive_while_idle(true)
        .http2_initial_stream_window_size(IN_FLIGHT_PER_STREAM)
}

async fn answers(http: &reqwest::Client, address: &str) -> Result<()> {
    let path = MakeChallenge::PATH;
    let request = http
        .post(format!("https://{address}{path}"))
        .json(&MakeChallenge {});
    send(request, &Asks::new(Method::POST, path), address)
        .await
        .map(drop)
}

impl EndpointPool {
    pub fn new(mut tls: rustls::ClientConfig, addresses: Vec<String>) -> Self {
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Self {
            tls,
            addresses: std::sync::Mutex::new(addresses),
            on_a_vpn: std::sync::Mutex::default(),
            held: Mutex::default(),
            live: watch::channel(0).0,
            hints: watch::channel(0).0,
            looked: Mutex::default(),
            made: AtomicU64::new(1),
        }
    }

    pub fn addresses(&self) -> Vec<String> {
        self.addresses.lock().unwrap().clone()
    }

    pub fn change_addresses<T>(&self, change: impl FnOnce(&mut Vec<String>) -> T) -> T {
        change(&mut self.addresses.lock().unwrap())
    }

    pub fn are_on_a_vpn(&self, addresses: &[String]) {
        let mut known = self.on_a_vpn.lock().unwrap();
        if *known == addresses {
            return;
        }
        *known = addresses.to_vec();
        drop(known);
        let first = self.addresses().into_iter().next();
        if let Some(used) = first.filter(|_| *self.live.borrow() != 0) {
            self.say_how(&used);
        }
    }

    fn say_how(&self, address: &str) {
        let on_a_vpn = self.on_a_vpn.lock().unwrap();
        meh_telemetry::set_gateway_transport(match address {
            _ if is_itself(address) => "loopback",
            _ if on_a_vpn.iter().any(|known| known == address) => "vpn",
            _ => "network",
        });
    }

    pub fn live(&self) -> watch::Receiver<u64> {
        self.live.subscribe()
    }

    pub fn hints(&self) -> watch::Receiver<u64> {
        self.hints.subscribe()
    }

    pub async fn get(&self) -> Result<Arc<ActiveEndpoint>> {
        let mut held = self.held.lock().await;
        if let Some(way) = held.as_ref()
            && *self.live.borrow() == way.number
        {
            return Ok(way.clone());
        }
        let mut hints = self.hints();
        let way = loop {
            tokio::select! {
                way = self.race() => break way?,
                _ = hints.changed() => {}
            }
        };
        Ok(self.keep(&mut held, way))
    }

    fn keep(
        &self,
        held: &mut Option<Arc<ActiveEndpoint>>,
        way: ActiveEndpoint,
    ) -> Arc<ActiveEndpoint> {
        self.change_addresses(|addresses| {
            if let Some(at) = addresses.iter().position(|known| *known == way.address) {
                addresses[..=at].rotate_right(1);
            }
        });
        self.say_how(&way.address);
        let way = Arc::new(way);
        *held = Some(way.clone());
        self.live.send_replace(way.number);
        way
    }

    pub fn lost(&self, way: &ActiveEndpoint) {
        self.live.send_if_modified(|live| {
            let was_live = *live == way.number;
            if was_live {
                *live = 0;
            }
            was_live
        });
    }

    fn http(&self) -> Result<reqwest::Client> {
        let client = keeps_alive(builder(self.tls.clone()));
        built(client.http2_initial_connection_window_size(IN_FLIGHT))
    }

    async fn race(&self) -> Result<ActiveEndpoint> {
        let addresses = self.addresses();
        let Some(address) = addresses.first().cloned() else {
            return Err(ClientError::Lost);
        };
        let nobody = ClientError::Unreachable { address };
        timeout(RACE, self.first_to_answer(addresses))
            .await
            .unwrap_or(Err(nobody))
    }

    async fn first_to_answer(&self, addresses: Vec<String>) -> Result<ActiveEndpoint> {
        let mut waiting = addresses.into_iter();
        let mut racing = JoinSet::new();
        let mut why = None;
        loop {
            if let Some(address) = waiting.next() {
                let http = self.http()?;
                let number = self.made.fetch_add(1, Ordering::Relaxed);
                racing.spawn(async move {
                    answers(&http, &address).await.map(|()| ActiveEndpoint {
                        address,
                        http,
                        number,
                    })
                });
            } else if racing.is_empty() {
                return Err(why.unwrap_or(ClientError::Lost));
            }
            let is_last = waiting.len() == 0;
            let ended = tokio::select! {
                ended = racing.join_next() => ended,
                () = sleep(HEAD_START), if !is_last => continue,
            };
            match ended {
                Some(Ok(Ok(way))) => return Ok(way),
                Some(Ok(Err(error @ ClientError::WrongGateway { .. }))) => {
                    why = why.or(Some(error));
                }
                Some(Ok(Err(error))) => why = Some(error),
                Some(Err(_)) | None => {}
            }
        }
    }

    pub async fn find_at(&self, address: String) -> Result<()> {
        let http = self.http()?;
        match timeout(RACE, answers(&http, &address)).await {
            Ok(Err(ClientError::Lost)) | Err(_) => {
                return Err(ClientError::Unreachable { address });
            }
            Ok(answer) => answer?,
        }
        self.change_addresses(|addresses| put_first(addresses, address));
        self.hints.send_modify(|hints| *hints += 1);
        Ok(())
    }

    pub async fn look_again(&self) {
        let Ok(mut looked) = self.looked.try_lock() else {
            return;
        };
        if looked.is_some_and(|at| at.elapsed() < BETWEEN_LOOKS) {
            return;
        }
        *looked = Some(Instant::now());
        self.hints.send_modify(|hints| *hints += 1);
        let way = match self.held.try_lock() {
            Ok(held) => held.clone(),
            Err(_) => return,
        };
        let Some(way) = way.filter(|way| *self.live.borrow() == way.number) else {
            return;
        };
        let old = answers(&way.http, &way.address);
        tokio::pin!(old);
        if let Ok(answer) = timeout(PROMPT, &mut old).await {
            if answer.is_err() {
                self.lost(&way);
            }
            return;
        }
        let new = tokio::select! {
            answer = &mut old => answer.err().map(Err),
            new = self.race() => Some(new),
        };
        match new {
            None => {}
            Some(Ok(new)) => {
                self.keep(&mut *self.held.lock().await, new);
            }
            Some(Err(_)) => self.lost(&way),
        }
    }
}
