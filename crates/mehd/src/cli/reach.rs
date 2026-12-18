use crate::{
    config::{self, Config, Role},
    door,
    names::{self, Named},
    now_ms,
    problem::{Exit, Problem, Result},
};
use meh_link::{
    answer::Request,
    api::{ErrorCode, ForThread, Index, WorkerCommand},
    client::{Client, ClientError, Paired, Stream},
    keys::DeviceKey,
    pairing::{Bytes, DeviceKind},
    shared::{Change, Device, Op, Signed},
    tls::GatewayCertificate,
};
use meh_proto::{
    hlc::Clock,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    path::{Path, PathBuf},
    time::Duration,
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
            Problem::from(why).hint("meh setup join <link> --script <name>")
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
        Role::Gateway { port, .. } if certificate.exists() => {
            let certificate = GatewayCertificate::load_or_create(&home.0)?;
            let paired = Paired {
                device: config.device,
                gateway: config.device,
                gateway_key: key.public(),
                gateway_name: config.name,
                addresses: vec![format!("127.0.0.1:{port}")],
                certificate: Bytes(certificate.fingerprint().to_vec()),
            };
            (paired, true)
        }
        Role::Gateway { .. } => return Err(door::not_running()),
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

pub fn not_set_up() -> Problem {
    Problem::new(Exit::NotSetUp, "this device isn't set up")
        .hint("meh setup gateway, or meh setup join <address>")
}

pub struct Reach {
    client: Client,
    way: Way,
    pub index: Index,
}

const INSTALL_AGAIN: &str = "curl -fsSL https://meh.tools/install | sh";

pub fn problem(error: ClientError, gateway_is_here: bool) -> Problem {
    let text = error.to_string();
    match error {
        ClientError::Unreachable { .. } | ClientError::Lost if gateway_is_here => {
            door::not_running()
        }
        ClientError::Unreachable { .. } | ClientError::WrongGateway { .. } | ClientError::Lost => {
            Problem::unreachable(text).hint("meh doctor")
        }
        ClientError::Refused { code, .. } => match code {
            ErrorCode::SignedOut
            | ErrorCode::NotPaired
            | ErrorCode::Suspended
            | ErrorCode::BadSignature
            | ErrorCode::WrongCode => Problem::refused(text),
            ErrorCode::Offline | ErrorCode::Moving => Problem::unreachable(text),
            ErrorCode::TooSlow => Problem::timed_out(text),
            _ => text.into(),
        },
        ClientError::TooOld => Problem::from(text).hint(INSTALL_AGAIN),
        ClientError::GaveUp(_)
        | ClientError::Moved(_)
        | ClientError::Pairing(_)
        | ClientError::Unreadable(_)
        | ClientError::NoBuild(_)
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
                match client.get("/v1/index").await {
                    Ok(index) => return Ok((client, index)),
                    Err(ClientError::Moved(to)) if moves < 3 => {
                        self.paired = self.paired.with(&to);
                        moves += 1;
                    }
                    Err(error) => return Err(problem(error, self.gateway_is_here)),
                }
            }
        };
        let late = |_| Problem::unreachable("the gateway doesn't answer").hint("meh doctor");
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

fn only_runs_threads(gateway: &str) -> Problem {
    Problem::refused(
        "this device only runs threads, so meh can't show or change anything else here",
    )
    .detail(format!(
        "To use meh here too, get a link with \"meh setup code\" on {gateway}."
    ))
    .detail("Agents on this device can then do whatever you can.")
    .hint("meh setup join <link> --script <name>")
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

    pub fn gateway_is_here(&self) -> bool {
        self.way.gateway_is_here
    }

    pub fn gateway(&self) -> DeviceId {
        self.way.paired.gateway
    }

    fn told<T>(&self, answer: std::result::Result<T, ClientError>) -> Result<T> {
        answer.map_err(|error| problem(error, self.way.gateway_is_here))
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.told(self.client.get(path).await)
    }

    pub async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T> {
        self.told(self.client.post(path, body).await)
    }

    pub async fn stream<T: DeserializeOwned>(&self, path: &str) -> Result<Stream<T>> {
        self.told(self.client.stream(path).await)
    }

    pub async fn tell<R: Request + Into<ForThread>>(
        &self,
        thread: ThreadId,
        request: R,
    ) -> Result<R::Reply> {
        self.told(self.client.tell_thread(thread, &request.into()).await)
    }

    pub async fn worker<R: Request + Into<WorkerCommand>>(
        &self,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        self.told(self.client.tell_worker(worker, &request.into()).await)
    }

    pub async fn change(&self, op: Op) -> Result<()> {
        let mut clock = Clock::resume(self.way.paired.device, self.index.newest);
        let stamp = clock.tick(now_ms());
        let signed = Signed::new(&Change { stamp, op }, self.client.key());
        self.post("/v1/changes", &[signed]).await
    }

    pub fn threads(&self) -> Vec<Named> {
        self.threads_in(&self.index)
    }

    pub fn threads_in(&self, index: &Index) -> Vec<Named> {
        let all = index.threads.iter().map(|(&id, listed)| {
            let worker = index.workers.get(&listed.worker);
            let branch = worker.and_then(|info| info.branches.get(&id));
            Named {
                id,
                branch: branch.map(|branch| names::without_prefix(branch).to_owned()),
                project: self.project_name(listed.project),
                computer: self.device_name(listed.worker),
                listed: listed.clone(),
            }
        });
        all.collect()
    }

    pub fn project_name(&self, id: ProjectId) -> String {
        let project = self.index.state.projects.get(&id);
        project.map_or_else(|| "?".to_owned(), |project| project.name.clone())
    }

    pub fn device_name(&self, id: DeviceId) -> String {
        let device = self.index.state.devices.get(&id);
        device.map_or_else(|| "?".to_owned(), |device| device.name.clone())
    }

    pub fn device(&self, wanted: &str) -> Result<DeviceId> {
        let all = self.index.workers.keys();
        let all = all.map(|&id| (id, self.device_name(id)));
        one(all, wanted, "device")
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
                one(all, wanted, "device").map(|id| (id, &devices[&id]))
            }
            _ => {
                let several = format!("more than one device is called {wanted}. Use its ID");
                let which = |(id, device): &(&DeviceId, &Device)| {
                    format!("{id}  {}, {}", device.name, kind(device.kind))
                };
                Err(Problem::usage(several).details(fits.iter().map(which)))
            }
        }
    }

    pub fn project(&self, wanted: &str) -> Result<ProjectId> {
        let all = self.index.state.projects.iter();
        one(
            all.map(|(&id, it)| (id, it.name.clone())),
            wanted,
            "project",
        )
    }

    pub fn profile(&self, wanted: &str) -> Result<ProfileId> {
        let all = self.index.state.profiles.iter();
        one(
            all.map(|(&id, it)| (id, it.name.clone())),
            wanted,
            "profile",
        )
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
    }
}

fn one<K: Copy + ToString>(
    all: impl Iterator<Item = (K, String)>,
    wanted: &str,
    what: &str,
) -> Result<K> {
    let all: Vec<_> = all.collect();
    let is_it = |(id, name): &&(K, String)| is_called(wanted, id, name);
    let mut fits = all.iter().filter(is_it);
    match (fits.next(), fits.next()) {
        (Some((id, _)), None) => Ok(*id),
        (Some((first, name)), Some((second, _))) => {
            let ids = [first, second].map(|id| format!("{}  {name}", id.to_string()));
            let several = format!("more than one {what} is called {wanted}. Use its ID");
            Err(Problem::usage(several).details(ids))
        }
        (None, _) => {
            let none = Problem::from(format!("no {what} is called {wanted}"));
            let known: Vec<_> = all.into_iter().map(|(_, name)| name).collect();
            let none = if known.is_empty() {
                none
            } else {
                none.detail(format!("There's {}.", crate::words::all(&known)))
            };
            Err(none.hint(format!("meh {what}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Exit;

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
            (away(), Exit::Unreachable),
            (ClientError::Lost, Exit::Unreachable),
            (
                refused(ErrorCode::Offline, "gpu-01 is offline"),
                Exit::Unreachable,
            ),
            (
                refused(ErrorCode::NotPaired, "this device was removed"),
                Exit::Refused,
            ),
            (
                refused(ErrorCode::Suspended, "this device is suspended"),
                Exit::Refused,
            ),
            (
                refused(ErrorCode::TooSlow, "gpu-01 took too long to answer"),
                Exit::TimedOut,
            ),
            (
                refused(ErrorCode::Refused, "it has no question"),
                Exit::Failed,
            ),
            (refused(ErrorCode::NoThread, "no such thread"), Exit::Failed),
        ] {
            let text = error.to_string();
            assert_eq!(problem(error, false).exit, exit, "{text}");
        }
        assert_eq!(problem(away(), true), door::not_running());
    }

    #[test]
    fn a_name_nobody_has_says_which_there_are() {
        let all = || [(1, "atlas".to_owned()), (2, "gpu-01".to_owned())].into_iter();
        assert_eq!(one(all(), "GPU-01", "device"), Ok(2));
        let problem = one(all(), "gpu", "device").unwrap_err();
        assert_eq!(
            problem.to_string(),
            "no device is called gpu\n  There's atlas and gpu-01.\n  Try: meh device"
        );
        let twice = [(1, "api".to_owned()), (2, "api".to_owned())].into_iter();
        assert_eq!(one(twice, "api", "project").unwrap_err().exit, Exit::Usage);
    }
}
