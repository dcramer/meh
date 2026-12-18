use crate::carried::Carried;
use axum::{
    Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header::HOST},
    response::{IntoResponse, Response},
    routing::get,
};
use meh_link::{
    client,
    listen::{Encrypted, addresses, encrypt},
    pairing::Code,
    release::Version,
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

const SCRIPT: &str = concat!(include_str!("path.sh"), include_str!("installer.sh"));
const PORT: u16 = 7432;

#[derive(Debug, thiserror::Error)]
pub enum InstallerError {
    #[error("this app came without mehd, so other devices can't get it from here")]
    Empty,
    #[error("other devices can't get mehd from this app: {0}")]
    Listen(#[from] io::Error),
}

#[derive(Debug)]
pub struct Installer {
    from: Vec<SocketAddr>,
    offer: Arc<Offer>,
    _serving: JoinSet<()>,
}

#[derive(Debug)]
struct Offer {
    pin: String,
    carried: Vec<Carried>,
    gateway: Mutex<Vec<String>>,
}

impl Installer {
    pub async fn open(carried: Vec<Carried>) -> Result<Self, InstallerError> {
        Self::open_at(PORT, carried).await
    }

    async fn open_at(port: u16, carried: Vec<Carried>) -> Result<Self, InstallerError> {
        if carried.is_empty() {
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
            carried,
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
    let mut all = addresses(&[], port);
    if all.iter().any(|at| !at.ip().is_loopback()) {
        all.retain(|at| !at.ip().is_loopback());
    }
    let mut listeners: Vec<TcpListener> = vec![];
    for mut at in all {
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
) -> Response {
    let Some(carried) = offer.carried.iter().find(|it| it.build.file == file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let has = has.parse::<Version>().ok();
    if has.is_some() && has >= carried.build.version() {
        return StatusCode::NO_CONTENT.into_response();
    }
    match tokio::fs::read(&carried.path).await {
        Ok(program) => program.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use meh_link::build::{Build, sum_of};
    use std::{
        path::PathBuf,
        process::Output,
        sync::atomic::{AtomicU32, Ordering},
    };

    struct Place(PathBuf);

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Place {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("meh-installer-{}-{next}", std::process::id());
            let place = Self(std::env::temp_dir().join(name));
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
            let chip = match cfg!(target_arch = "aarch64") {
                true => "arm64",
                false => "x64",
            };
            let system = match cfg!(target_os = "macos") {
                true => "darwin",
                false => "linux",
            };
            let path = self.mehd("carried", version);
            Carried {
                build: Build {
                    file: format!("mehd-{system}-{chip}"),
                    version: version.into(),
                    sum: sum_of(&path).unwrap(),
                    size: 7,
                    proof: None,
                },
                path,
            }
        }

        async fn run(&self, command: String) -> Output {
            let mut there = tokio::process::Command::new("sh");
            there.args(["-c", &command]);
            there.env("HOME", self.0.join("there"));
            there.env_remove("MEH_HOME").output().await.unwrap()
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
        let carried = vec![place.carries("0.1.0-dev.2")];
        let installer = Installer::open_at(0, carried).await.unwrap();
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
        let carried = vec![place.carries("0.1.0-dev.2+abc")];
        let installer = Installer::open_at(0, carried).await.unwrap();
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
        let carried = vec![place.carries("0.1.0-dev.2")];
        let installer = Installer::open_at(0, carried).await.unwrap();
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
        let carried = vec![place.carries("0.1.0-dev.2+abc")];
        let installer = Installer::open_at(0, carried).await.unwrap();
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
        let installer = Installer::open_at(0, vec![other]).await.unwrap();
        let output = place.run(join(&installer)).await;
        assert!(!output.status.success());
        assert!(said(&output).contains("the app doesn't have a mehd for"));
        assert!(!place.0.join("there/.local/bin/mehd").exists());
    }

    #[tokio::test]
    async fn nothing_runs_from_anyone_but_this_app() {
        let place = Place::new();
        let one = Installer::open_at(0, vec![place.carries("0.1.0-dev.2")]);
        let another = Installer::open_at(0, vec![place.carries("0.1.0-dev.2")]);
        let (one, another) = (one.await.unwrap(), another.await.unwrap());
        let output = place
            .run(join(&one).replace(&one.offer.pin, &another.offer.pin))
            .await;
        assert!(said(&output).contains("pinned public key"));
        assert_eq!(place.read("asked"), "");
    }

    #[tokio::test]
    async fn it_answers_only_while_its_open() {
        let place = Place::new();
        let installer = Installer::open_at(0, vec![place.carries("0.1.0-dev.2")]);
        let installer = installer.await.unwrap();
        let command = join(&installer);
        drop(installer);
        place.run(command).await;
        assert_eq!(place.read("asked"), "");
        assert!(matches!(
            Installer::open_at(0, vec![]).await,
            Err(InstallerError::Empty)
        ));
    }
}
