use crate::{
    carried::Carried,
    giving::{self, Give},
    newer,
    setup::{self, LocalError},
    wsl,
};
use meh_client::link::Link;
use meh_link::{
    api::{ErrorCode, Index, WorkerInfo, for_worker},
    client::ClientError,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

const LONGEST: Duration = Duration::from_secs(5 * 60);
const BETWEEN: Duration = Duration::from_millis(500);
const LOOKS: u32 = 20;

#[derive(Debug)]
pub enum Stuck {
    Older { gateway: DeviceId, name: String },
    Other(ClientError),
}

impl From<ClientError> for Stuck {
    fn from(error: ClientError) -> Self {
        Self::Other(error)
    }
}

impl From<Stuck> for ClientError {
    fn from(stuck: Stuck) -> Self {
        match stuck {
            Stuck::Older { name, .. } => ClientError::GaveUp(format!(
                "{name} has an older mehd that can't do this. Update it first"
            )),
            Stuck::Other(error) => error,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Here {
    ThisComputer,
    Wsl(String),
}

impl Here {
    fn start_the_newest(&self) -> Result<(), LocalError> {
        match self {
            Self::ThisComputer => setup::start_here(),
            Self::Wsl(system) => wsl::renew(system),
        }
    }
}

pub struct CatchUp {
    pub here: BTreeMap<DeviceId, Here>,
    pub carried: Vec<Carried>,
    pub updating: UnboundedSender<Option<String>>,
}

impl CatchUp {
    pub(crate) async fn until_done<T, F>(
        self,
        gateways: [Link; 2],
        mut attempt: impl FnMut() -> F,
    ) -> Result<T, ClientError>
    where
        F: Future<Output = Result<T, Stuck>>,
    {
        let mut updated = BTreeSet::new();
        loop {
            let stuck = match attempt().await {
                Ok(done) => return Ok(done),
                Err(stuck) => stuck,
            };
            let Stuck::Older { gateway, name } = &stuck else {
                return Err(stuck.into());
            };
            let link = gateways.iter().find(|it| it.paired().gateway == *gateway);
            let Some(link) = link.filter(|_| updated.insert(*gateway)) else {
                return Err(stuck.into());
            };
            let _ = self.updating.send(Some(name.clone()));
            let caught_up = catch_up(link, name, &self.carried, self.here.get(gateway)).await;
            let _ = self.updating.send(None);
            caught_up.map_err(|error| {
                ClientError::GaveUp(format!(
                    "{name} needs a newer mehd for this, and couldn't be updated: {error}"
                ))
            })?;
        }
    }
}

async fn catch_up(
    link: &Link,
    name: &str,
    carried: &[Carried],
    here: Option<&Here>,
) -> Result<(), ClientError> {
    let own = link.paired().gateway;
    let index = once_it_knows_its_build(link, own).await?;
    if let Some(why) = why_not_now(&index, own, name) {
        return Err(ClientError::GaveUp(why));
    }
    let before = index.workers.get(&own).cloned().unwrap_or_default();
    let packed = newer::unpacks(&index, own);
    let newer = newer::that_fits(&index, own, carried).cloned();
    let gives = newer.map(|carried| match index.handouts {
        Some(_) => Give::Offer(vec![carried]),
        None => Give::Directly { carried, packed },
    });
    let mut why =
        "this app has no newer one that fits it. Update it there, then try again".to_owned();
    let given = match gives {
        Some(give) => match giving::give(link, give, Some(own), |_| {}).await {
            Ok(()) => true,
            Err(ClientError::Refused {
                code: ErrorCode::Refused | ErrorCode::DeviceTooOld,
                message,
            }) => {
                why = message;
                false
            }
            Err(error) => return Err(error),
        },
        None => false,
    };
    let is_updating = given
        || match (start_what_is_out(link, own).await, here) {
            (Err(error), None) => return Err(error),
            (started, _) => started.unwrap_or(false),
        };
    if is_updating {
        return in_time(changed(link, own, &before)).await;
    }
    let Some(here) = here else {
        return Err(ClientError::GaveUp(why));
    };
    start_here(here.clone()).await?;
    in_time(answers(link, own)).await
}

async fn in_time(back: impl Future<Output = Result<(), ClientError>>) -> Result<(), ClientError> {
    let back = tokio::time::timeout(LONGEST, back).await;
    back.unwrap_or_else(|_| {
        Err(ClientError::GaveUp(
            "it took too long to start again".into(),
        ))
    })
}

async fn start_here(here: Here) -> Result<(), ClientError> {
    let started = meh_telemetry::blocking(move || here.start_the_newest()).await;
    let started = started.map_err(|error| ClientError::GaveUp(error.to_string()))?;
    started.map_err(|error| ClientError::GaveUp(error.to_string()))
}

async fn answers(link: &Link, own: DeviceId) -> Result<(), ClientError> {
    let is_online = |index: Index| index.workers.get(&own).is_some_and(|info| info.online);
    while !link.index().await.is_ok_and(is_online) {
        tokio::time::sleep(BETWEEN).await;
    }
    Ok(())
}

async fn once_it_knows_its_build(link: &Link, own: DeviceId) -> Result<Index, ClientError> {
    let mut index = link.index().await?;
    for _ in 0..LOOKS {
        let own = index.workers.get(&own);
        if own.is_some_and(|info| info.update.build.is_some()) {
            break;
        }
        tokio::time::sleep(BETWEEN).await;
        index = link.index().await?;
    }
    Ok(index)
}

fn why_not_now(index: &Index, own: DeviceId, name: &str) -> Option<String> {
    if index
        .workers
        .get(&own)
        .is_some_and(|info| info.update.is_proving)
    {
        return Some(
            "it just updated and is still checking that it works. Give it a minute".into(),
        );
    }
    let mut threads = index.threads.values();
    let is_running = threads.any(|it| it.worker == own && it.summary.now().is_running());
    is_running.then(|| format!("{name} is running a thread. Wait for it to finish, or stop it"))
}

async fn start_what_is_out(link: &Link, own: DeviceId) -> Result<bool, ClientError> {
    let found = link.ask_worker(own, for_worker::LookForUpdate {});
    if found.await?.is_none() {
        return Ok(false);
    }
    link.ask_worker(own, for_worker::Update {}).await?;
    Ok(true)
}

async fn changed(link: &Link, own: DeviceId, before: &WorkerInfo) -> Result<(), ClientError> {
    let mut failed = failed_at(before);
    loop {
        tokio::time::sleep(BETWEEN).await;
        let Ok(index) = link.index().await else {
            continue;
        };
        let Some(now) = index.workers.get(&own).filter(|info| info.online) else {
            continue;
        };
        if is_another(before, now) {
            return Ok(());
        }
        if let Some(why) = why_it_failed_again(now, &mut failed) {
            return Err(ClientError::GaveUp(why));
        }
        if let Some(why) = why_it_wasnt_handed_out(&index, own) {
            return Err(ClientError::GaveUp(why));
        }
    }
}

fn is_another(before: &WorkerInfo, now: &WorkerInfo) -> bool {
    let is_rebuilt = match (&before.update.build, &now.update.build) {
        (Some(before), Some(now)) => before.sum != now.sum,
        _ => false,
    };
    is_rebuilt || before.update.release != now.update.release
}

fn failed_at(info: &WorkerInfo) -> Option<u64> {
    info.update.next.as_ref()?.failed_at()
}

fn why_it_failed_again(now: &WorkerInfo, known: &mut Option<u64>) -> Option<String> {
    let failed = failed_at(now);
    let is_new = failed != std::mem::replace(known, failed);
    let update = now.update.next.as_ref().filter(|_| is_new)?;
    update.why_it_failed()
}

fn why_it_wasnt_handed_out(index: &Index, own: DeviceId) -> Option<String> {
    index.handouts.as_ref()?.get(&own)?.problem.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::link::Network;
    use meh_link::api::UpdateThere;
    use meh_link::{
        api::NewVersion, build::Running, client::Paired, keys::DeviceKey, pairing::Bytes,
        tls::GatewayCertificate,
    };
    use std::cell::Cell;
    use tokio::sync::mpsc::unbounded_channel;

    fn runs(release: &str, sum: Option<&str>, problem: Option<&str>) -> WorkerInfo {
        WorkerInfo {
            update: UpdateThere {
                release: release.into(),
                build: sum.map(|sum| Running {
                    sum: sum.into(),
                    ..Running::default()
                }),
                next: problem.map(|problem| NewVersion {
                    problem: Some(problem.into()),
                    ..NewVersion::default()
                }),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        }
    }

    #[test]
    fn a_new_one_is_told_by_its_version_or_its_checksum() {
        let old = runs("0.1.0-dev.2", Some("a"), None);
        assert!(!is_another(&old, &old));
        assert!(!is_another(&old, &runs("0.1.0-dev.2", None, None)));
        assert!(is_another(&old, &runs("0.1.0-dev.2", Some("b"), None)));
        assert!(is_another(&old, &runs("0.1.0-dev.3", None, None)));
    }

    #[test]
    fn a_problem_from_an_earlier_try_doesnt_count() {
        let failed = |at| {
            let mut info = runs("0.1.0", None, Some("no network"));
            info.update.next.as_mut().unwrap().failed_ms = at;
            info
        };
        let mut known = failed_at(&failed(Some(1)));
        assert_eq!(why_it_failed_again(&failed(Some(1)), &mut known), None);
        let why = why_it_failed_again(&failed(Some(2)), &mut known);
        assert_eq!(why.as_deref(), Some("no network"));

        let trying = runs("0.1.0", None, None);
        let from_an_older_mehd = failed(None);
        let mut known = failed_at(&from_an_older_mehd);
        let steps = [&from_an_older_mehd, &trying, &from_an_older_mehd];
        let said = steps.map(|now| why_it_failed_again(now, &mut known));
        assert_eq!(said, [None, None, Some("no network".into())]);
    }

    #[test]
    fn one_that_just_updated_is_left_alone() {
        let own = DeviceId::made_at(1);
        let mut index = Index::default();
        index.workers.insert(own, runs("0.1.0", None, None));
        assert_eq!(why_not_now(&index, own, "atlas"), None);
        index.workers.get_mut(&own).unwrap().update.is_proving = true;
        assert!(
            why_not_now(&index, own, "atlas")
                .unwrap()
                .contains("just updated")
        );
    }

    #[test]
    fn one_that_cant_be_updated_is_only_tried_once_and_says_why() {
        let network = Network::start().unwrap();
        let certificate = GatewayCertificate::generate().unwrap();
        let link = |at| {
            let paired = Paired {
                device: DeviceId::made_at(9),
                gateway: DeviceId::made_at(at),
                gateway_key: DeviceKey::generate().public(),
                gateway_name: "studio".into(),
                addresses: vec!["127.0.0.1:1".into()],
                certificate: Bytes(certificate.fingerprint().to_vec()),
            };
            Link::new(paired, DeviceKey::generate(), network.handle()).unwrap()
        };
        let gateways = [link(1), link(2)];
        let gateway = gateways[0].paired().gateway;
        let (updating, mut told) = unbounded_channel();
        let catches_up = CatchUp {
            here: BTreeMap::new(),
            carried: vec![],
            updating,
        };
        let tries = Cell::new(0);
        let done = catches_up.until_done(gateways, || {
            tries.set(tries.get() + 1);
            let name = "studio".to_owned();
            async move { Err::<(), _>(Stuck::Older { gateway, name }) }
        });
        let why = network.handle().block_on(done).unwrap_err().to_string();
        assert!(
            why.starts_with("studio needs a newer mehd for this"),
            "{why}"
        );
        assert_eq!(tries.get(), 1);
        assert_eq!(told.try_recv().unwrap().as_deref(), Some("studio"));
        assert_eq!(told.try_recv().unwrap(), None);
    }
}
