use super::{
    Held, Inner, LocalDevice,
    accounts::Place,
    sandboxes::{ANOTHER_ACCOUNT, signs_in_apart},
};
use crate::{
    habitat::delete,
    install::kept_as,
    log_error, now_ms,
    runner::{SignInSpec, TerminalSpec},
    search_path,
};
use meh_daemon_common::{formatting::error_string, native_agents::uses_adapter};
use meh_link::{
    api::{
        FoundAccount,
        profiles::Began,
        worker_commands::{BeginAgentSignIn, terminal_of_sign_in},
    },
    habitat::HabitatKind,
    shared::Profile,
};
use meh_proto::{
    id::ProfileId,
    profile::{Account, Harness},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::OnceCell;

pub(super) const KEPT: &str = "signing_in";
const MOST_OPEN: usize = 8;
const MOST_ANSWERS_KEPT: usize = 16;
const CLOSES_AFTER: Duration = Duration::from_secs(35 * 60);
const ISNT_OPEN: &str = "that sign-in is no longer active";

pub(super) type Begun = BTreeMap<u64, Arc<OnceCell<Result<Began, String>>>>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SigningIn {
    id: u64,
    harness: Harness,
    profile: ProfileId,
    folder: Option<PathBuf>,
    for_sandboxes: bool,
    at_ms: u64,
    is: Is,
    is_told: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mark: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Is {
    Opening,
    Open,
    Checking,
    SignedIn,
    Nobody,
    NotKept(String),
}

impl SigningIn {
    fn is_at(&self, place: &Place) -> bool {
        !self.for_sandboxes
            && place.harness == self.harness
            && place.folder == self.folder
            && !place.as_it_is
    }

    pub(super) fn is_under_way_in(&self, folder: &Path) -> bool {
        matches!(self.is, Is::Opening | Is::Open | Is::Checking)
            && self.folder.as_deref() == Some(folder)
    }
}

fn is_named_for(harness: Harness, place: &Place) -> bool {
    let name = place.folder.as_deref().and_then(Path::file_name);
    let name = name.and_then(OsStr::to_str);
    let made_at = name.and_then(|name| name.strip_prefix(&*kept_as(harness))?.strip_prefix('-'));
    made_at.is_some_and(|at| at.parse::<u64>().is_ok())
}

fn is_wanted(held: &Held, profile: ProfileId, found: &FoundAccount) -> bool {
    let is_its = |its: &Profile| its.harness == found.harness && its.account.is(&found.account);
    let mut all = held.settings.state().profiles.values();
    match held.settings.state().profiles.get(&profile) {
        Some(its) => is_its(its),
        None => matches!(found.account, Account::Subscription { .. }) && !all.any(is_its),
    }
}

impl LocalDevice {
    pub(super) fn is_signing_in(&self, harness: Harness) -> bool {
        self.is_signing_in_to(&self.0.held.lock().unwrap(), harness)
    }

    pub(super) fn is_signing_in_to(&self, held: &Held, harness: Harness) -> bool {
        let mut its = held.signing_in.iter().filter(|its| its.harness == harness);
        its.any(|its| match its.is {
            Is::SignedIn => !its.is_told,
            _ => self.is_going_on(its),
        })
    }

    fn is_going_on(&self, its: &SigningIn) -> bool {
        let terminal = terminal_of_sign_in(its.id);
        match its.is {
            Is::Opening | Is::Checking => true,
            Is::Open => {
                self.0.runtime.is_terminal_open(&terminal)
                    || self.0.runtime.has_terminal_succeeded(&terminal)
            }
            Is::SignedIn | Is::Nobody | Is::NotKept(_) => false,
        }
    }

    fn is_at_its_terminal(&self, its: &SigningIn) -> bool {
        let is_open = || {
            let terminal = terminal_of_sign_in(its.id);
            self.0.runtime.is_terminal_open(&terminal)
        };
        its.is == Is::Opening || its.is == Is::Open && is_open()
    }

    fn has_ended(&self, its: &SigningIn) -> Option<Is> {
        let terminal = terminal_of_sign_in(its.id);
        let is_open = self.0.runtime.is_terminal_open(&terminal);
        if self.0.runtime.take_terminal_success(&terminal) {
            return Some(Is::SignedIn);
        }
        (!is_open).then_some(Is::Nobody)
    }

    fn keeps_sign_ins(&self, held: &Held) {
        let kept = self.0.worker.set_setting(KEPT, &held.signing_in);
        log_error("couldn't save who's signing in", kept);
    }

    pub(super) fn how_sign_ins_ended(
        &self,
        held: &mut Held,
        looked_at: &[Place],
    ) -> Vec<(Harness, Option<PathBuf>)> {
        let mut signed_in = vec![];
        let mut has_changed = false;
        let open = held.signing_in.iter_mut().filter(|its| its.is == Is::Open);
        for its in open.filter(|its| looked_at.iter().any(|place| its.is_at(place))) {
            let Some(ended) = self.has_ended(its) else {
                continue;
            };
            if ended == Is::SignedIn {
                signed_in.push((its.harness, its.folder.clone()));
            }
            (its.is, has_changed) = (ended, true);
        }
        if has_changed {
            self.keeps_sign_ins(held);
        }
        signed_in
    }

    pub(super) fn takes_sign_ins_for_sandboxes(&self, held: &mut Held) {
        if !held.settings.have_been_heard() {
            return;
        }
        self.takes_what_can_be_read(held);
        let to_check = held.signing_in.iter().filter(|its| its.is == Is::Checking);
        let to_check: Vec<_> = to_check.map(|its| its.id).collect();
        for id in to_check {
            if held.checking.insert(id) {
                tokio::spawn(self.clone().checks(id));
            }
        }
    }

    async fn checks(self, id: u64) {
        let whose = self.asks_whose(id).await;
        let mut held = self.0.held.lock().unwrap();
        held.checking.remove(&id);
        let mut all = held.signing_in.iter();
        let its = all.find(|its| its.id == id && its.is == Is::Checking);
        if let Some(its) = its.cloned() {
            let is_now = self.keeps_if_its_whose(&mut held, &its, whose);
            if let Some(folder) = &its.folder {
                log_error("couldn't delete where someone signed in", delete(folder));
            }
            let mut all = held.signing_in.iter_mut();
            if let Some(its) = all.find(|its| its.id == id) {
                its.is = is_now;
            }
            self.keeps_sign_ins(&held);
            self.match_up(&mut held);
        }
        drop(held);
        self.0.has_checked.notify_waiters();
    }

    fn keeps_if_its_whose(
        &self,
        held: &mut Held,
        its: &SigningIn,
        whose: Result<Option<Account>, String>,
    ) -> Is {
        let kept = || {
            let folder = its.folder.as_ref().ok_or(ISNT_OPEN)?;
            held.settings
                .state()
                .still_brings(its.harness, its.mark.as_deref())?;
            let profile = held.settings.state().profile(its.profile)?;
            match whose? {
                Some(found) if found.is_exactly(&profile.account) => {
                    self.keeps_one(&held.described, its.profile, profile, folder)
                }
                _ => Err(ANOTHER_ACCOUNT.to_owned()),
            }
        };
        match kept() {
            Ok(()) => {
                held.refused_in_sandboxes.remove(&its.profile);
                Is::SignedIn
            }
            Err(why) => {
                meh_telemetry::report!(why, "couldn't keep a sign-in for sandboxes");
                Is::NotKept(why)
            }
        }
    }

    async fn asks_whose(&self, id: u64) -> Result<Option<Account>, String> {
        let (harness, sign_in) = {
            let held = self.0.held.lock().unwrap();
            let its = held.signing_in.iter().find(|its| its.id == id);
            let its = its.ok_or(ISNT_OPEN)?;
            held.settings
                .state()
                .still_brings(its.harness, its.mark.as_deref())?;
            let sign_in = SignInSpec {
                home: its.folder.clone(),
                kept_in: its.folder.clone(),
                who: Some(held.settings.state().profile(its.profile)?.account.clone()),
                on_plan: true,
                ..SignInSpec::default()
            };
            (its.harness, sign_in)
        };
        let (found, _) = self.0.catalog.inspect(harness, &sign_in).await?;
        Ok(found)
    }

    async fn is_done_checking(&self, id: u64) {
        loop {
            let checked = self.0.has_checked.notified();
            let is_checking = {
                let held = self.0.held.lock().unwrap();
                let mut all = held.signing_in.iter();
                all.any(|its| its.id == id && its.is == Is::Checking)
            };
            match is_checking {
                true => checked.await,
                false => return,
            }
        }
    }

    fn takes_what_can_be_read(&self, held: &mut Held) {
        let mut has_changed = false;
        for its in held.signing_in.iter_mut().filter(|its| its.is == Is::Open) {
            let Some(folder) = its.folder.as_ref().filter(|_| its.for_sandboxes) else {
                continue;
            };
            let Some(mut ended) = self.has_ended(its) else {
                continue;
            };
            if ended == Is::SignedIn && uses_adapter(its.harness) {
                (its.is, has_changed) = (Is::Checking, true);
                continue;
            }
            if ended == Is::SignedIn {
                let profile = held.settings.state().profiles.get(&its.profile);
                let kept = profile.map(|profile| self.takes_one(its.profile, profile, folder));
                ended = match kept {
                    None => Is::Nobody,
                    Some(Ok(())) => {
                        held.refused_in_sandboxes.remove(&its.profile);
                        Is::SignedIn
                    }
                    Some(Err(why)) => {
                        meh_telemetry::report!(why, "couldn't keep a sign-in for sandboxes");
                        Is::NotKept(why)
                    }
                };
            }
            log_error("couldn't delete where someone signed in", delete(folder));
            (its.is, has_changed) = (ended, true);
        }
        if has_changed {
            self.keeps_sign_ins(held);
        }
    }

    pub(super) async fn begin_agent_sign_in(
        &self,
        asked: BeginAgentSignIn,
    ) -> Result<Began, String> {
        let begun = {
            let mut held = self.0.held.lock().unwrap();
            let begun = held.begun.entry(asked.id).or_default().clone();
            while held.begun.len() > MOST_ANSWERS_KEPT {
                held.begun.pop_first();
            }
            begun
        };
        begun.get_or_init(|| self.begins(asked)).await.clone()
    }

    async fn begins(&self, asked: BeginAgentSignIn) -> Result<Began, String> {
        let BeginAgentSignIn {
            id,
            harness,
            profile,
            habitat,
            mark,
        } = asked;
        let mark = mark.or_else(|| self.state().mark_of_agent(harness));
        if self.was_open_before_a_restart(id) {
            return Ok(Began::Opened);
        }
        self.is_a_profile_for(profile, harness)?;
        let agents = self.0.catalog.agents();
        let is_new = agents.is_some_and(|agents| !agents.installed.contains(&harness));
        self.need_agent(harness).await?;
        let for_sandboxes = {
            let held = self.0.held.lock().unwrap();
            let its = held.settings.state().profiles.get(&profile);
            habitat == Some(HabitatKind::Sandbox)
                && its.is_some_and(|its| signs_in_apart(held.settings.state(), its))
        };
        if is_new && !for_sandboxes {
            let found = self.look_for_accounts().await;
            let held = self.0.held.lock().unwrap();
            held.settings
                .state()
                .still_brings(harness, mark.as_deref())?;
            let mut its = found.into_iter().filter(|its| its.harness == harness);
            if let Some(found) = its.find(|its| is_wanted(&held, profile, its)) {
                return Ok(Began::SignedIn { found });
            }
        }
        let folder = self.takes_a_place(id, harness, profile, for_sandboxes, mark)?;
        let opened = self
            .opens_sign_in(id, harness, folder.as_deref(), for_sandboxes)
            .await;
        if let Err(error) = opened {
            self.forgets_sign_in(id);
            return Err(error);
        }
        let mut held = self.0.held.lock().unwrap();
        let mut its = held.signing_in.iter_mut();
        if let Some(its) = its.find(|its| its.id == id) {
            its.is = Is::Open;
        }
        self.keeps_sign_ins(&held);
        Ok(Began::Opened)
    }

    fn is_a_profile_for(&self, profile: ProfileId, harness: Harness) -> Result<(), String> {
        let held = self.0.held.lock().unwrap();
        match held.settings.state().profiles.get(&profile) {
            Some(its) if its.harness != harness => Err(its.is_not_for(harness)),
            _ => Ok(()),
        }
    }

    fn was_open_before_a_restart(&self, id: u64) -> bool {
        let held = self.0.held.lock().unwrap();
        let mut all = held.signing_in.iter();
        all.any(|its| its.id == id && its.is != Is::Opening)
    }

    fn where_to_sign_in(&self, held: &Held, harness: Harness, profile: ProfileId) -> Option<Place> {
        let the_usual = Place::usual(harness, &self.0.home.accounts());
        let its = held.settings.state().profiles.get(&profile);
        let is_own = |place: &&Place| its.is_some_and(|its| place.is_for(its));
        if let Some(own) = held.places.iter().find(is_own) {
            return Some(own.clone());
        }
        let is_usual = |place: &&Place| place.is_same(&the_usual);
        if held.described.accounts(harness).has_one_account_a_device() {
            return held.places.iter().find(is_usual).cloned();
        }
        let is_in_use = |place: &Place| {
            let mut all = held.signing_in.iter().filter(|its| its.is_at(place));
            all.any(|its| its.is == Is::SignedIn || self.is_going_on(its))
        };
        let is_kept = |place: &Place| {
            let sign = held.described.accounts(harness);
            let sign = sign.sign_of_a_sign_in(place.folder.as_deref());
            !place.is_same(&the_usual) && sign.is_kept
        };
        let is_free = |place: &&Place| {
            let is_empty = place.harness == harness && place.account.is_none() && !place.as_it_is;
            let is_to_sign_in = is_usual(place) || is_named_for(harness, place);
            is_empty && is_to_sign_in && !is_in_use(place) && !is_kept(place)
        };
        let free: Vec<_> = held.places.iter().filter(is_free).collect();
        let usual = free.iter().copied().find(is_usual);
        usual.or(free.first().copied()).cloned()
    }

    fn takes_a_place(
        &self,
        id: u64,
        harness: Harness,
        profile: ProfileId,
        for_sandboxes: bool,
        mark: Option<String>,
    ) -> Result<Option<PathBuf>, String> {
        let mut held = self.0.held.lock().unwrap();
        held.settings
            .state()
            .still_brings(harness, mark.as_deref())?;
        self.lets_go_of_sign_ins(&mut held, |its| its.profile == profile);
        let has_one = held.described.accounts(harness).has_one_account_a_device();
        if has_one && !for_sandboxes {
            let is_its = |its: &SigningIn| its.harness == harness && !its.for_sandboxes;
            let mut all = held.signing_in.iter().filter(|its| is_its(its));
            if all.any(|its| self.is_at_its_terminal(its)) {
                let name = harness.name();
                return Err(format!("someone is signing in to {name} on it already"));
            }
            self.lets_go_of_sign_ins(&mut held, is_its);
        }
        let all = held.signing_in.iter();
        if all.filter(|its| self.is_going_on(its)).count() >= MOST_OPEN {
            return Err("too many sign-ins are open on it. Finish one first".to_owned());
        }
        let folder = if for_sandboxes {
            Some(self.new_sign_in_for_sandboxes(&terminal_of_sign_in(id)))
        } else if let Some(place) = self.where_to_sign_in(&held, harness, profile) {
            place.folder
        } else {
            let name = format!("{}-{}", kept_as(harness), now_ms());
            let folder = self.0.home.accounts().join(name);
            std::fs::create_dir_all(&folder).map_err(error_string)?;
            held.places.push(Place::new(harness, Some(folder.clone())));
            let saved = self.0.worker.set_setting("places", &held.places);
            saved.map_err(error_string)?;
            Some(folder)
        };
        let its = SigningIn {
            id,
            harness,
            profile,
            folder: folder.clone(),
            for_sandboxes,
            at_ms: now_ms(),
            is: Is::Opening,
            is_told: false,
            mark,
        };
        tokio::spawn(closes_in_the_end(Arc::downgrade(&self.0), id, CLOSES_AFTER));
        held.signing_in.push(its);
        self.keeps_sign_ins(&held);
        Ok(folder)
    }

    async fn opens_sign_in(
        &self,
        id: u64,
        harness: Harness,
        folder: Option<&Path>,
        for_sandboxes: bool,
    ) -> Result<(), String> {
        let (command, mut environment) = match folder {
            Some(folder) if for_sandboxes => self.signs_in_for_sandboxes(harness, folder)?,
            folder => self.0.catalog.sign_in(harness, folder)?,
        };
        environment.extend(search_path::latest());
        let removed_env = self.0.catalog.cleared_env(harness);
        let spec = TerminalSpec {
            id: terminal_of_sign_in(id),
            command,
            folder: self.0.user.clone(),
            environment,
            removed_env,
        };
        self.0.runtime.start_terminal(spec).await
    }

    fn lets_go_of_sign_ins(&self, held: &mut Held, which: impl Fn(&SigningIn) -> bool) {
        let gone: Vec<_> = held.signing_in.extract_if(.., |its| which(its)).collect();
        for its in &gone {
            let terminal = terminal_of_sign_in(its.id);
            self.0.runtime.close_terminal(&terminal);
            self.0.runtime.take_terminal_success(&terminal);
            if let Some(folder) = its.folder.as_ref().filter(|_| its.for_sandboxes) {
                log_error("couldn't delete where someone signed in", delete(folder));
            }
        }
        if !gone.is_empty() {
            self.keeps_sign_ins(held);
            self.0.has_checked.notify_waiters();
        }
    }

    pub(super) fn gives_up_a_sign_in(&self, terminal: &str) {
        let mut held = self.0.held.lock().unwrap();
        self.lets_go_of_sign_ins(&mut held, |its| {
            let is_kept_later = its.for_sandboxes && matches!(its.is, Is::Open | Is::Checking);
            is_kept_later && terminal_of_sign_in(its.id) == terminal
        });
    }

    pub(super) fn forgets_sign_in(&self, id: u64) {
        let mut held = self.0.held.lock().unwrap();
        self.lets_go_of_sign_ins(&mut held, |its| its.id == id);
    }

    pub(super) fn takes_up_sign_ins(&self) {
        let mut held = self.0.held.lock().unwrap();
        let is_lost = |its: &SigningIn| its.is == Is::Opening;
        self.lets_go_of_sign_ins(&mut held, is_lost);
        for its in &held.signing_in {
            let been = Duration::from_millis(now_ms().saturating_sub(its.at_ms));
            let left = CLOSES_AFTER.saturating_sub(been);
            tokio::spawn(closes_in_the_end(Arc::downgrade(&self.0), its.id, left));
        }
    }

    fn is_from_the_same(&self, held: &mut Held, id: u64) -> Result<(), String> {
        let its = held.signing_in.iter().find(|its| its.id == id);
        let its = its.ok_or(ISNT_OPEN)?;
        let is_the_same = held
            .settings
            .state()
            .still_brings(its.harness, its.mark.as_deref());
        if is_the_same.is_err() {
            self.lets_go_of_sign_ins(held, |its| its.id == id);
        }
        is_the_same
    }

    pub(super) async fn who_signed_in(&self, id: u64) -> Result<Option<FoundAccount>, String> {
        let terminal = terminal_of_sign_in(id);
        if self.0.runtime.is_terminal_open(&terminal) {
            return Err("that sign-in hasn't ended".to_owned());
        }
        let (place, has_succeeded) = {
            let mut held = self.0.held.lock().unwrap();
            self.takes_sign_ins_for_sandboxes(&mut held);
            self.match_up(&mut held);
            self.is_from_the_same(&mut held, id)?;
            let mut all = held.signing_in.iter();
            let its = all.find(|its| its.id == id).ok_or(ISNT_OPEN)?;
            let succeeded = self.0.runtime.has_terminal_succeeded(&terminal);
            let place = held.places.iter().find(|place| its.is_at(place));
            (place.cloned(), its.is == Is::SignedIn || succeeded)
        };
        self.is_done_checking(id).await;
        let found = match place {
            Some(mut place) if has_succeeded => {
                let harness = place.harness;
                self.asks_who(&mut place).await.map_err(|error| {
                    format!("couldn't ask {} who signed in: {error}", harness.name())
                })?;
                self.brings_memories([&place]);
                let mut held = self.0.held.lock().unwrap();
                self.is_from_the_same(&mut held, id)?;
                self.saw(&mut held, vec![place], BTreeSet::from([harness]))
                    .pop()
            }
            Some(place) => {
                self.look_at(vec![place]).await;
                None
            }
            None => None,
        };
        let mut held = self.0.held.lock().unwrap();
        self.is_from_the_same(&mut held, id)?;
        let Held {
            signing_in,
            settings,
            ..
        } = &mut *held;
        let mut all = signing_in.iter_mut();
        let its = all.find(|its| its.id == id).ok_or(ISNT_OPEN)?;
        its.is_told = true;
        let answer = match &its.is {
            Is::SignedIn => {
                let kept = settings.state().profiles.get(&its.profile);
                let kept = kept.filter(|_| its.for_sandboxes);
                Ok(found.or(kept.map(|profile| FoundAccount {
                    harness: profile.harness,
                    account: profile.account.clone(),
                    models: vec![],
                })))
            }
            Is::NotKept(why) => Err(why.clone()),
            Is::Opening | Is::Open | Is::Checking | Is::Nobody => Ok(None),
        };
        self.keeps_sign_ins(&held);
        answer
    }
}

async fn closes_in_the_end(local_device: Weak<Inner>, id: u64, after: Duration) {
    tokio::time::sleep(after).await;
    if let Some(inner) = local_device.upgrade() {
        LocalDevice(inner).forgets_sign_in(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use meh_link::{api::TerminalAction, shared::State};
    use meh_proto::profile::Account;

    const CLAUDE: Harness = Harness::IN_MEH[0];

    fn person(email: &str) -> Account {
        Account::Subscription {
            email: Some(email.into()),
            plan: None,
            organization: None,
        }
    }

    fn has(local_device: &LocalDevice, id: ProfileId) {
        let profile = Profile {
            name: "Dana".into(),
            harness: CLAUDE,
            account: person("dana@acme.dev"),
            group: None,
        };
        let mut state = State::default();
        state.profiles.insert(id, profile);
        local_device.set_state(state);
    }

    fn signs_in(local_device: &LocalDevice, folder: Option<PathBuf>, profile: ProfileId, is: Is) {
        let mut held = local_device.0.held.lock().unwrap();
        held.signing_in = vec![SigningIn {
            id: 1,
            harness: CLAUDE,
            profile,
            folder,
            for_sandboxes: false,
            at_ms: now_ms(),
            is,
            is_told: false,
            mark: None,
        }]
        .into();
        local_device.keeps_sign_ins(&held);
    }

    fn signs_in_for_sandboxes(
        local_device: &LocalDevice,
        folder: Option<PathBuf>,
        profile: ProfileId,
        is: Is,
    ) {
        signs_in(local_device, folder, profile, is);
        local_device.0.held.lock().unwrap().signing_in[0].for_sandboxes = true;
    }

    #[tokio::test]
    async fn who_signed_in_is_only_said_of_a_sign_in_that_ended_well() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        has(&local_device, id);
        let who = async || local_device.who_signed_in(1).await;
        assert_eq!(who().await, Err(ISNT_OPEN.to_owned()));

        signs_in_for_sandboxes(&local_device, None, id, Is::SignedIn);
        assert!(local_device.is_signing_in(CLAUDE));
        let found = who().await.unwrap().unwrap();
        assert_eq!(found.account, person("dana@acme.dev"));
        assert!(!local_device.is_signing_in(CLAUDE), "it has been told");
        assert_eq!(who().await, Ok(Some(found)), "also when it's asked again");

        let another = "that isn't the account it had".to_owned();
        signs_in_for_sandboxes(&local_device, None, id, Is::NotKept(another.clone()));
        assert_eq!(who().await, Err(another));

        for begins in [signs_in, signs_in_for_sandboxes] {
            begins(&local_device, Some(folder.join("empty")), id, Is::Open);
            assert_eq!(who().await, Ok(None), "its terminal just closed");
        }
        signs_in_for_sandboxes(&local_device, None, id, Is::SignedIn);
        local_device.set_state(State::default());
        assert_eq!(who().await, Ok(None), "its profile was removed");
    }

    #[tokio::test]
    async fn who_was_there_before_isnt_taken_for_who_signed_in() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let own = folder.join("claude-1");
        let mut place = Place::new(CLAUDE, Some(own.clone()));
        place.account = Some(person("dana@acme.dev"));
        local_device.0.held.lock().unwrap().places = vec![place].into();
        signs_in(
            &local_device,
            Some(own),
            ProfileId::made_at(1),
            Is::SignedIn,
        );
        let why = local_device.who_signed_in(1).await.unwrap_err();
        assert!(why.contains("couldn't ask"), "{why}");
    }

    #[tokio::test]
    async fn one_thats_still_opening_hasnt_ended() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let own = folder.join("claude-1");
        let place = Place::new(CLAUDE, Some(own.clone()));
        std::fs::create_dir_all(&own).unwrap();
        for begins in [signs_in, signs_in_for_sandboxes] {
            begins(
                &local_device,
                Some(own.clone()),
                ProfileId::made_at(1),
                Is::Opening,
            );
            local_device.look_at(vec![place.clone()]).await;
            assert_eq!(
                local_device.0.held.lock().unwrap().signing_in[0].is,
                Is::Opening
            );
            assert!(local_device.is_signing_in(CLAUDE) && own.exists());
        }
    }

    #[tokio::test]
    async fn a_restart_keeps_the_sign_ins_that_were_open() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let ids = |local_device: &LocalDevice| -> Vec<u64> {
            let held = local_device.0.held.lock().unwrap();
            held.signing_in.iter().map(|its| its.id).collect()
        };
        signs_in(&local_device, None, id, Is::Open);
        let again = test_worker::restart_local_device(&local_device);
        assert_eq!(ids(&again), [1]);
        let asked = BeginAgentSignIn {
            id: 1,
            harness: CLAUDE,
            profile: id,
            habitat: None,
            mark: None,
        };
        let begun = again.begin_agent_sign_in(asked).await;
        assert_eq!(begun, Ok(Began::Opened), "it isn't opened twice");
        again.forgets_sign_in(1);
        assert_eq!(ids(&test_worker::restart_local_device(&again)), [0; 0]);

        signs_in(&local_device, None, id, Is::Opening);
        assert_eq!(
            ids(&test_worker::restart_local_device(&local_device)),
            [0; 0],
            "never opened"
        );
    }

    #[tokio::test]
    async fn one_for_sandboxes_waits_until_a_restarted_device_knows_its_profiles() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let own = folder.join("signs-in");
        std::fs::create_dir_all(&own).unwrap();
        let is = |local_device: &LocalDevice| {
            local_device.0.held.lock().unwrap().signing_in[0].is.clone()
        };
        for was in [Is::Open, Is::Checking] {
            std::fs::create_dir_all(&own).unwrap();
            signs_in_for_sandboxes(&local_device, Some(own.clone()), id, was.clone());
            local_device.keeps_sign_ins(&local_device.0.held.lock().unwrap());
            let again = test_worker::restart_local_device(&local_device);
            again.look_at(vec![]).await;
            assert_eq!(is(&again), was);
            assert!(own.exists(), "{was:?}");
            has(&again, id);
            again.is_done_checking(1).await;
            assert_ne!(is(&again), was);
            assert!(!own.exists(), "{was:?}");
        }
    }

    #[tokio::test]
    async fn one_thats_given_up_while_its_checked_isnt_kept() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        has(&local_device, id);
        let own = folder.join("signs-in");
        std::fs::create_dir_all(&own).unwrap();
        signs_in_for_sandboxes(&local_device, Some(own.clone()), id, Is::Checking);
        let close = |of: u64| local_device.terminal(terminal_of_sign_in(of), TerminalAction::Close);
        close(2).await.unwrap();
        assert!(own.exists() && local_device.is_signing_in(CLAUDE));
        close(1).await.unwrap();
        assert!(!own.exists() && !local_device.is_signing_in(CLAUDE));
        local_device.is_done_checking(1).await;
        assert_eq!(
            local_device.who_signed_in(1).await,
            Err(ISNT_OPEN.to_owned())
        );
    }

    #[test]
    fn a_sign_in_isnt_answered_with_another_way_to_pay_that_was_there() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let is_wanted = |account: Account| {
            let found = FoundAccount {
                harness: CLAUDE,
                account,
                models: vec![],
            };
            is_wanted(&local_device.0.held.lock().unwrap(), id, &found)
        };
        assert!(is_wanted(person("dana@acme.dev")));
        assert!(!is_wanted(Account::on_device("bedrock")));
        has(&local_device, id);
        assert!(!is_wanted(person("sam@client.co")));
        let mut state = local_device.state();
        let mut profile = state.profiles[&id].clone();
        profile.account = Account::on_device("bedrock");
        state.profiles.insert(id, profile);
        local_device.set_state(state);
        assert!(is_wanted(Account::on_device("bedrock")), "it's its own");
    }

    #[test]
    fn an_empty_folder_is_used_again_and_nobody_elses() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let accounts = local_device.0.home.accounts();
        let at = |name: &str| Place::new(CLAUDE, Some(accounts.join(name)));
        let is = |name: &str, change: fn(&mut Place)| {
            let mut place = at(name);
            change(&mut place);
            place
        };
        let sams = |its: &mut Place| its.account = Some(person("sam@client.co"));
        let danas = |its: &mut Place| its.account = Some(person("dana@acme.dev"));
        local_device.0.held.lock().unwrap().places = vec![
            is("claude-1", sams),
            at("cloud-acme-2"),
            is("claude-3", |its| its.as_it_is = true),
            at("claude-4"),
            at("claude-5"),
        ]
        .into();
        let id = ProfileId::made_at(1);
        let goes_to = || {
            let held = local_device.0.held.lock().unwrap();
            let place = local_device.where_to_sign_in(&held, CLAUDE, id)?;
            let name = place.folder?.file_name()?.to_owned();
            Some(name.into_string().unwrap())
        };
        assert_eq!(goes_to().as_deref(), Some("claude-4"));
        for (is, then) in [
            (Is::Opening, "claude-5"),
            (Is::SignedIn, "claude-5"),
            (Is::Nobody, "claude-4"),
            (Is::Open, "claude-4"),
        ] {
            signs_in(&local_device, at("claude-4").folder, id, is.clone());
            assert_eq!(goes_to().as_deref(), Some(then), "{is:?}");
        }
        local_device.0.held.lock().unwrap().places.truncate(3);
        assert_eq!(goes_to(), None);

        let mut held = local_device.0.held.lock().unwrap();
        held.places.push(is("claude-6", danas));
        drop(held);
        has(&local_device, id);
        assert_eq!(goes_to().as_deref(), Some("claude-6"), "its own");
    }
}
