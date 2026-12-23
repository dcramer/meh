mod passing;

use crate::brings::{BringError, Brings};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::{
        HeaderMap, StatusCode,
        header::{ACCEPT_ENCODING, CONTENT_ENCODING, HOST},
    },
    response::{IntoResponse, Response},
    routing::get,
};
use meh_link::{
    client,
    listen::{Encrypted, addresses, encrypt, for_others},
    pairing::Code,
    release::Version,
    squeeze::ENCODING,
    tls::GatewayCertificate,
};
use serde::Deserialize;
use std::{
    io,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::{net::TcpListener, task::JoinSet};
use tokio_rustls::TlsAcceptor;

const SCRIPT: &str = concat!(
    include_str!("path.sh"),
    include_str!("installer/bar.sh"),
    include_str!("installer.sh")
);
const SIZE: &str = "mehd-size";
const PORT: u16 = 7432;

#[derive(Debug, thiserror::Error)]
pub enum InstallerError {
    #[error("this app came without mehd, so other devices can't get it from here")]
    Empty,
    #[error("other devices can't get mehd from this app: {0}")]
    Listen(#[from] io::Error),
}

pub struct Installer {
    from: Vec<SocketAddr>,
    offer: Arc<Offer>,
    _serving: JoinSet<()>,
}

struct Offer {
    pin: String,
    brings: Brings,
    gateway: Mutex<Vec<String>>,
}

impl Installer {
    pub async fn open(brings: Brings) -> Result<Self, InstallerError> {
        Self::open_at(PORT, brings).await
    }

    async fn open_at(port: u16, brings: Brings) -> Result<Self, InstallerError> {
        if brings.is_empty() {
            return Err(InstallerError::Empty);
        }
        let certificate = GatewayCertificate::generate()?;
        let pin = certificate.pin()?;
        let mut tls = certificate.server_config().map_err(io::Error::other)?;
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        let tls = TlsAcceptor::from(Arc::new(tls));
        let listeners = match listen(port).await {
            Err(_) => listen(0).await?,
            open => open?,
        };
        let offer = Arc::new(Offer {
            pin,
            brings,
            gateway: Mutex::default(),
        });
        let (mut from, mut serving) = (vec![], JoinSet::new());
        for listener in listeners {
            let encrypted: Encrypted = encrypt(listener, tls.clone(), None)?;
            from.push(encrypted.address);
            let router = Router::new()
                .route("/join/{code}", get(join_script))
                .route("/gateway/{code}", get(gateway_script))
                .route("/{file}", get(program))
                .with_state(offer.clone());
            serving.spawn(async move {
                let _ = axum::serve(encrypted, router).await;
            });
        }
        Ok(Self {
            from,
            offer,
            _serving: serving,
        })
    }

    pub fn gateway_command(&self, code: &Code) -> String {
        command(&self.from, &self.offer.pin, "gateway", code.reveal())
    }

    pub fn join_command(&self, addresses: &[String], code: &str) -> String {
        let gateway = self.offer.gateway.lock();
        *gateway.unwrap_or_else(PoisonError::into_inner) = addresses.to_vec();
        command(&self.from, &self.offer.pin, "join", code)
    }
}

fn command(from: &[SocketAddr], pin: &str, setup: &str, code: &str) -> String {
    let (patience, link) = match from {
        [only] => (String::new(), format!("https://{only}/{setup}/{code}")),
        several => {
            let hosts: Vec<_> = several.iter().map(|at| at.ip().to_string()).collect();
            let port = several.first().map_or(PORT, SocketAddr::port);
            let hosts = hosts.join(",");
            (
                "--connect-timeout 5 ".into(),
                format!("'https://{{{hosts}}}:{port}/{setup}/{code}'"),
            )
        }
    };
    format!("curl -fsSk {patience}--pinnedpubkey {pin} {link} | sh")
}

async fn listen(port: u16) -> io::Result<Vec<TcpListener>> {
    let mut listeners: Vec<TcpListener> = vec![];
    for mut at in for_others(&addresses(&[], port)) {
        if let Some(first) = listeners.first() {
            at.set_port(first.local_addr()?.port());
        }
        listeners.push(TcpListener::bind(at).await?);
    }
    Ok(listeners)
}

async fn join_script(
    State(offer): State<Arc<Offer>>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Response {
    let gateway = offer.gateway.lock();
    let gateway = gateway.unwrap_or_else(PoisonError::into_inner).clone();
    if gateway.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    script(&offer, &headers, &code, |code| {
        format!("join '{}'", client::invitation(&gateway, code))
    })
}

async fn gateway_script(
    State(offer): State<Arc<Offer>>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> Response {
    script(&offer, &headers, &code, |code| {
        format!("gateway --code {code}")
    })
}

fn script(
    offer: &Offer,
    headers: &HeaderMap,
    code: &str,
    setup: impl FnOnce(&str) -> String,
) -> Response {
    let host = headers.get(HOST).and_then(|host| host.to_str().ok());
    let from = host.and_then(|host| host.parse::<SocketAddr>().ok());
    let (Some(from), Ok(code)) = (from, code.parse::<Code>()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (pin, setup) = (&offer.pin, setup(code.reveal()));
    format!("FROM='https://{from}'\nPIN='{pin}'\nset -- {setup}\n{SCRIPT}").into_response()
}

#[derive(Deserialize)]
struct Has {
    #[serde(default)]
    has: String,
}

async fn program(
    State(offer): State<Arc<Offer>>,
    Path(file): Path<String>,
    Query(Has { has }): Query<Has>,
    headers: HeaderMap,
) -> Response {
    let found = match offer.brings.find(&file).await {
        Ok(Some(found)) => found,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            couldnt_give(&file, &error);
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let build = &found.carried.build;
    let has = has.parse::<Version>().ok();
    if has.is_some() && has >= build.version() {
        return StatusCode::NO_CONTENT.into_response();
    }
    let size = [(SIZE, build.size.to_string())];
    match understands(&headers, ENCODING) {
        true => {
            let encoding = [(CONTENT_ENCODING, ENCODING)];
            (size, encoding, passing::body(found, true)).into_response()
        }
        false => (size, passing::body(found, false)).into_response(),
    }
}

fn understands(headers: &HeaderMap, encoding: &str) -> bool {
    let said = headers.get(ACCEPT_ENCODING);
    let said = said.and_then(|said| said.to_str().ok()).unwrap_or_default();
    said.split(',').any(|one| one.trim() == encoding)
}

fn couldnt_give(file: &str, error: &BringError) {
    tracing::warn!("exception.message" = %error, file, "couldn't get a joining device its mehd");
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{carried::Carried, prefs::Folder};
    use meh_client::link::{BoxFuture, Fake, Link, Since, Told};
    use meh_link::{
        api::{
            Frame, ThreadNews,
            endpoint::{Endpoint as _, File},
            screen::FollowScreen,
            terminals::TerminalNews,
            threads::SearchThreads,
            updates::{GetBuildPart, GetBuildsToJoin},
        },
        build::{Build, PART, sum_of},
        client::{ClientError, Paired},
        keys::DeviceKey,
        pairing::Bytes,
        search::Results,
    };
    use meh_proto::{
        id::{DeviceId, ThreadId},
        system::System,
    };
    use serde_json::{Value, json};
    use std::{path::PathBuf, process::Output};
    use tokio::sync::{Semaphore, mpsc::UnboundedReceiver};

    const HELD_BY_CURL: u64 = 4096;

    type Said<T> = Result<T, ClientError>;

    struct Gateway {
        paired: Paired,
        build: Build,
        sends: Vec<u8>,
        may_send: Arc<Semaphore>,
    }

    impl Fake for Gateway {
        fn paired(&self) -> &Paired {
            &self.paired
        }

        fn ask(&self, name: &'static str, asked: Value) -> BoxFuture<Said<Value>> {
            if name == GetBuildsToJoin::NAME {
                let builds = json!([self.build]);
                return Box::pin(async move { Ok(builds) });
            }
            assert_eq!(name, GetBuildPart::NAME);
            let at = usize::try_from(asked["at"].as_u64().unwrap()).unwrap();
            let part = self.sends[at..].iter().take(PART).copied().collect();
            let may_send = self.may_send.clone();
            Box::pin(async move {
                may_send.acquire().await.unwrap().forget();
                Ok(json!(Bytes(part)))
            })
        }

        fn file(&self, _: &'static str, _: Value) -> BoxFuture<Said<File>> {
            unreachable!()
        }

        fn follow(&self) -> UnboundedReceiver<Told> {
            unreachable!()
        }

        fn follow_thread(&self, _: ThreadId, _: Since) -> UnboundedReceiver<ThreadNews> {
            unreachable!()
        }

        fn frame(&self, _: &FollowScreen) -> Option<Frame> {
            unreachable!()
        }

        fn search(&self, _: &SearchThreads) -> UnboundedReceiver<Said<Results>> {
            unreachable!()
        }

        fn follow_terminal(&self, _: DeviceId, _: &str) -> UnboundedReceiver<TerminalNews> {
            unreachable!()
        }
    }

    struct Place(meh_testing::Folder);

    impl Place {
        fn new() -> Self {
            let place = Self(meh_testing::Folder::new());
            std::fs::create_dir_all(place.0.join("there/.meh")).unwrap();
            place
        }

        fn mehd(&self, at: &str, version: &str) -> PathBuf {
            let at = self.0.join(at);
            let does = format!(
                "#!/bin/sh\n[ \"$1\" != --version ] || {{ echo 'mehd {version}'; exit; }}\necho \"{version} $*\" >> \"$HOME/asked\"\n"
            );
            crate::pretend::program(&at, &does);
            at
        }

        fn carries(&self, version: &str) -> Carried {
            let path = self.mehd("carried", version);
            Carried {
                build: Build {
                    file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
                    version: version.into(),
                    sum: sum_of(&path).unwrap(),
                    size: 7,
                    ..Build::default()
                },
                path,
            }
        }

        fn gateway_sends(&self, changed: impl FnOnce(&mut Vec<u8>)) -> (Brings, Arc<Semaphore>) {
            let mut carried = self.carries("0.1.0-dev.2");
            let mut sends = std::fs::read(&carried.path).unwrap();
            sends.extend_from_slice(b"exit\n");
            let mut number = 7_u32;
            sends.resize_with(PART * 3, || {
                number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b'0' + (number >> 24) as u8 % 64
            });
            std::fs::write(&carried.path, &sends).unwrap();
            carried = carried.as_it_is_now().unwrap();
            std::fs::remove_file(&carried.path).unwrap();
            changed(&mut sends);
            let may_send = Arc::new(Semaphore::new(0));
            let gateway = Gateway {
                paired: Paired {
                    device: DeviceId::made_at(1),
                    gateway: DeviceId::made_at(2),
                    gateway_key: DeviceKey::generate().public(),
                    gateway_name: "atlas".into(),
                    addresses: vec![],
                    certificate: Bytes(vec![]),
                },
                build: carried.build,
                sends,
                may_send: may_send.clone(),
            };
            let link = Link::fake(Arc::new(gateway), tokio::runtime::Handle::current());
            let folder = Folder(self.0.join("app"));
            (Brings::to_join(link, None, vec![], &folder), may_send)
        }

        fn size_of(&self, at: &str) -> u64 {
            let there = self.0.join("there").join(at).metadata();
            there.map_or(0, |there| there.len())
        }

        async fn run(&self, command: String) -> Output {
            let mut there = tokio::process::Command::new("sh");
            there.args(["-c", &command]);
            there.env("HOME", self.0.join("there"));
            meh_testing::answer_of(there.env_remove("MEH_HOME")).await
        }

        fn read(&self, at: &str) -> String {
            std::fs::read_to_string(self.0.join("there").join(at)).unwrap_or_default()
        }
    }

    fn join(installer: &Installer) -> String {
        installer.join_command(&["192.168.1.24:7433".into()], "K7Q4M2")
    }

    fn said(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    #[test]
    fn the_command_is_only_what_curl_needs() {
        let (home, tailnet) = ("192.168.1.24:7432", "100.101.2.3:7432");
        let command = |from: &[&str]| {
            let from: Vec<_> = from.iter().map(|at| at.parse().unwrap()).collect();
            command(&from, "sha256//pin=", "join", "K7Q4M2")
        };
        assert_eq!(
            command(&[home]),
            "curl -fsSk --pinnedpubkey sha256//pin= https://192.168.1.24:7432/join/K7Q4M2 | sh"
        );
        assert_eq!(
            command(&[home, tailnet]),
            "curl -fsSk --connect-timeout 5 --pinnedpubkey sha256//pin= 'https://{192.168.1.24,100.101.2.3}:7432/join/K7Q4M2' | sh"
        );
    }

    #[tokio::test]
    async fn guessing_a_code_says_nothing_about_it() {
        let place = Place::new();
        let brings = Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]);
        let installer = Installer::open_at(0, brings).await.unwrap();
        let shown = join(&installer).replace("| sh", "");
        let ask = async |code: &str| {
            let got = place.run(shown.replace("K7Q4M2", code)).await;
            String::from_utf8(got.stdout).unwrap().replace(code, "")
        };
        let right = ask("K7Q4M2").await;
        assert!(right.contains("set -- join"));
        assert_eq!(ask("ABCDEF").await, right);
        assert_eq!(ask("nope").await, "");
    }

    #[tokio::test]
    async fn a_device_gets_mehd_from_the_app_and_joins() {
        let place = Place::new();
        let brings = Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2+abc")]);
        let installer = Installer::open_at(0, brings).await.unwrap();
        let output = place.run(join(&installer)).await;
        assert!(output.status.success(), "{}", said(&output));
        assert_eq!(
            place.read("asked"),
            "0.1.0-dev.2+abc setup join https://192.168.1.24:7433/#K7Q4M2\n"
        );
        let own = place.0.join("there/.local/bin");
        assert_eq!(
            std::fs::read_link(own.join("meh")).unwrap(),
            PathBuf::from("mehd")
        );
        assert!(!own.join("mehd.new").exists());
    }

    #[tokio::test]
    async fn a_new_gateway_gets_the_code_the_app_made() {
        let place = Place::new();
        let brings = Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]);
        let installer = Installer::open_at(0, brings).await.unwrap();
        let command = installer.gateway_command(&"K7Q4M2".parse().unwrap());
        assert!(crate::setup::is_a_command(&command));
        place.run(command).await;
        assert_eq!(
            place.read("asked"),
            "0.1.0-dev.2 setup gateway --code K7Q4M2\n"
        );
    }

    #[tokio::test]
    async fn only_a_newer_mehd_replaces_one_and_never_one_that_is_set_up() {
        let place = Place::new();
        let own = "there/.local/bin/mehd";
        let brings = Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2+abc")]);
        let installer = Installer::open_at(0, brings).await.unwrap();
        for (has, runs) in [
            ("0.1.0-dev.1+def", "0.1.0-dev.2+abc"),
            ("0.1.0-dev.2+def", "0.1.0-dev.2+def"),
            ("0.1.0-dev.3+def", "0.1.0-dev.3+def"),
        ] {
            place.mehd(own, has);
            place.run(join(&installer)).await;
            let asked = place.read("asked");
            let last = asked.lines().last().unwrap();
            assert!(last.starts_with(&format!("{runs} ")), "{has}: {last}");
        }
        place.mehd(own, "0.1.0-dev.1");
        let worker = "{\n  \"role\": {\n    \"role\": \"worker\"\n  }\n}";
        std::fs::write(place.0.join("there/.meh/meh.json"), worker).unwrap();
        place.run(join(&installer)).await;
        let asked = place.read("asked");
        assert!(asked.lines().last().unwrap().starts_with("0.1.0-dev.1 "));
    }

    #[tokio::test]
    async fn a_kind_the_app_doesnt_have_is_said_plainly() {
        let place = Place::new();
        let mut other = place.carries("0.1.0-dev.2");
        other.build.file = "mehd-plan9-x64".into();
        let installer = Installer::open_at(0, Brings::for_a_gateway(vec![other]))
            .await
            .unwrap();
        let output = place.run(join(&installer)).await;
        assert!(!output.status.success());
        assert!(said(&output).contains("the app doesn't have a mehd for"));
        assert!(!place.0.join("there/.local/bin/mehd").exists());
    }

    #[tokio::test]
    async fn nothing_runs_from_anyone_but_this_app() {
        let place = Place::new();
        let one = Installer::open_at(0, Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]));
        let another =
            Installer::open_at(0, Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]));
        let (one, another) = (one.await.unwrap(), another.await.unwrap());
        let output = place
            .run(join(&one).replace(&one.offer.pin, &another.offer.pin))
            .await;
        assert!(said(&output).contains("pinned public key"));
        assert_eq!(place.read("asked"), "");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_gets_mehd_while_the_app_still_gets_it() {
        let place = Place::new();
        let (brings, may_send) = place.gateway_sends(|_| {});
        let installer = Installer::open_at(0, brings).await.unwrap();
        let (new, own) = (".local/bin/mehd.new", ".local/bin/mehd");
        let watches = async {
            for parts in 1..=2 {
                may_send.add_permits(1);
                let arrived = async || place.size_of(new);
                let most = (PART * parts) as u64;
                meh_testing::until(arrived, |size| *size >= most - HELD_BY_CURL).await;
                assert!(place.size_of(new) <= most);
            }
            assert_eq!(place.size_of(own), 0);
            may_send.add_permits(1);
        };
        let (output, ()) = tokio::join!(place.run(join(&installer)), watches);
        assert!(output.status.success(), "{}", said(&output));
        assert_eq!(place.size_of(own), (PART * 3) as u64);
        assert!(place.read("asked").starts_with("0.1.0-dev.2 setup join"));

        let another = Place::new();
        let output = another.run(join(&installer)).await;
        assert!(output.status.success(), "it's kept: {}", said(&output));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_mehd_that_arrives_damaged_never_runs() {
        for at in [PART / 2, PART * 3 - 1] {
            let place = Place::new();
            let (brings, may_send) = place.gateway_sends(|sends| sends[at] = b'\n');
            may_send.add_permits(3);
            let installer = Installer::open_at(0, brings).await.unwrap();
            let output = place.run(join(&installer)).await;
            assert!(!output.status.success());
            assert!(said(&output).contains("couldn't get mehd from the app"));
            assert_eq!(place.read("asked"), "");
            let left = std::fs::read_dir(place.0.join("there/.local/bin")).unwrap();
            assert_eq!(left.count(), 0);
        }
    }

    #[tokio::test]
    async fn a_curl_that_cant_unpack_gets_it_as_it_is() {
        let place = Place::new();
        let brings = Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]);
        let installer = Installer::open_at(0, brings).await.unwrap();
        let file = System::OF_THE_MEHD_HERE.mehd();
        let (pin, from) = (&installer.offer.pin, installer.from[0]);
        for packed in ["", "--compressed"] {
            let ask = format!("curl -fsSk {packed} --pinnedpubkey {pin} https://{from}/{file}");
            let got = place.run(ask).await;
            assert_eq!(got.stdout, std::fs::read(place.0.join("carried")).unwrap());
        }
    }

    #[tokio::test]
    async fn how_much_arrived_is_known_once_its_size_is() {
        let place = Place::new();
        std::fs::write(place.0.join("there/new"), [0; 50]).unwrap();
        let bar = include_str!("installer/bar.sh");
        for (headers, part) in [
            ("", ""),
            ("HTTP/2 302\r\ncontent-length: 0\r\n", ""),
            (
                "HTTP/2 302\r\ncontent-length: 0\r\n\r\nHTTP/1.1 200\r\nContent-Length: 200\r\n",
                "25\n",
            ),
            ("content-length: 40\r\n", "100\n"),
        ] {
            std::fs::write(place.0.join("there/about"), headers).unwrap();
            let asks = format!("cd; set -eu\n{bar}\narrived new about content-length");
            let output = place.run(asks).await;
            assert!(output.status.success(), "{}", said(&output));
            assert_eq!(String::from_utf8(output.stdout).unwrap(), part);
        }
    }

    #[test]
    fn both_install_scripts_show_the_same_bar() {
        let published = include_str!("../../../scripts/install.sh");
        assert!(published.contains(include_str!("installer/bar.sh")));
    }

    #[tokio::test]
    async fn it_answers_only_while_its_open() {
        let place = Place::new();
        let installer =
            Installer::open_at(0, Brings::for_a_gateway(vec![place.carries("0.1.0-dev.2")]));
        let installer = installer.await.unwrap();
        let command = join(&installer);
        drop(installer);
        place.run(command).await;
        assert_eq!(place.read("asked"), "");
        assert!(matches!(
            Installer::open_at(0, Brings::for_a_gateway(vec![])).await,
            Err(InstallerError::Empty)
        ));
    }
}
