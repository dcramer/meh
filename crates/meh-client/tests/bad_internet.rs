use axum::{
    Json, Router,
    extract::State,
    http::{HeaderValue, Method, StatusCode, Uri, Version, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use meh_client::{
    answers::Answers,
    board::{Board, Notice},
    link::{Following, Link, Told},
    outbox::Outbox,
};
use meh_link::{
    api::{
        AskedUpdate, ErrorCode, Hidden, Index, News, Problem,
        members::{Challenge, Token},
        settings::Change,
        threads::PinThread,
        updates::{OfferBuilds, Offered, UpdateDevices},
    },
    client::{Client, ClientError, Paired},
    keys::DeviceKey,
    listen::encrypt,
    pairing::{Bytes, DeviceKind},
    shared::Device,
    tls::GatewayCertificate,
};
use meh_proto::id::{DeviceId, ThreadId};
use meh_testing::{pretend_it_takes, quickly};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{Instant, sleep, timeout},
};
use tokio_rustls::TlsAcceptor;

#[derive(Default)]
struct Seen {
    news: AtomicU32,
    work: AtomicU32,
    unknown: Mutex<Vec<String>>,
    versions: Mutex<Vec<Version>>,
    hangs_up: bool,
    is_older: AtomicBool,
    padding: usize,
}

struct Gateway {
    seen: Arc<Seen>,
    certificate: GatewayCertificate,
    address: String,
}

fn event(news: &News) -> String {
    format!("data: {}\n\n", serde_json::to_string(news).unwrap())
}

async fn news(State(seen): State<Arc<Seen>>, version: Version, asked: Uri) -> Response {
    if seen.is_older.load(Ordering::Relaxed) {
        return unknown(State(seen), Method::GET, asked).await;
    }
    seen.news.fetch_add(1, Ordering::Relaxed);
    seen.versions.lock().unwrap().push(version);
    let all = event(&News::All {
        index: Box::new(Index::default()),
    });
    let all = format!(": {}\n\n{all}", "x".repeat(seen.padding));
    let kind = (CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    if seen.hangs_up {
        return ([kind], all).into_response();
    }
    let (mut out, body) = tokio::io::duplex(1024 * 1024);
    tokio::spawn(async move {
        let _ = out.write_all(all.as_bytes()).await;
        loop {
            pretend_it_takes(Duration::from_secs(1)).await;
            if out.write_all(b": here\n\n").await.is_err() {
                return;
            }
        }
    });
    let body = axum::body::Body::from_stream(Chunks(body));
    ([kind], body).into_response()
}

struct Chunks(tokio::io::DuplexStream);

impl futures_core::Stream for Chunks {
    type Item = std::io::Result<Vec<u8>>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use tokio::io::AsyncRead;
        let mut space = [0; 4096];
        let mut read = tokio::io::ReadBuf::new(&mut space);
        std::pin::Pin::new(&mut self.0)
            .poll_read(context, &mut read)
            .map(|done| match done {
                Ok(()) if read.filled().is_empty() => None,
                Ok(()) => Some(Ok(read.filled().to_vec())),
                Err(error) => Some(Err(error)),
            })
    }
}

async fn work(State(seen): State<Arc<Seen>>) -> Json<bool> {
    seen.work.fetch_add(1, Ordering::Relaxed);
    pretend_it_takes(Duration::from_secs(1)).await;
    Json(true)
}

async fn pinned(State(seen): State<Arc<Seen>>) -> StatusCode {
    seen.work.fetch_add(1, Ordering::Relaxed);
    StatusCode::NO_CONTENT
}

async fn wants_nothing(State(seen): State<Arc<Seen>>) -> Json<Offered> {
    seen.work.fetch_add(1, Ordering::Relaxed);
    Json(Offered { wants: vec![] })
}

async fn updates(Json(asked): Json<UpdateDevices>) -> Json<BTreeMap<DeviceId, AskedUpdate>> {
    let starts = AskedUpdate {
        now: true,
        ..AskedUpdate::default()
    };
    let devices = asked.devices.into_iter();
    Json(devices.map(|id| (id, starts.clone())).collect())
}

async fn unknown(State(seen): State<Arc<Seen>>, method: Method, asked: Uri) -> Response {
    let asked = format!("{method} {}", asked.path());
    seen.unknown.lock().unwrap().push(asked);
    let problem = Problem {
        error: "there's no such request".into(),
        code: Some(ErrorCode::UnknownRequest),
        moved: None,
    };
    (StatusCode::NOT_FOUND, Json(problem)).into_response()
}

impl Gateway {
    async fn open(hangs_up: bool) -> Self {
        Self::with(Seen {
            hangs_up,
            ..Seen::default()
        })
        .await
    }

    async fn with(seen: Seen) -> Self {
        let seen = Arc::new(seen);
        let challenge = || async {
            Json(Challenge {
                challenge: Bytes(vec![1]),
            })
        };
        let token = || async {
            Json(Token {
                token: Hidden("in".into()),
                expires_in_ms: 600_000,
                receipt: None,
            })
        };
        let app = Router::new()
            .route("/v2/challenges", post(challenge))
            .route("/v2/tokens", post(token))
            .route("/v2/news", get(news))
            .route("/work", post(work).get(work))
            .route("/v2/threads/{thread}/pinned", put(pinned))
            .route("/v1/index", get(async || Json(Index::default())))
            .route("/v1/builds", post(wants_nothing))
            .route("/v1/updates", post(updates))
            .fallback(unknown)
            .with_state(seen.clone());
        let certificate = GatewayCertificate::generate().unwrap();
        let mut tls = certificate.server_config().unwrap();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let encrypted = encrypt(listener, TlsAcceptor::from(Arc::new(tls)), None).unwrap();
        let address = encrypted.address.to_string();
        tokio::spawn(async move { axum::serve(encrypted, app).await });
        Self {
            seen,
            certificate,
            address,
        }
    }

    fn paired(&self, addresses: &[&str]) -> (Paired, DeviceKey) {
        let key = DeviceKey::generate();
        let paired = Paired {
            device: DeviceId::made_at(1),
            gateway: DeviceId::made_at(2),
            gateway_key: key.public(),
            gateway_name: "atlas".into(),
            addresses: addresses.iter().map(ToString::to_string).collect(),
            certificate: Bytes(self.certificate.fingerprint().to_vec()),
        };
        (paired, key)
    }

    fn client(&self, addresses: &[&str]) -> Client {
        let (paired, key) = self.paired(addresses);
        Client::new(paired, key).unwrap()
    }

    fn link(&self, addresses: &[&str]) -> Link {
        let (paired, key) = self.paired(addresses);
        Link::new(paired, key, tokio::runtime::Handle::current()).unwrap()
    }
}

const SLOW: f64 = 30_000.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Network {
    Fine,
    NoAnswers,
    Slow,
    StallsWhatsOpen(u32),
}

struct Between {
    address: String,
    network: watch::Sender<Network>,
}

async fn pass_on(mut socket: TcpStream, to: String, number: u32, net: watch::Receiver<Network>) {
    let Ok(mut gateway) = TcpStream::connect(to).await else {
        return;
    };
    for end in [&socket, &gateway] {
        end.set_nodelay(true).unwrap();
    }
    let (mut up, mut down) = ([0; 4096], [0; 4096]);
    let stalled = |net: &watch::Receiver<Network>| match *net.borrow() {
        Network::StallsWhatsOpen(before) => number < before,
        _ => false,
    };
    loop {
        tokio::select! {
            read = socket.read(&mut up) => match read {
                Ok(read) if read > 0 && stalled(&net) => {}
                Ok(read) if read > 0 => drop(gateway.write_all(&up[..read]).await),
                _ => return,
            },
            read = gateway.read(&mut down) => match read {
                Ok(read) if read > 0 && (stalled(&net) || *net.borrow() == Network::NoAnswers) => {}
                Ok(read) if read > 0 => {
                    if *net.borrow() == Network::Slow {
                        pretend_it_takes(Duration::from_secs_f64(read as f64 / SLOW)).await;
                    }
                    drop(socket.write_all(&down[..read]).await);
                }
                _ => return,
            },
        }
    }
}

impl Between {
    async fn open(to: &Gateway) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (network, net) = watch::channel(Network::Fine);
        let to = to.address.clone();
        tokio::spawn(async move {
            let mut number = 0;
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                tokio::spawn(pass_on(socket, to.clone(), number, net.clone()));
                number += 1;
            }
        });
        Self { address, network }
    }
}

async fn silent() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    (listener, address)
}

async fn index(following: &mut Following<Told>) {
    loop {
        match following.news.recv().await {
            Some(Told::News(News::All { .. })) => return,
            Some(Told::News(_)) => {}
            Some(Told::Offline(why)) => panic!("it said it was offline: {why}"),
            _ => panic!("it stopped"),
        }
    }
}

#[tokio::test]
async fn addresses_where_nothing_answers_cost_little() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let ((_one, one), (_two, two)) = (silent().await, silent().await);
        let client = gateway.client(&[&one, &two, &gateway.address]);
        let started = Instant::now();
        assert!(client.post::<bool>("/work", &()).await.unwrap());
        let took = started.elapsed();
        assert!(took < Duration::from_secs(4), "{took:?}");
        assert_eq!(client.addresses()[0], gateway.address);
    })
    .await;
}

#[tokio::test]
async fn work_whose_answer_is_lost_isnt_done_twice() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let client = gateway.client(&[&between.address, &gateway.address]);
        client.post::<bool>("/work", &()).await.unwrap();

        between.network.send_replace(Network::NoAnswers);
        let lost = client.post::<bool>("/work", &()).await.unwrap_err();
        assert!(matches!(lost, ClientError::Lost), "{lost}");
        assert_eq!(gateway.seen.work.load(Ordering::Relaxed), 2);

        client.post::<bool>("/work", &()).await.unwrap();
        assert_eq!(client.addresses()[0], gateway.address, "it moved on");
    })
    .await;
}

#[tokio::test]
async fn a_change_whose_answer_is_lost_goes_again_another_way() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let client = gateway.client(&[&between.address, &gateway.address]);
        let (thread, pinned) = (ThreadId::made_at(1), true);
        let pin = PinThread { thread, pinned };
        client.ask(pin).await.unwrap();

        between.network.send_replace(Network::NoAnswers);
        client.ask(pin).await.unwrap();
        assert_eq!(gateway.seen.work.load(Ordering::Relaxed), 3);
    })
    .await;
}

#[tokio::test]
async fn a_hint_finds_a_new_connection_at_once_and_nobody_is_bothered() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let link = gateway.link(&[&between.address]);
        let mut following = link.follow();
        timeout(Duration::from_secs(5), index(&mut following))
            .await
            .unwrap();
        assert_eq!(*gateway.seen.versions.lock().unwrap(), [Version::HTTP_2]);

        link.look_again();
        sleep(Duration::from_secs(1)).await;
        let asked = gateway.seen.news.load(Ordering::Relaxed);
        assert_eq!(asked, 1, "a connection that works is kept");

        between.network.send_replace(Network::StallsWhatsOpen(1));
        sleep(Duration::from_millis(200)).await;
        link.look_again();
        timeout(Duration::from_secs(5), index(&mut following))
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_gateway_that_moved_is_found_at_the_address_someone_types() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let other = Gateway::open(false).await;
        let (_old, old) = silent().await;
        let link = gateway.link(&[&old]);
        let mut following = link.follow();

        let wrong = link.find_at(other.address.clone()).await.unwrap_err();
        assert!(matches!(wrong, ClientError::WrongGateway { .. }), "{wrong}");
        let nobody = link.find_at("127.0.0.1:1".into()).await.unwrap_err();
        assert!(
            matches!(nobody, ClientError::Unreachable { .. }),
            "{nobody}"
        );
        let nonsense = link.find_at("not an address".into()).await.unwrap_err();
        assert!(
            matches!(nonsense, ClientError::Unreachable { .. }),
            "{nonsense}"
        );
        assert_eq!(link.addresses(), std::slice::from_ref(&old));

        let typed = format!(" https://{}/ ", gateway.address);
        link.find_at(typed).await.unwrap();
        assert_eq!(link.addresses(), [gateway.address.clone(), old]);
        let back = async {
            loop {
                match following.news.recv().await {
                    Some(Told::News(News::All { .. })) => return,
                    Some(_) => {}
                    None => panic!("it stopped"),
                }
            }
        };
        timeout(Duration::from_secs(5), back).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_dead_connection_is_noticed_without_a_hint() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let link = gateway.link(&[&between.address]);
        let mut following = link.follow();
        index(&mut following).await;
        between.network.send_replace(Network::StallsWhatsOpen(1));
        timeout(Duration::from_secs(30), index(&mut following))
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_gateway_that_hangs_up_is_asked_less_and_less() {
    quickly(async {
        let gateway = Gateway::open(true).await;
        let link = gateway.link(&[&gateway.address]);
        let _following = link.follow();
        sleep(Duration::from_secs(10)).await;
        let asked = gateway.seen.news.load(Ordering::Relaxed);
        assert!((2..=20).contains(&asked), "{asked} times in 10 seconds");
    })
    .await;
}

#[tokio::test]
async fn a_slow_connection_isnt_taken_for_a_dead_one() {
    quickly(async {
        let gateway = Gateway::with(Seen {
            padding: 900_000,
            ..Seen::default()
        })
        .await;
        let between = Between::open(&gateway).await;
        between.network.send_replace(Network::Slow);
        let link = gateway.link(&[&between.address]);
        let mut following = link.follow();
        timeout(Duration::from_secs(100), index(&mut following))
            .await
            .unwrap();
        assert_eq!(gateway.seen.news.load(Ordering::Relaxed), 1);
    })
    .await;
}

#[tokio::test]
async fn an_older_gateway_is_shown_until_its_updated_and_then_tells_its_news() {
    quickly(async {
        let gateway = Gateway::with(Seen {
            is_older: AtomicBool::new(true),
            ..Seen::default()
        })
        .await;
        let mut following = gateway.link(&[&gateway.address]).follow();
        for _ in 0..3 {
            index(&mut following).await;
        }
        assert_eq!(gateway.seen.news.load(Ordering::Relaxed), 0);
        gateway.seen.is_older.store(false, Ordering::Relaxed);
        while gateway.seen.news.load(Ordering::Relaxed) == 0 {
            index(&mut following).await;
        }
    })
    .await;
}

#[tokio::test]
async fn an_older_gateway_is_named_when_a_setting_changes_and_can_still_be_updated() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let link = gateway.link(&[&gateway.address]);
        let folder = meh_testing::Folder::new();
        let answers = Answers::open(folder.join("answers.json"), 1);
        let (mut board, mut happened) = Board::new(Outbox::open(folder.join("outbox")), answers);
        board.connects(link.clone());
        let mut index = Index::default();
        let atlas = link.paired().gateway;
        let key = DeviceKey::generate().public();
        let device = Device::new("atlas".into(), DeviceKind::Computer, key);
        index.state.devices.insert(atlas, device);
        let index = Box::new(index);
        board.hears(News::All { index });

        let off = || Change::AutomaticUpdates { on: false };
        board.change(off());
        assert!(board.index.state.no_updates, "it shows at once");
        let said = board.happened(happened.recv().await.unwrap());
        let [Notice::SettingsAreBack, Notice::Problem(problem)] = &said[..] else {
            panic!("{said:?}");
        };
        assert_eq!(problem.why, "atlas needs a newer mehd for this");
        assert!(!board.index.state.no_updates);

        board.change_by_itself(off());
        assert!(!board.index.state.no_updates, "nobody asked for that");
        sleep(Duration::from_secs(5)).await;
        assert!(happened.try_recv().is_err());
        let unknown = || gateway.seen.unknown.lock().unwrap().clone();
        assert_eq!(unknown(), ["POST /v2/settings"], "it isn't asked again");

        let offer = OfferBuilds {
            builds: vec![],
            asked_for: None,
        };
        link.ask(offer).await.unwrap();
        let asked = link
            .ask(UpdateDevices {
                devices: vec![atlas],
            })
            .await
            .unwrap();
        assert!(asked[&atlas].now);
        let before = ["POST /v2/settings", "POST /v2/builds"];
        assert_eq!(unknown(), before);
    })
    .await;
}
