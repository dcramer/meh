use super::{super::LocalDevice, NotChecked, group_access_fix};
use crate::{
    log_error, search_path,
    worker::{Worker, WorkerError},
};
use meh_daemon_common::{
    group_access,
    mcp_servers::{self, ServerConfig, ServerSource},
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
use tokio::{sync::Notify, time::Instant};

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

struct NotReady {
    since: Instant,
    tries_again: bool,
    why: String,
}

pub(in crate::local_device) struct Readiness {
    pub(in crate::local_device) is_settled: bool,
    pub(in crate::local_device) not_ready: Vec<String>,
}

pub struct InstalledExtensions {
    records: Mutex<Records>,
    checks: Mutex<BTreeMap<String, (Option<String>, Check)>>,
    checked: Mutex<BTreeSet<Wanted>>,
    unsure: Mutex<BTreeSet<Wanted>>,
    not_ready: Mutex<BTreeMap<Wanted, NotReady>>,
    one_at_a_time: tokio::sync::Mutex<()>,
    pub changed: Notify,
}

const SHIPPED: &str = "meh_";

pub fn fits_here(ours: &Ours) -> bool {
    let needs = ours.server.platform.as_ref();
    needs.is_none_or(|needs| needs.fits(std::env::consts::OS))
}

fn has_to_be_checked(package: &Package, ours: &Ours) -> bool {
    (package.to_fetch.is_some() && package.program().ok().flatten().is_some())
        || ours.server.has_to_be_checked()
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

impl InstalledExtensions {
    pub fn load(worker: &Worker) -> Result<Self, WorkerError> {
        Ok(Self {
            records: Mutex::new(worker.setting(HERE)?),
            checks: Mutex::default(),
            checked: Mutex::default(),
            unsure: Mutex::default(),
            not_ready: Mutex::default(),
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

    pub fn read_in_sandboxes(&self, state: &State, active: &BTreeSet<String>) -> Vec<PathBuf> {
        let used = self.in_use(state).into_iter();
        used.filter(|(id, package)| active.contains(id) && !package.runs_on_the_device())
            .filter_map(|(id, _)| self.record(state, &id))
            .flat_map(|record| record.reads)
            .collect()
    }

    fn is_ready_or_not(&self, wanted: &Wanted, why: Option<String>, tries_again: bool) {
        let mut not_ready = self.not_ready.lock().unwrap();
        let before = not_ready.remove(wanted);
        not_ready.retain(|it, _| it.id != wanted.id);
        if let Some(why) = why {
            let since = before.map_or_else(Instant::now, |before| before.since);
            let its = NotReady {
                since,
                tries_again,
                why,
            };
            not_ready.insert(wanted.clone(), its);
        }
    }

    pub fn forget_whats_off(&self, state: &State) {
        let is_on =
            |it: &Wanted| state.has_on(&it.id) && state.installation(&it.id) == it.installation;
        self.checked.lock().unwrap().retain(is_on);
        self.not_ready.lock().unwrap().retain(|it, _| is_on(it));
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
        (_, says) => group_access_fix::with_group_access_fix(says),
    }
}

impl LocalDevice {
    pub fn extensions(&self, state: &State) -> Vec<ServerConfig> {
        mcp_servers::extension_servers(&self.0.installed_extensions.in_use(state))
    }

    pub(in crate::local_device) fn lacks_something(&self, serving: &ServerConfig) -> bool {
        match &serving.source {
            ServerSource::Extension { id, .. } => {
                self.0.installed_extensions.is_missing_something(id)
            }
            _ => false,
        }
    }

    pub async fn follow_extensions(self) {
        loop {
            tokio::select! {
                () = self.0.installed_extensions.changed.notified() => self.check_new_extensions().await,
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
        self.0.permission_outcomes.notify_one();
    }

    fn wanted(state: &State) -> BTreeSet<Wanted> {
        let wanted = state.extensions.keys().filter_map(|id| {
            let (package, ours) = kept(state, id)?;
            has_to_be_checked(&package, &ours).then(|| Wanted {
                id: id.clone(),
                installation: state.installation(id),
                mark: package.mark(),
            })
        });
        wanted.collect()
    }

    fn unchecked(&self, state: &State) -> Vec<Wanted> {
        let wanted = Self::wanted(state);
        let mut checked = self.0.installed_extensions.checked.lock().unwrap();
        checked.retain(|it| wanted.contains(it));
        wanted.difference(&checked).cloned().collect()
    }

    pub(in crate::local_device) fn readiness(&self, recent: Duration) -> Option<Readiness> {
        let state = self.heard_state()?;
        let no_check_runs = self.0.installed_extensions.one_at_a_time.try_lock().ok();
        let unchecked = self.unchecked(&state).into_iter().map(|it| it.id);
        let mut pending: BTreeSet<_> = unchecked.collect();
        {
            let checks = self.0.installed_extensions.checks.lock().unwrap();
            let running = checks
                .iter()
                .filter(|(_, (_, check))| *check == Check::Running);
            pending.extend(running.map(|(id, _)| id.clone()));
        }
        let not_ready = self.0.installed_extensions.not_ready.lock().unwrap();
        let is_recent = |it: &NotReady| it.since.elapsed() < recent;
        let wanted = Self::wanted(&state);
        let failing = not_ready
            .iter()
            .filter(|(it, its)| wanted.contains(it) && is_recent(its));
        let failing: Vec<_> = failing.collect();
        let is_settled = no_check_runs.is_some()
            && pending.is_empty()
            && !failing.iter().any(|(_, its)| its.tries_again);
        let failed = failing
            .iter()
            .map(|(wanted, its)| format!("{}: {}", name_of(&wanted.id), its.why));
        let known: BTreeSet<_> = failing.iter().map(|(wanted, _)| &wanted.id).collect();
        let waiting = pending.iter().filter(|id| !known.contains(id));
        let waiting =
            waiting.map(|id| format!("{}: it's still being fetched or checked", name_of(id)));
        Some(Readiness {
            is_settled,
            not_ready: failed.chain(waiting).collect(),
        })
    }

    fn forget_those_gone(&self, state: &State) -> Result<(), WorkerError> {
        let stays = |id: &str, installation: &Option<String>| {
            state.extensions.contains_key(id) && *installation == state.installation(id)
        };
        self.change_records(|records| {
            records.retain(|id, it| stays(id, &it.installation));
        })?;
        let mut checks = self.0.installed_extensions.checks.lock().unwrap();
        checks.retain(|id, (installation, _)| state.has_on(id) && stays(id, installation));
        drop(checks);
        self.tell_extensions();
        Ok(())
    }

    fn change_records(&self, change: impl FnOnce(&mut Records)) -> Result<(), WorkerError> {
        let mut records = self.0.installed_extensions.records.lock().unwrap();
        let mut new = records.clone();
        change(&mut new);
        if new == *records {
            return Ok(());
        }
        self.worker().set_setting(HERE, &new)?;
        *records = new;
        Ok(())
    }

    pub(in crate::local_device) fn keep_until_fetched(&self, before: &State, now: &State) {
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
        let there = self.0.installed_extensions.there();
        self.set_info(|info| info.extensions.checked = Some(there));
    }

    fn is_checked(&self, id: &str, check: Check) {
        let check = (self.state().installation(id), check);
        let mut checks = self.0.installed_extensions.checks.lock().unwrap();
        checks.insert(id.to_owned(), check);
        drop(checks);
        self.tell_extensions();
    }

    pub fn extension_there(&self, id: &str) -> Option<ExtensionThere> {
        self.0.installed_extensions.there().remove(id)
    }

    pub async fn check_extension(&self, id: &str, again: bool) {
        let _only_one = self.0.installed_extensions.one_at_a_time.lock().await;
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
        let is_new = self
            .0
            .installed_extensions
            .checked
            .lock()
            .unwrap()
            .insert(wanted.clone());
        if !is_new && !again {
            return;
        }
        self.is_checked(id, Check::Running);
        let checked = self.run_check(&wanted, &package, ours).await;
        let checked = self.finish_check(wanted, package, checked);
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

    fn finish_check(
        &self,
        wanted: Wanted,
        package: Package,
        checked: Result<(Checked, Option<PathBuf>), NotChecked>,
    ) -> Result<(), String> {
        let tries_again = matches!(
            checked,
            Err(NotChecked::NotFetched(_) | NotChecked::Unsure(_))
        );
        let is_missing = match &checked {
            Ok((Checked { works, .. }, _)) => match works {
                Works::Missing { what, .. } => Some(format!("it needs {what}")),
                Works::Ready { .. } | Works::Unknown => None,
            },
            Err(_) => None,
        };
        let checked = match checked {
            Ok(checked) => self.now_works(&wanted, package, checked),
            Err(NotChecked::Failed(why)) => Err(why),
            Err(NotChecked::NotFetched(why)) => {
                self.fetches_again_later(wanted.clone());
                Err(why)
            }
            Err(NotChecked::Unsure(why)) => {
                self.checks_once_sure(wanted.clone());
                Err(why)
            }
        };
        let is_not_ready = checked.as_ref().err().cloned().or(is_missing);
        let is_wanted = Self::wanted(&self.state()).contains(&wanted);
        self.0.installed_extensions.is_ready_or_not(
            &wanted,
            is_not_ready.filter(|_| is_wanted),
            tries_again,
        );
        checked
    }

    fn fetches_again_later(&self, wanted: Wanted) {
        let local_device = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FETCHES_AGAIN_AFTER).await;
            let installed = &local_device.0.installed_extensions;
            installed.checked.lock().unwrap().remove(&wanted);
            installed.changed.notify_one();
        });
    }

    fn checks_once_sure(&self, wanted: Wanted) {
        let mut unsure = self.0.installed_extensions.unsure.lock().unwrap();
        let is_waiting = !unsure.is_empty();
        unsure.insert(wanted);
        drop(unsure);
        if is_waiting {
            return;
        }
        let local_device = self.clone();
        tokio::spawn(async move {
            search_path::is_sure().await;
            let installed = &local_device.0.installed_extensions;
            let unsure = std::mem::take(&mut *installed.unsure.lock().unwrap());
            let mut checked = installed.checked.lock().unwrap();
            checked.retain(|it| !unsure.contains(it));
            drop(checked);
            installed.changed.notify_one();
        });
    }

    fn now_works(
        &self,
        wanted: &Wanted,
        package: Package,
        (Checked { mut works, reads }, opens): (Checked, Option<PathBuf>),
    ) -> Result<(), String> {
        let state = self.state();
        if !state.has_on(&wanted.id) || state.installation(&wanted.id) != wanted.installation {
            return Ok(());
        }
        super::sanitize_works_locked(&state, &wanted.id, &mut works);
        let works = group_access_fix::with_group_access_fix(works);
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

    async fn hear_if_it_works(&self, id: &str, mut works: Works) {
        let state = self.state();
        let Some(record) = state
            .has_on(id)
            .then(|| self.0.installed_extensions.record(&state, id))
            .flatten()
        else {
            return;
        };
        let declares_check = ours_in(&record.package.manifest).is_ok_and(|ours| ours.server.check);
        if !declares_check {
            return;
        }
        super::sanitize_works_locked(&state, id, &mut works);
        let locked = works
            .locked()
            .filter(|path| super::may_open_locked(&state, id, path))
            .map(Path::to_owned);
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

    pub(in crate::local_device) async fn works_here(&self, id: &str) -> Result<(), String> {
        self.check_extension(id, true).await;
        let state = self.state();
        let name = name_of(id);
        let record = self
            .0
            .installed_extensions
            .record(&state, id)
            .filter(|_| state.has_on(id));
        match record.map(|it| it.works) {
            Some(works) if works.is_ready() => Ok(()),
            Some(Works::Missing { what, .. }) => Err(format!("{name} needs {what} there")),
            _ => Err(format!("{name} doesn't work there")),
        }
    }
}

#[cfg(test)]
pub(in crate::local_device) mod tests {
    use super::*;
    use meh_proto::extension::{Fix, InstalledExtension, Lack};
    use serde_json::json;

    pub fn state_with_an_unchecked_extension() -> State {
        let manifest = json!({
            "name": "toy", "description": "A toy", "homepage": "https://toy.dev",
            "extensions": {"tools.meh": {"api": 11, "name": "Toy", "server": {"check": true}}},
        });
        let mut package = Package::new(manifest.to_string(), "");
        let servers = json!({"mcpServers": {"toy": {"command": "toy"}}}).to_string();
        package.files.insert("mcp.json".to_owned(), servers.into());
        let its = InstalledExtension::without_files(&package).with_files_of(&package);
        let mut state = State::default();
        state.extensions.insert("own:toy".to_owned(), its);
        state
    }

    impl LocalDevice {
        pub fn has_checked_its_extensions(&self, why_not: Option<&str>, tries_again: bool) {
            let state = self.state();
            let installed = &self.0.installed_extensions;
            let mut all = self.unchecked(&state);
            all.extend(installed.checked.lock().unwrap().iter().cloned());
            assert!(!all.is_empty(), "there's nothing to check");
            for wanted in all {
                let why_not = why_not.map(str::to_owned);
                installed.is_ready_or_not(&wanted, why_not, tries_again);
                installed.checked.lock().unwrap().insert(wanted);
            }
            self.0.permission_outcomes.notify_one();
        }

        pub fn has_checked_but_cant_save_it(&self) {
            let state = self.state();
            for wanted in self.unchecked(&state) {
                let (package, _) = kept(&state, &wanted.id).unwrap();
                let works = Checked {
                    works: Works::READY,
                    reads: vec![],
                };
                self.worker().while_the_disk_is_full(|| {
                    let finished = self.finish_check(wanted.clone(), package, Ok((works, None)));
                    assert!(finished.is_err());
                });
                let installed = &self.0.installed_extensions;
                installed.checked.lock().unwrap().insert(wanted);
            }
            self.0.permission_outcomes.notify_one();
        }
    }

    #[tokio::test]
    async fn what_failed_before_it_was_turned_off_says_nothing_of_a_new_try() {
        let folder = meh_testing::TestDir::new();
        let device = crate::test_worker::local_device(&folder);
        let is_on = state_with_an_unchecked_extension();
        let wanted = LocalDevice::wanted(&is_on).pop_first().unwrap();
        let (package, _) = kept(&is_on, &wanted.id).unwrap();
        for ends_while_its_off in [false, true] {
            device.set_state(is_on.clone());
            if !ends_while_its_off {
                device.has_checked_its_extensions(Some("it broke"), false);
            }
            device.set_state(State::default());
            if ends_while_its_off {
                let failed = Err(NotChecked::Failed("it broke".to_owned()));
                let finished = device.finish_check(wanted.clone(), package.clone(), failed);
                assert!(finished.is_err());
            }
            device.set_state(is_on.clone());
            let readiness = device.readiness(Duration::from_secs(60)).unwrap();
            let waits = ["toy: it's still being fetched or checked"];
            assert_eq!(readiness.not_ready, waits);
        }
    }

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
