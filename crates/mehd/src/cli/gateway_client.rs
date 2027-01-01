use crate::{
    agent_socket,
    cli_error::{CliError, ExitCode, Result},
};
use meh_daemon_common::{
    config::{self, Config, Role},
    home::Home,
};
use meh_link::{
    api::{
        Endpoint, ErrorCode, Index, News,
        devices::{FollowNews, GetIndex},
    },
    client::{Client, ClientError, Paired, Stream},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind},
    shared::Device,
    tls::GatewayCertificate,
};
use meh_proto::id::DeviceId;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const REACH: Duration = Duration::from_secs(20);

pub struct Way {
    paired: Paired,
    key: DeviceKey,
    pub own: Option<DeviceId>,
    pub gateway_is_here: bool,
    pub only_runs_threads: bool,
}

impl Way {
    fn of_a_client((paired, key): (Paired, DeviceKey)) -> Self {
        Self {
            paired,
            key,
            own: None,
            gateway_is_here: false,
            only_runs_threads: false,
        }
    }
}

pub fn app_folder() -> PathBuf {
    let given = std::env::var_os("MEH_APP_HOME").map(PathBuf::from);
    given.unwrap_or_else(|| config::home().0.join("app"))
}

fn paired_app(folder: &Path) -> Option<(Paired, DeviceKey)> {
    #[derive(Deserialize)]
    struct App {
        paired: Option<Paired>,
    }
    let text = std::fs::read(folder.join("app.json")).ok()?;
    let app: App = serde_json::from_slice(&text).ok()?;
    let key = folder.join("device.key");
    let key = key.exists().then(|| DeviceKey::load_or_create(&key).ok());
    Some((app.paired?, key??))
}

pub fn way() -> Result<Option<Way>> {
    let app = || paired_app(&app_folder());
    if std::env::var_os("MEH_APP_HOME").is_some() {
        let folder = app_folder();
        let client = app().ok_or_else(|| {
            let why = format!("nothing has joined from {}", folder.display());
            CliError::from(why).hint("meh setup join <link> --script <name>")
        })?;
        return Ok(Some(Way::of_a_client(client)));
    }
    let computer = computer()?;
    if computer.as_ref().is_some_and(|way| !way.only_runs_threads) {
        return Ok(computer);
    }
    let Some(client) = app().map(Way::of_a_client) else {
        return Ok(computer);
    };
    let its = computer.filter(|way| way.paired.gateway == client.paired.gateway);
    Ok(Some(Way {
        own: its.and_then(|way| way.own),
        ..client
    }))
}

pub fn with_itself(
    home: &Home,
    device: DeviceId,
    name: String,
    key: &DeviceKey,
    port: u16,
) -> std::io::Result<Paired> {
    let certificate = GatewayCertificate::load_or_create(&home.0)?;
    Ok(Paired {
        device,
        gateway: device,
        gateway_key: key.public(),
        gateway_name: name,
        addresses: vec![format!("127.0.0.1:{port}")],
        certificate: Bytes(certificate.fingerprint().to_vec()),
    })
}

fn computer() -> Result<Option<Way>> {
    let home = config::home();
    let [settings, key, certificate] =
        ["meh.json", "device.key", "gateway.crt"].map(|name| home.0.join(name));
    let reading_would_create_them = !settings.exists() || !key.exists();
    if reading_would_create_them {
        return Ok(None);
    }
    let config = Config::load(&home)?;
    let key = DeviceKey::load_or_create(&key)?;
    let (paired, gateway_is_here) = match config.role {
        Role::Worker { paired, .. } => (*paired, false),
        Role::Gateway { port, .. } if certificate.exists() => (
            with_itself(&home, config.device, config.name, &key, port)?,
            true,
        ),
        Role::Gateway { .. } => return Err(agent_socket::not_running()),
        Role::Undecided | Role::Joining { .. } => return Ok(None),
    };
    Ok(Some(Way {
        paired,
        key,
        own: Some(config.device),
        gateway_is_here,
        only_runs_threads: !gateway_is_here,
    }))
}

pub fn not_set_up() -> CliError {
    CliError::new(ExitCode::NotSetUp, "this device isn't set up")
        .hint("meh setup gateway, or meh setup join <address>")
}

pub struct Reach {
    client: Client,
    way: Way,
    pub index: Index,
}

const INSTALL_AGAIN: &str = "curl -fsSL https://meh.tools/install | sh";

pub fn problem(error: ClientError, gateway_is_here: bool) -> CliError {
    let text = error.to_string();
    match error {
        ClientError::Unreachable { .. } | ClientError::Lost if gateway_is_here => {
            agent_socket::not_running()
        }
        ClientError::Unreachable { .. } | ClientError::WrongGateway { .. } | ClientError::Lost => {
            CliError::unreachable(text).hint("meh doctor")
        }
        ClientError::Refused { code, .. } | ClientError::ThreadsRunning { code, .. } => {
            match code {
                ErrorCode::SignedOut
                | ErrorCode::NotPaired
                | ErrorCode::Suspended
                | ErrorCode::WrongCode => CliError::refused(text),
                ErrorCode::Offline | ErrorCode::Moving => CliError::unreachable(text),
                ErrorCode::TooSlow => CliError::timed_out(text),
                _ => text.into(),
            }
        }
        ClientError::TooOld => CliError::from(text).hint(INSTALL_AGAIN),
        ClientError::GaveUp(_)
        | ClientError::OlderGateway { .. }
        | ClientError::Moved(_)
        | ClientError::Pairing(_)
        | ClientError::Unreadable(_)
        | ClientError::Tls(_) => text.into(),
    }
}

impl Way {
    fn client(&self) -> Result<Client> {
        let key = self.key.clone();
        Client::new(self.paired.clone(), key).map_err(|error| problem(error, self.gateway_is_here))
    }

    pub async fn reach(mut self) -> Result<Reach> {
        let reaching = async {
            let mut moves = 0;
            loop {
                let client = self.client()?;
                match client.ask(GetIndex::OURS).await {
                    Ok(index) => return Ok((client, index)),
                    Err(ClientError::Moved(to)) if moves < 3 => {
                        self.paired = self.paired.with(&to);
                        moves += 1;
                    }
                    Err(error) => return Err(problem(error, self.gateway_is_here)),
                }
            }
        };
        let late = |_| CliError::unreachable("the gateway doesn't answer").hint("meh doctor");
        let (client, index) = tokio::time::timeout(REACH, reaching)
            .await
            .map_err(late)??;
        Ok(Reach {
            client,
            way: self,
            index,
        })
    }
}

fn only_runs_threads(gateway: &str) -> CliError {
    CliError::refused("this device only runs threads, so it can't look after your devices")
        .hint(format!("the same command on {gateway}, your gateway"))
}

pub async fn connect() -> Result<Reach> {
    let way = way()?.ok_or_else(not_set_up)?;
    if way.only_runs_threads {
        return Err(only_runs_threads(&way.paired.gateway_name));
    }
    way.reach().await
}

pub async fn connect_for_itself() -> Result<Reach> {
    way()?.ok_or_else(not_set_up)?.reach().await
}

impl Reach {
    pub fn own(&self) -> Option<DeviceId> {
        self.way.own
    }

    pub fn caller(&self) -> DeviceId {
        self.way.paired.device
    }

    pub fn knows_every_device(&self) -> bool {
        !self.way.only_runs_threads
    }

    pub fn gateway(&self) -> DeviceId {
        self.way.paired.gateway
    }

    fn told<T>(&self, answer: std::result::Result<T, ClientError>) -> Result<T> {
        answer.map_err(|error| problem(error, self.way.gateway_is_here))
    }

    pub async fn ask<E: Endpoint>(&self, asked: E) -> Result<E::Answer> {
        self.told(self.client.ask(asked).await)
    }

    pub async fn upload_raw<E: Endpoint>(
        &self,
        asked: &E,
        make_body: impl Fn() -> std::result::Result<reqwest::Body, ClientError>,
    ) -> std::result::Result<E::Answer, ClientError> {
        self.client.upload(asked, make_body).await
    }

    pub fn error(&self, error: ClientError) -> CliError {
        problem(error, self.way.gateway_is_here)
    }

    pub async fn ask_once_ready<E: Endpoint + Clone>(
        &self,
        asked: &E,
        within: Duration,
        mut waits: impl FnMut(&str),
    ) -> Result<E::Answer> {
        const AGAIN: Duration = Duration::from_secs(1);
        let until = Instant::now() + within;
        loop {
            let error = match self.client.ask(asked.clone()).await {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            let not_yet = matches!(
                error,
                ClientError::Refused {
                    code: ErrorCode::Busy,
                    ..
                } | ClientError::Lost
                    | ClientError::Unreachable { .. }
            );
            if !not_yet || Instant::now() > until {
                return self.told(Err(error));
            }
            waits(&error.to_string());
            tokio::time::sleep(AGAIN).await;
        }
    }

    pub async fn news(&self) -> Result<Stream<News>> {
        self.told(self.client.follow(FollowNews::OURS).await)
    }

    pub async fn change<E: Endpoint<Answer = ()> + Clone>(&self, asked: E) -> Result<()> {
        self.told(self.client.ask_again(&asked).await)
    }

    pub fn device_name(&self, id: DeviceId) -> String {
        self.index.state.device_name(id)
    }

    pub fn device(&self, wanted: &str) -> Result<DeviceId> {
        let all = self.index.workers.keys();
        let all = all.map(|&id| (id, self.device_name(id)));
        one(all, wanted)
    }

    pub fn any_device(&self, wanted: &str) -> Result<(DeviceId, &Device)> {
        let devices = &self.index.state.devices;
        let is_it = |(id, device): &(&DeviceId, &Device)| is_called(wanted, id, &device.name);
        let named: Vec<_> = devices.iter().filter(is_it).collect();
        let others = named.iter().copied();
        let others: Vec<_> = others.filter(|(id, _)| **id != self.gateway()).collect();
        let fits = if others.is_empty() { named } else { others };
        match fits[..] {
            [(id, device)] => Ok((*id, device)),
            [] => {
                let all = devices.iter().map(|(&id, it)| (id, it.name.clone()));
                one(all, wanted).map(|id| (id, &devices[&id]))
            }
            _ => {
                let several = format!("more than one device is called {wanted}. Use its ID");
                let which = |(id, device): &(&DeviceId, &Device)| {
                    format!("{id}  {}, {}", device.name, kind(device.kind))
                };
                Err(CliError::usage(several).details(fits.iter().map(which)))
            }
        }
    }
}

fn is_called(wanted: &str, id: &impl ToString, name: &str) -> bool {
    name.eq_ignore_ascii_case(wanted) || id.to_string().eq_ignore_ascii_case(wanted)
}

fn kind(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "runs threads",
        DeviceKind::App => "app",
        DeviceKind::Phone => "phone",
        DeviceKind::Script => "script",
        DeviceKind::Unknown => "unknown",
    }
}

fn one<K: Copy + ToString>(all: impl Iterator<Item = (K, String)>, wanted: &str) -> Result<K> {
    let all: Vec<_> = all.collect();
    let is_it = |(id, name): &&(K, String)| is_called(wanted, id, name);
    let mut fits = all.iter().filter(is_it);
    match (fits.next(), fits.next()) {
        (Some((id, _)), None) => Ok(*id),
        (Some((first, name)), Some((second, _))) => {
            let ids = [first, second].map(|id| format!("{}  {name}", id.to_string()));
            let several = format!("more than one device is called {wanted}. Use its ID");
            Err(CliError::usage(several).details(ids))
        }
        (None, _) => {
            let none = CliError::from(format!("no device is called {wanted}"));
            let known: Vec<_> = all.into_iter().map(|(_, name)| name).collect();
            let none = if known.is_empty() {
                none
            } else {
                none.detail(format!(
                    "There's {}.",
                    meh_daemon_common::formatting::join_list(&known)
                ))
            };
            Err(none.hint("meh device"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_error::ExitCode;

    #[test]
    fn what_went_wrong_decides_the_exit_code() {
        let refused = |code, message: &str| ClientError::Refused {
            code,
            message: message.to_owned(),
        };
        let away = || ClientError::Unreachable {
            address: "atlas:7433".to_owned(),
        };
        for (error, exit) in [
            (away(), ExitCode::Unreachable),
            (ClientError::Lost, ExitCode::Unreachable),
            (
                refused(ErrorCode::Offline, "gpu-01 is offline"),
                ExitCode::Unreachable,
            ),
            (
                refused(ErrorCode::NotPaired, "this device was removed"),
                ExitCode::Refused,
            ),
            (
                refused(ErrorCode::Suspended, "this device is suspended"),
                ExitCode::Refused,
            ),
            (
                refused(ErrorCode::TooSlow, "gpu-01 took too long to answer"),
                ExitCode::TimedOut,
            ),
            (
                refused(ErrorCode::Refused, "it has no question"),
                ExitCode::Failed,
            ),
            (
                refused(ErrorCode::NoThread, "no such thread"),
                ExitCode::Failed,
            ),
        ] {
            let text = error.to_string();
            assert_eq!(problem(error, false).exit, exit, "{text}");
        }
        assert_eq!(problem(away(), true), agent_socket::not_running());
    }

    #[test]
    fn a_name_nobody_has_says_which_there_are() {
        let all = || [(1, "atlas".to_owned()), (2, "gpu-01".to_owned())].into_iter();
        assert_eq!(one(all(), "GPU-01"), Ok(2));
        let problem = one(all(), "gpu").unwrap_err();
        assert_eq!(
            problem.to_string(),
            "no device is called gpu\n  There's atlas and gpu-01.\n  Try: meh device"
        );
        let twice = [(1, "api".to_owned()), (2, "api".to_owned())].into_iter();
        assert_eq!(one(twice, "api").unwrap_err().exit, ExitCode::Usage);
    }
}
