#![expect(
    clippy::disallowed_methods,
    reason = "it checks the requests themselves"
)]

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{
        HeaderValue, Method, StatusCode, Uri, Version,
        header::{CONTENT_LENGTH, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use meh_client::{
    client_state::{ClientState, Notice, Stores},
    file_download::{To, Went},
    files::Linked,
    link::{Following, Link, Told},
    local::LocalStore,
    reconnect,
    thread_cache::{Mark, Now, ThreadCache, Which},
};
use meh_link::{
    api::{
        AskedUpdate, ErrorCode, Hidden, Index, News, Problem,
        files::{ABOUT, About, UNKNOWN_KIND},
        members::{Challenge, Token},
        settings::Change,
        threads::PinThread,
        updates::{OfferBuilds, Offered, UpdateDevices},
    },
    client::{Client, ClientError, Paired},
    icons::sum_of,
    keys::DeviceKey,
    listen::encrypt,
    pairing::{Bytes, DeviceKind},
    shared::Device,
    tls::GatewayCertificate,
};
use meh_proto::id::{BlobId, DeviceId, ThreadId};
use meh_testing::{pretend_it_takes, quickly};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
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

#[path = "bad_internet/spaces.rs"]
mod spaces;

#[derive(Default)]
struct Seen {
    news: AtomicU32,
    work: AtomicU32,
    unknown: Mutex<Vec<String>>,
    versions: Mutex<Vec<Version>>,
    hangs_up: bool,
    padding: usize,
    file: Mutex<Sent>,
    space: Mutex<spaces::Kept>,
}

#[derive(Default)]
struct Sent {
    bytes: Vec<u8>,
    mark: String,
    at_a_time: usize,
    asked: Vec<(u64, String)>,
    then: Option<(Vec<u8>, String)>,
    is_off_after: Option<usize>,
}

struct Gateway {
    seen: Arc<Seen>,
    certificate: GatewayCertificate,
    address: String,
}

fn event(news: &News) -> String {
    format!("data: {}\n\n", serde_json::to_string(news).unwrap())
}

async fn news(State(seen): State<Arc<Seen>>, version: Version) -> Response {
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

async fn cut_short() -> Response {
    let (mut out, body) = tokio::io::duplex(64);
    out.write_all(b"{").await.unwrap();
    let length = [(CONTENT_LENGTH, HeaderValue::from_static("1000"))];
    let body = axum::body::Body::from_stream(Chunks(body));
    (length, body).into_response()
}

async fn file(State(seen): State<Arc<Seen>>, Query(asked): Query<Value>) -> Response {
    let mut file = seen.file.lock().unwrap();
    let from: u64 = asked["from"].as_str().unwrap().parse().unwrap();
    let mark = asked["mark"].as_str().unwrap_or_default().to_owned();
    file.asked.push((from, mark.clone()));
    let is_off = file
        .is_off_after
        .is_some_and(|most| file.asked.len() > most);
    if is_off {
        let problem = Problem {
            error: "gpu-01 is offline".into(),
            code: Some(ErrorCode::Offline),
            moved: None,
            blocked_by: vec![],
        };
        return (StatusCode::SERVICE_UNAVAILABLE, Json(problem)).into_response();
    }
    let size = file.bytes.len() as u64;
    let from = if mark == file.mark { from } else { 0 };
    let about = About {
        name: "app.bin".into(),
        mime: UNKNOWN_KIND.into(),
        size,
        mark: file.mark.clone(),
        from,
        len: None,
        is_original: false,
    };
    let rest = &file.bytes[from as usize..];
    let some = rest[..rest.len().min(file.at_a_time)].to_vec();
    if let Some((bytes, mark)) = file.then.take() {
        (file.bytes, file.mark) = (bytes, mark);
    }
    ([(ABOUT, about.in_a_header())], some).into_response()
}

async fn gone() -> Response {
    let problem = Problem {
        error: "it's cleared".into(),
        code: Some(ErrorCode::Gone),
        moved: None,
        blocked_by: vec![],
    };
    (StatusCode::GONE, Json(problem)).into_response()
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
        blocked_by: vec![],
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
            .route("/v2/index", get(cut_short))
            .route("/v2/news", get(news))
            .route("/work", post(work))
            .route("/v2/threads/{thread}/pinned", put(pinned))
            .route("/v2/threads/{thread}/file", get(file))
            .route("/v2/threads/{thread}/blobs/{blob}", get(file))
            .route("/v2/threads/{thread}/blobs/{blob}/{version}", get(gone))
            .merge(spaces::routes())
            .route("/v2/builds", post(wants_nothing))
            .route("/v2/updates", post(updates))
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
    SlowSince(u32),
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
        Network::StallsWhatsOpen(before) | Network::SlowSince(before) => number < before,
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
                    let is_slow = matches!(*net.borrow(), Network::Slow | Network::SlowSince(_));
                    if is_slow {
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

async fn on_the_first_of_two_ways(gateway: &Gateway) -> (Client, Between, Between) {
    let first = Between::open(gateway).await;
    let other = Between::open(gateway).await;
    other.network.send_replace(Network::NoAnswers);
    let client = gateway.client(&[&first.address, &other.address]);
    client.post::<bool>("/work", &()).await.unwrap();
    assert_eq!(client.addresses()[0], first.address);
    other.network.send_replace(Network::Fine);
    (client, first, other)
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
            Some(Told::Reached | Told::News(_)) => {}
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
        let (client, between, other) = on_the_first_of_two_ways(&gateway).await;

        between.network.send_replace(Network::NoAnswers);
        let lost = client.post::<bool>("/work", &()).await.unwrap_err();
        assert!(matches!(lost, ClientError::Lost), "{lost}");
        assert_eq!(gateway.seen.work.load(Ordering::Relaxed), 2);

        client.post::<bool>("/work", &()).await.unwrap();
        assert_eq!(client.addresses()[0], other.address, "it moved on");
    })
    .await;
}

#[tokio::test]
async fn a_change_whose_answer_is_lost_goes_again_another_way() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let (client, between, _other) = on_the_first_of_two_ways(&gateway).await;
        let (thread, pinned) = (ThreadId::made_at(1), true);
        let pin = PinThread { thread, pinned };
        client.ask(pin).await.unwrap();

        between.network.send_replace(Network::NoAnswers);
        client.ask(pin).await.unwrap();
        assert_eq!(gateway.seen.work.load(Ordering::Relaxed), 4);
    })
    .await;
}

#[tokio::test]
async fn what_someone_does_isnt_done_twice_behind_their_back() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let between = Between::open(&gateway).await;
        let client = gateway.client(&[&between.address, &gateway.address]);
        let (thread, pinned) = (ThreadId::made_at(1), true);
        let pin = PinThread { thread, pinned };
        client.ask_once(pin).await.unwrap();

        between.network.send_replace(Network::NoAnswers);
        let lost = client.ask_once(pin).await.unwrap_err();
        assert!(matches!(lost, ClientError::Lost), "{lost}");
        assert_eq!(gateway.seen.work.load(Ordering::Relaxed), 2);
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
async fn an_app_whose_gateway_answers_halfway_doesnt_pair_with_it_again() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let link = gateway.link(&["127.0.0.1:1"]);
        let pairing = async { panic!("it used the code") };
        let addresses = vec![gateway.address.clone()];
        let key = DeviceKey::generate();
        let why = reconnect::connect(Some(&link), addresses, &key, pairing).await;
        let why = why.unwrap_err();
        assert!(why.contains("lost"), "{why}");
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
async fn its_back_before_the_list_has_come() {
    quickly(async {
        let gateway = Gateway::with(Seen {
            padding: 600_000,
            ..Seen::default()
        })
        .await;
        let between = Between::open(&gateway).await;
        let link = gateway.link(&[&between.address]);
        let mut following = link.follow();
        index(&mut following).await;

        between.network.send_replace(Network::SlowSince(1));
        link.look_again();
        let told = following.news.recv().await;
        assert!(matches!(told, Some(Told::Reached)), "{told:?}");
        let reached = Instant::now();
        index(&mut following).await;
        let took = reached.elapsed();
        assert!(took > Duration::from_secs(15), "{took:?}");
    })
    .await;
}

#[tokio::test]
async fn an_older_gateway_is_named_when_a_setting_changes_and_can_still_be_updated() {
    quickly(async {
        let gateway = Gateway::open(false).await;
        let link = gateway.link(&[&gateway.address]);
        let folder = meh_testing::TestDir::new();
        let (mut board, mut happened) = ClientState::new(Stores::open(&folder).unwrap());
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
            set: None,
        };
        link.tell(offer).await.unwrap();
        let asked = link
            .tell(UpdateDevices {
                devices: vec![atlas],
            })
            .await
            .unwrap();
        assert!(asked[&atlas].now);
        assert_eq!(unknown(), ["POST /v2/settings"]);
    })
    .await;
}

async fn sends(at_a_time: usize) -> (Gateway, Linked) {
    let bytes = (0..1_000_000).map(|at| (at % 251) as u8).collect();
    let seen = Seen::default();
    *seen.file.lock().unwrap() = Sent {
        bytes,
        mark: "first".into(),
        at_a_time,
        ..Sent::default()
    };
    let linked = Linked {
        thread: ThreadId::made_at(1),
        path: "/tmp/app.bin".into(),
    };
    (Gateway::with(seen).await, linked)
}

async fn ends(mut saving: Following<Went>) -> Result<std::path::PathBuf, ClientError> {
    let mut had = 0;
    loop {
        match saving.news.recv().await.expect("it says how it ended") {
            Went::Got { bytes, of } => {
                assert!(bytes <= of);
                had = had.max(bytes);
            }
            Went::Saved(path) => {
                assert_eq!(had, 1_000_000, "it said it had all of it");
                return Ok(path);
            }
            Went::Failed(error) => return Err(error),
        }
    }
}

fn all_in(folder: &Path) -> Vec<String> {
    let all = std::fs::read_dir(folder).unwrap();
    let mut all: Vec<_> = all
        .map(|its| its.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[tokio::test]
async fn a_file_thats_cut_off_goes_on_where_it_stopped() {
    quickly(async {
        let folder = meh_testing::TestDir::new();
        let (gateway, linked) = sends(400_000).await;
        let link = gateway.link(&[&gateway.address]);
        let to = folder.join("mine.bin");
        std::fs::write(&to, "what was there").unwrap();
        let saved = ends(link.save(linked.clone(), To::File(to.clone()))).await;
        assert_eq!(saved.unwrap(), to);
        let asked = std::mem::take(&mut gateway.seen.file.lock().unwrap().asked);
        let first = || "first".to_owned();
        let went_on = [(0, String::new()), (400_000, first()), (800_000, first())];
        assert_eq!(asked, went_on);
        let bytes = gateway.seen.file.lock().unwrap().bytes.clone();
        assert!(std::fs::read(&to).unwrap() == bytes);

        for name in ["app.bin", "app (1).bin"] {
            let to = To::Folder(folder.join("downloads"));
            let saved = ends(link.save(linked.clone(), to)).await;
            assert_eq!(saved.unwrap(), folder.join("downloads").join(name));
        }
        assert_eq!(
            all_in(&folder),
            ["downloads", "mine.bin"],
            "no part is left"
        );
    })
    .await;
}

#[tokio::test]
async fn a_file_that_changed_meanwhile_is_never_two_halves() {
    quickly(async {
        let folder = meh_testing::TestDir::new();
        let (gateway, linked) = sends(600_000).await;
        let link = gateway.link(&[&gateway.address]);
        let anew = vec![7; 1_000_000];
        gateway.seen.file.lock().unwrap().then = Some((anew.clone(), "second".into()));
        let saving = link.save(linked, To::Folder(folder.to_path_buf()));
        let saved = ends(saving).await.unwrap();
        assert!(std::fs::read(saved).unwrap() == anew);
    })
    .await;
}

#[tokio::test]
async fn a_file_that_cant_come_or_isnt_wanted_leaves_nothing() {
    quickly(async {
        let folder = meh_testing::TestDir::new();
        let (gateway, linked) = sends(400_000).await;
        let link = gateway.link(&[&gateway.address]);
        let to = || To::Folder(folder.to_path_buf());
        let mut saving = link.save(linked.clone(), to());
        let news = saving.news.recv().await;
        assert!(matches!(news, Some(Went::Got { .. })), "{news:?}");
        assert_eq!(all_in(&folder).len(), 1, "a part of it is here");
        drop(saving);
        meh_testing::until(async || all_in(&folder), Vec::is_empty).await;

        gateway.seen.file.lock().unwrap().is_off_after = Some(0);
        let why = ends(link.save(linked, to())).await.unwrap_err();
        assert_eq!(why.to_string(), "gpu-01 is offline");
        assert!(all_in(&folder).is_empty());
    })
    .await;
}

async fn sends_a_picture() -> (Gateway, Which) {
    let (gateway, linked) = sends(400_000).await;
    let mark = {
        let mut file = gateway.seen.file.lock().unwrap();
        file.mark = sum_of(&file.bytes);
        file.mark.clone()
    };
    let which = Which {
        thread: linked.thread,
        blob: BlobId::made_at(1),
        mark: Mark::read(&mark),
        is_light: false,
    };
    (gateway, which)
}

#[tokio::test]
async fn a_picture_two_places_want_comes_once_and_goes_on_where_it_stopped() {
    quickly(async {
        let (gateway, which) = sends_a_picture().await;
        let link = gateway.link(&[&gateway.address]);
        let copies = ThreadCache::on(&LocalStore::memory());
        let both = tokio::join!(
            copies.hold(&link, which).whole(),
            copies.hold(&link, which).whole()
        );
        let (bytes, mark) = {
            let file = gateway.seen.file.lock().unwrap();
            (file.bytes.clone(), file.mark.clone())
        };
        assert!(both.0.unwrap().bytes == bytes);
        assert!(both.1.unwrap().bytes == bytes);
        let went_on = [(0, String::new()), (400_000, mark.clone()), (800_000, mark)];
        assert_eq!(gateway.seen.file.lock().unwrap().asked, went_on);
        let again = copies.hold(&link, which).whole().await.unwrap();
        assert!(again.bytes == bytes);
        let asked = gateway.seen.file.lock().unwrap().asked.len();
        assert_eq!(asked, 3, "it's kept");
    })
    .await;
}

#[tokio::test]
async fn whats_here_isnt_cleared_when_only_its_preview_is_gone() {
    quickly(async {
        let (gateway, which) = sends_a_picture().await;
        let link = gateway.link(&[&gateway.address]);
        let copies = ThreadCache::on(&LocalStore::memory());
        let refused = async || match copies.preview(&link, which).await {
            Err(ClientError::Refused { code, .. }) => code,
            its => panic!("{:?}", its.map(|its| its.mime)),
        };
        assert_eq!(refused().await, ErrorCode::Gone);
        copies.whole(&link, which).await.unwrap();
        assert_eq!(refused().await, ErrorCode::NoPreview);
    })
    .await;
}

#[tokio::test]
async fn a_picture_you_left_goes_on_when_youre_back() {
    quickly(async {
        let (gateway, which) = sends_a_picture().await;
        gateway.seen.file.lock().unwrap().is_off_after = Some(1);
        let link = gateway.link(&[&gateway.address]);
        let copies = ThreadCache::on(&LocalStore::memory());
        let mut held = copies.hold(&link, which);
        let has_some = |now: &Now| matches!(now, Now::Comes { bytes: 400_000, .. });
        drop(held.now.wait_for(has_some).await.unwrap());
        meh_testing::until(
            async || gateway.seen.file.lock().unwrap().asked.len(),
            |asked| *asked > 1,
        )
        .await;
        drop(held);

        let mark = {
            let mut file = gateway.seen.file.lock().unwrap();
            file.is_off_after = None;
            file.asked.clear();
            file.mark.clone()
        };
        let whole = copies.hold(&link, which).whole().await.unwrap();
        let file = gateway.seen.file.lock().unwrap();
        assert!(whole.bytes == file.bytes);
        assert_eq!(file.asked, [(400_000, mark.clone()), (800_000, mark)]);
    })
    .await;
}

#[tokio::test]
async fn a_picture_thats_not_the_one_in_the_message_is_never_shown() {
    quickly(async {
        let (gateway, which) = sends_a_picture().await;
        let right = {
            let mut file = gateway.seen.file.lock().unwrap();
            let wrong = vec![7; 1_000_000];
            let mark = sum_of(&wrong);
            let right = std::mem::replace(&mut file.bytes, wrong);
            (right, std::mem::replace(&mut file.mark, mark))
        };
        let link = gateway.link(&[&gateway.address]);
        let copies = ThreadCache::on(&LocalStore::memory());
        let why = copies.hold(&link, which).whole().await.unwrap_err();
        assert!(matches!(why, ClientError::Unreadable(_)), "{why:?}");
        {
            let mut file = gateway.seen.file.lock().unwrap();
            (file.bytes, file.mark) = right.clone();
        }
        let whole = copies.holds_again(&link, which).whole().await.unwrap();
        assert!(whole.bytes == right.0);
    })
    .await;
}
