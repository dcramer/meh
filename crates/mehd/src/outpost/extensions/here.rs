use super::{super::Outpost, NotChecked, locked};
use crate::{
    group_access, log_error,
    mcp_servers::{self, ServerConfig, ServerSource},
    search_path,
    worker::{Worker, WorkerError},
};
use meh_link::{
    api::extensions::{Check, ExtensionThere},
    shared::State,
};
use meh_proto::extension::{Checked, Ours, Package, Works, is_own, name_of, ours_in};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::Notify;

const HERE: &str = "extensions-here";
const FETCHES_AGAIN_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    installation: Option<String>,
    package: Package,
    works: Works,
    #[serde(default)]
    reads: Vec<PathBuf>,
    #[serde(default)]
    opens: Option<PathBuf>,
}

type Records = BTreeMap<String, Record>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Wanted {
    pub(super) id: String,
    installation: Option<String>,
    pub(super) mark: String,
}

pub struct Here {
    records: Mutex<Records>,
    checks: Mutex<BTreeMap<String, (Option<String>, Check)>>,
    checked: Mutex<BTreeSet<Wanted>>,
    unsure: Mutex<BTreeSet<Wanted>>,
    one_at_a_time: tokio::sync::Mutex<()>,
    pub changed: Notify,
}

const SHIPPED: &str = "meh_";

pub fn fits_here(ours: &Ours) -> bool {
    let needs = ours.server.platform.as_ref();
    needs.is_none_or(|needs| needs.fits(std::env::consts::OS))
}

fn has_to_be_checked(package: &Package, ours: &Ours) -> bool {
    package.to_fetch.is_some() || ours.server.has_to_be_checked()
}

fn kept(state: &State, id: &str) -> Option<(Package, Ours)> {
    let kept = state.extensions.get(id).filter(|_| state.has_on(id))?;
    let package = kept.package()?;
    let ours = ours_in(&package.manifest).ok().filter(fits_here)?;
    Some((package, ours))
}

pub fn code_of(id: &str) -> String {
    match is_own(id) {
        true => name_of(id).to_owned(),
        false => format!("{SHIPPED}{id}"),
    }
}

pub fn folder_of(state: &State, id: &str) -> String {
    let name = code_of(id);
    match state.installation(id) {
        Some(installation) => format!("{name}.{installation}"),
        None => name,
    }
}

pub fn name_in(folder: &str) -> &str {
    folder.split('.').next().unwrap_or(folder)
}

impl Here {
    pub fn load(worker: &Worker) -> Result<Self, WorkerError> {
        Ok(Self {
            records: Mutex::new(worker.setting(HERE)?),
            checks: Mutex::default(),
            checked: Mutex::default(),
            unsure: Mutex::default(),
            one_at_a_time: tokio::sync::Mutex::default(),
            changed: Notify::new(),
        })
    }

    fn record(&self, state: &State, id: &str) -> Option<Record> {
        let records = self.records.lock().unwrap();
        let its = |it: &&Record| it.installation == state.installation(id);
        records.get(id).filter(its).cloned()
    }

    pub fn in_use(&self, state: &State) -> BTreeMap<String, Package> {
        let on = state.extensions.keys().filter_map(|id| {
            let (newest, ours) = kept(state, id)?;
            let package = match has_to_be_checked(&newest, &ours) {
                true => self.record(state, id)?.package,
                false => newest,
            };
            Some((id.clone(), package))
        });
        on.collect()
    }

    pub fn opens(&self, state: &State, id: &str) -> Option<PathBuf> {
        self.record(state, id)?.opens
    }

    pub fn read_in_sandboxes(&self, state: &State) -> Vec<PathBuf> {
        let used = self.in_use(state).into_iter();
        used.filter(|(_, package)| !package.runs_on_the_device())
            .filter_map(|(id, _)| self.record(state, &id))
            .flat_map(|record| record.reads)
            .collect()
    }

    pub fn forget_whats_off(&self, state: &State) {
        let is_on =
            |it: &Wanted| state.has_on(&it.id) && state.installation(&it.id) == it.installation;
        self.checked.lock().unwrap().retain(is_on);
    }

    pub fn is_missing_something(&self, id: &str) -> bool {
        let records = self.records.lock().unwrap();
        let its = records.get(id);
        its.is_some_and(|it| matches!(it.works, Works::Missing { .. }))
    }

    pub fn there(&self) -> BTreeMap<String, ExtensionThere> {
        let checks = self.checks.lock().unwrap();
        let records = self.records.lock().unwrap();
        let ids: BTreeSet<_> = records.keys().chain(checks.keys()).collect();
        let there = ids.into_iter().map(|id| {
            let (record, tried) = (records.get(id), checks.get(id));
            let checked = tried.map(|(installation, _)| installation);
            let there = ExtensionThere {
                installation: record
                    .map(|it| &it.installation)
                    .or(checked)
                    .cloned()
                    .flatten(),
                works: record.map(|it| it.works.clone()).unwrap_or_default(),
                check: tried.map(|(_, check)| check.clone()).unwrap_or_default(),
            };
            (id.clone(), there)
        });
        there.collect()
    }
}

fn after_a_run(before: &Works, says: Works) -> Works {
    match (before, says) {
        (Works::Ready { .. }, Works::Ready { but: None }) => before.clone(),
        (_, says) => locked::with_group_access_fix(says),
    }
}

impl Outpost {
    pub fn extensions(&self, state: &State) -> Vec<ServerConfig> {
        mcp_servers::extension_servers(&self.0.here.in_use(state))
    }

    pub(in crate::outpost) fn lacks_something(&self, serving: &ServerConfig) -> bool {
        match &serving.source {
            ServerSource::Extension { id, .. } => self.0.here.is_missing_something(id),
            _ => false,
        }
    }

    pub async fn follow_extensions(self) {
        loop {
            tokio::select! {
                () = self.0.here.changed.notified() => self.check_new_extensions().await,
                (id, works) = self.0.runtime.extension_works() => self.hear_if_it_works(&id, works).await,
            }
        }
    }

    async fn check_new_extensions(&self) {
        let Some(state) = self.heard_state() else {
            return;
        };
        self.lay_out_commands(None);
        let gone = self.forget_those_gone(&state);
        log_error("couldn't forget extensions that are gone", gone);
        for wanted in self.unchecked(&state) {
            self.check_extension(&wanted.id, false).await;
        }
    }

    fn unchecked(&self, state: &State) -> Vec<Wanted> {
        let wanted = state.extensions.keys().filter_map(|id| {
            let (package, ours) = kept(state, id)?;
            has_to_be_checked(&package, &ours).then(|| Wanted {
                id: id.clone(),
                installation: state.installation(id),
                mark: package.mark(),
            })
        });
        let wanted: BTreeSet<_> = wanted.collect();
        let mut checked = self.0.here.checked.lock().unwrap();
        checked.retain(|it| wanted.contains(it));
        wanted.difference(&checked).cloned().collect()
    }

    fn forget_those_gone(&self, state: &State) -> Result<(), WorkerError> {
        let stays = |id: &str, installation: &Option<String>| {
            state.extensions.contains_key(id) && *installation == state.installation(id)
        };
        self.change_records(|records| {
            records.retain(|id, it| stays(id, &it.installation));
        })?;
        let mut checks = self.0.here.checks.lock().unwrap();
        checks.retain(|id, (installation, _)| state.has_on(id) && stays(id, installation));
        drop(checks);
        self.tell_extensions();
        Ok(())
    }

    fn change_records(&self, change: impl FnOnce(&mut Records)) -> Result<(), WorkerError> {
        let mut records = self.0.here.records.lock().unwrap();
        let mut new = records.clone();
        change(&mut new);
        if new == *records {
            return Ok(());
        }
        self.worker().set_setting(HERE, &new)?;
        *records = new;
        Ok(())
    }

    pub(in crate::outpost) fn keep_until_fetched(&self, before: &State, now: &State) {
        let still_used = now.extensions.keys().filter_map(|id| {
            let (newest, _) = kept(now, id)?;
            newest.to_fetch.as_ref()?;
            let (package, ours) = kept(before, id)?;
            let installation = now.installation(id);
            let was_used_unchecked =
                !has_to_be_checked(&package, &ours) && before.installation(id) == installation;
            let record = Record {
                installation,
                package,
                works: Works::READY,
                reads: vec![],
                opens: None,
            };
            was_used_unchecked.then(|| (id.clone(), record))
        });
        let still_used: Vec<_> = still_used.collect();
        let saved = self.change_records(|records| records.extend(still_used));
        log_error("couldn't keep an extension until its update is here", saved);
    }

    fn tell_extensions(&self) {
        let there = self.0.here.there();
        self.set_info(|info| info.extensions.checked = Some(there));
    }

    fn is_checked(&self, id: &str, check: Check) {
        let check = (self.state().installation(id), check);
        let mut checks = self.0.here.checks.lock().unwrap();
        checks.insert(id.to_owned(), check);
        drop(checks);
        self.tell_extensions();
    }

    pub fn extension_there(&self, id: &str) -> Option<ExtensionThere> {
        self.0.here.there().remove(id)
    }

    pub async fn check_extension(&self, id: &str, again: bool) {
        let _only_one = self.0.here.one_at_a_time.lock().await;
        let state = self.state();
        let kept = kept(&state, id).filter(|(package, ours)| has_to_be_checked(package, ours));
        let Some((package, ours)) = kept else {
            return;
        };
        let wanted = Wanted {
            id: id.to_owned(),
            installation: state.installation(id),
            mark: package.mark(),
        };
        let is_new = self.0.here.checked.lock().unwrap().insert(wanted.clone());
        if !is_new && !again {
            return;
        }
        self.is_checked(id, Check::Running);
        let checked = self.run_check(&wanted, &package, ours).await;
        let checked = match checked {
            Ok(checked) => self.now_works(&wanted, package, checked),
            Err(NotChecked::Failed(why)) => Err(why),
            Err(NotChecked::NotFetched(why)) => {
                self.fetches_again_later(wanted);
                Err(why)
            }
            Err(NotChecked::Unsure(why)) => {
                self.checks_once_sure(wanted);
                Err(why)
            }
        };
        let check = match checked {
            Ok(()) => Check::Over,
            Err(why) => {
                tracing::warn!(id, why, "couldn't check an extension here");
                Check::Failed { why }
            }
        };
        self.is_checked(id, check);
        self.mcp_proxy().end_replaced_servers(self);
        self.tell_connectors();
    }

    fn fetches_again_later(&self, wanted: Wanted) {
        let outpost = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FETCHES_AGAIN_AFTER).await;
            let here = &outpost.0.here;
            here.checked.lock().unwrap().remove(&wanted);
            here.changed.notify_one();
        });
    }

    fn checks_once_sure(&self, wanted: Wanted) {
        let mut unsure = self.0.here.unsure.lock().unwrap();
        let is_waiting = !unsure.is_empty();
        unsure.insert(wanted);
        drop(unsure);
        if is_waiting {
            return;
        }
        let outpost = self.clone();
        tokio::spawn(async move {
            search_path::is_sure().await;
            let here = &outpost.0.here;
            let unsure = std::mem::take(&mut *here.unsure.lock().unwrap());
            let mut checked = here.checked.lock().unwrap();
            checked.retain(|it| !unsure.contains(it));
            drop(checked);
            here.changed.notify_one();
        });
    }

    fn now_works(
        &self,
        wanted: &Wanted,
        package: Package,
        (Checked { works, reads }, opens): (Checked, Option<PathBuf>),
    ) -> Result<(), String> {
        let works = locked::with_group_access_fix(works);
        let state = self.state();
        if !state.has_on(&wanted.id) || state.installation(&wanted.id) != wanted.installation {
            return Ok(());
        }
        let record = Record {
            installation: wanted.installation.clone(),
            package,
            works,
            reads,
            opens,
        };
        let id = wanted.id.clone();
        let kept = self.change_records(|records| drop(records.insert(id, record)));
        kept.map_err(|why| why.to_string())
    }

    async fn hear_if_it_works(&self, id: &str, works: Works) {
        let state = self.state();
        if !state.has_on(id) || self.0.here.record(&state, id).is_none() {
            return;
        }
        let locked = works.locked().map(Path::to_owned);
        let can_launch_with_group = match &locked {
            Some(path) => {
                let environment = search_path::now().await.into_iter().collect();
                group_access::launcher_for(path, &environment)
                    .await
                    .is_some()
            }
            None => false,
        };
        let opens = locked.filter(|_| can_launch_with_group);
        let changed = self.change_records(|records| match (records.get_mut(id), opens) {
            (Some(record), Some(path)) => record.opens = Some(path),
            (Some(record), None) => record.works = after_a_run(&record.works, works),
            (None, _) => {}
        });
        log_error("couldn't keep if an extension works here", changed);
        if can_launch_with_group {
            return self.check_extension(id, true).await;
        }
        self.is_checked(id, Check::Over);
    }

    pub(in crate::outpost) async fn works_here(&self, id: &str) -> Result<(), String> {
        self.check_extension(id, true).await;
        let state = self.state();
        let name = name_of(id);
        let record = self.0.here.record(&state, id).filter(|_| state.has_on(id));
        match record.map(|it| it.works) {
            Some(works) if works.is_ready() => Ok(()),
            Some(Works::Missing { what, .. }) => Err(format!("{name} needs {what} there")),
            _ => Err(format!("{name} doesn't work there")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{Fix, Lack};

    #[test]
    fn only_a_check_takes_back_what_could_be_better() {
        let slow = Works::Ready {
            but: Some(Lack {
                what: "Slow".to_owned(),
                fix: Fix::default(),
            }),
        };
        assert_eq!(after_a_run(&slow, Works::READY), slow);
        let missing = Works::Missing {
            what: "uv".to_owned(),
            fix: Fix::default(),
        };
        assert_eq!(after_a_run(&slow, missing.clone()), missing);
        assert_eq!(after_a_run(&missing, Works::READY), Works::READY);
    }

    #[test]
    fn one_from_meh_and_your_own_with_its_name_share_no_files() {
        let state = State::default();
        let folders = ["sentry", "own:sentry", "own:meh-sentry"].map(|id| {
            assert_eq!(folder_of(&state, id), code_of(id));
            code_of(id)
        });
        assert_eq!(folders.into_iter().collect::<BTreeSet<_>>().len(), 3);
    }
}
