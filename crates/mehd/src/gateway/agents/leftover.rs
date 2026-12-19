use super::{Core, Gateway};
use crate::gateway::{Result, base::db::keep, save::Step, shared::devices::others_on_its_computer};
use crate::harness::{AlsoTakes, one_that_takes};
use meh_link::{
    api::{OwnSignIn, WorkerCommand, WorkerInfo, for_worker, order},
    place::{Presence, presence},
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const KIND: &str = "leftover agents";

pub type Leftover = BTreeMap<DeviceId, BTreeMap<Harness, Note>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    was_signed_out: bool,
}

impl Note {
    fn follow(&mut self, own: Option<OwnSignIn>) {
        match own {
            Some(OwnSignIn::Nobody | OwnSignIn::Refused) => self.was_signed_out = true,
            Some(OwnSignIn::WithAProfile) => self.was_signed_out = false,
            Some(OwnSignIn::WithoutAProfile | OwnSignIn::Unknown) | None => {}
        }
    }
}

pub fn handed_over(
    all: &Leftover,
    from: DeviceId,
    to: DeviceId,
) -> Option<BTreeMap<Harness, Note>> {
    let was_signed_out = true;
    let its = all.get(&from).into_iter().flatten();
    let its = its.map(|(of, _)| (*of, Note { was_signed_out }));
    let own = all.get(&to).into_iter().flatten();
    let agents: BTreeMap<_, _> = its.chain(own.map(|(of, note)| (*of, *note))).collect();
    (!agents.is_empty()).then_some(agents)
}

fn has_a_copy_of_mehs_own(info: &WorkerInfo, of: Harness) -> bool {
    let version = info.agents.versions.get(of.name());
    presence(info, of) == Presence::Here && version.is_some_and(|its| !its.is_given)
}

pub fn sets_up(command: &WorkerCommand) -> Option<Harness> {
    match command {
        WorkerCommand::UseAgent(its) => its.on.then_some(its.harness),
        WorkerCommand::SignIn(its) => Some(its.harness),
        WorkerCommand::SetKey(its) => Some(its.harness),
        WorkerCommand::UseAgentPlatform(_) => Some(one_that_takes(AlsoTakes::CloudProject)),
        _ => None,
    }
}

fn is_sure_whose_it_was(info: &WorkerInfo, of: Harness) -> bool {
    let own = own_sign_in(info, of);
    own.is_some_and(|own| !matches!(own, OwnSignIn::WithoutAProfile | OwnSignIn::Unknown))
}

fn own_sign_in(info: &WorkerInfo, of: Harness) -> Option<OwnSignIn> {
    info.agents.own_sign_ins.as_ref()?.get(of.name()).copied()
}

impl Core {
    pub(in crate::gateway) fn agents_of(&self, gone: &[ProfileId]) -> Vec<(DeviceId, Harness)> {
        let mut all = vec![];
        for id in gone {
            let Some(profile) = self.index.state.profiles.get(id) else {
                continue;
            };
            let of = profile.harness;
            let had_it = |info: &WorkerInfo| match own_sign_in(info, of) {
                Some(OwnSignIn::WithoutAProfile) => false,
                Some(OwnSignIn::Refused) => true,
                _ => info.agents.profiles.contains(id),
            };
            let workers = self.index.workers.iter();
            let had = workers.filter(|(_, info)| had_it(info) && has_a_copy_of_mehs_own(info, of));
            all.extend(had.map(|(worker, _)| (*worker, of)));
        }
        all
    }

    pub(in crate::gateway) fn note_leftover(&mut self, agents: Vec<(DeviceId, Harness)>) {
        let is_there = |id: &DeviceId| self.index.state.devices.contains_key(id);
        let there = agents.into_iter().filter(|(worker, _)| is_there(worker));
        for (worker, of) in there.collect::<Vec<_>>() {
            let notes = self.leftover.entry(worker).or_default();
            if notes.contains_key(&of) {
                continue;
            }
            let mut note = Note::default();
            let info = self.index.workers.get(&worker);
            note.follow(info.and_then(|info| own_sign_in(info, of)));
            notes.insert(of, note);
            self.save_leftover(worker);
        }
    }

    pub(in crate::gateway) fn is_set_up_again(&mut self, worker: DeviceId, of: Harness) {
        self.isnt_leftover(worker, of);
        for beside in others_on_its_computer(&self.index, worker) {
            self.isnt_leftover(beside, of);
        }
        self.may_tell_again(worker, of);
    }

    fn may_tell_again(&mut self, worker: DeviceId, of: Harness) {
        let link = self.links.get_mut(worker);
        if let Some(removes) = link.and_then(|link| link.removes.as_mut()) {
            removes.remove(&of);
        }
    }

    fn isnt_leftover(&mut self, worker: DeviceId, of: Harness) {
        let Some(agents) = self.leftover.get_mut(&worker) else {
            return;
        };
        if agents.remove(&of).is_none() {
            return;
        }
        if agents.is_empty() {
            self.leftover.remove(&worker);
        }
        self.save_leftover(worker);
    }

    fn save_leftover(&self, worker: DeviceId) {
        let agents = self.leftover.get(&worker);
        if let Err(error) = self.store.keep(KIND, &worker, agents) {
            meh_telemetry::report!(error, "couldn't save which agents are left over");
        }
    }
}

fn follow_its_sign_ins(
    noted: &BTreeMap<Harness, Note>,
    profiles: &BTreeMap<ProfileId, Profile>,
    before: &WorkerInfo,
    now: &WorkerInfo,
) -> BTreeMap<Harness, Note> {
    let (had, has) = (&before.agents.profiles, &now.agents.profiles);
    let agents_of = |ids: BTreeSet<ProfileId>| -> BTreeSet<Harness> {
        let its = ids.iter().filter_map(|id| profiles.get(id));
        its.map(|profile| profile.harness).collect()
    };
    let (lost, gained) = (agents_of(had - has), agents_of(has - had));
    let is_used_again = |of: Harness, note: &Note| {
        let someone_signed_in =
            note.was_signed_out && own_sign_in(now, of) == Some(OwnSignIn::WithoutAProfile);
        gained.contains(&of) || someone_signed_in
    };
    let mut notes = noted.clone();
    notes.retain(|of, note| !is_used_again(*of, note));
    let is_leftover =
        |of: &Harness| has_a_copy_of_mehs_own(before, *of) && is_sure_whose_it_was(now, *of);
    for of in lost.into_iter().filter(is_leftover) {
        notes.entry(of).or_insert_with(|| {
            let mut note = Note::default();
            note.follow(own_sign_in(before, of));
            note
        });
    }
    for (of, note) in &mut notes {
        note.follow(own_sign_in(now, *of));
    }
    notes
}

pub fn heard(step: &mut Step, worker: DeviceId, now: &WorkerInfo) -> Result<()> {
    let Some(before) = step.index().workers.get(&worker) else {
        return Ok(());
    };
    let noted = step.not_redone().leftover.get(&worker);
    let noted = noted.cloned().unwrap_or_default();
    let profiles = &step.index().state.profiles;
    let notes = follow_its_sign_ins(&noted, profiles, before, now);
    if notes == noted {
        return Ok(());
    }
    let left = (!notes.is_empty()).then_some(notes);
    keep(step.tx(), KIND, &worker, left.as_ref())?;
    step.after(move |_, core| {
        core.leftover.remove(&worker);
        core.leftover.extend(left.map(|left| (worker, left)));
    });
    Ok(())
}

impl Gateway {
    pub(in crate::gateway) fn said_what_it_has(&self, core: &mut Core, worker: DeviceId) {
        if let Some(link) = core.links.get_mut(worker) {
            link.removes.get_or_insert_default();
        }
        self.remove_leftover(core, worker);
    }

    pub(in crate::gateway) fn remove_leftover(&self, core: &mut Core, worker: DeviceId) {
        let agents = core.leftover.get(&worker).cloned().unwrap_or_default();
        for (of, note) in agents {
            let mut profiles = core.index.state.profiles.values();
            let info = core.index.workers.get(&worker);
            let Some(info) = info.filter(|_| profiles.all(|profile| profile.harness != of)) else {
                continue;
            };
            match presence(info, of) {
                Presence::Here if note.was_signed_out && !is_sure_whose_it_was(info, of) => {}
                Presence::Here if has_a_copy_of_mehs_own(info, of) => {
                    self.tell_to_remove(core, worker, of);
                }
                Presence::Here | Presence::Absent => core.isnt_leftover(worker, of),
                Presence::Coming
                | Presence::ComingOrFailed
                | Presence::Failed
                | Presence::Unknown => {}
            }
        }
    }

    fn tell_to_remove(&self, core: &mut Core, worker: DeviceId, of: Harness) {
        let link = core.links.get_mut(worker);
        let Some(removes) = link.and_then(|link| link.removes.as_mut()) else {
            return;
        };
        if !removes.insert(of) {
            return;
        }
        let off = for_worker::UseAgent {
            harness: of,
            on: false,
        };
        let command = WorkerCommand::from(off);
        let what = command.describe().unwrap_or_default();
        let Ok(answer) = core.send(worker, None, order::Worker { command }) else {
            return;
        };
        let what = format!("{what} on {}", core.device_name(worker));
        self.audit(core, self.0.own, &what, false);
        let gateway = self.clone();
        tokio::spawn(async move {
            if let Ok(Ok(_)) = answer.await {
                let mut core = gateway.core();
                core.isnt_leftover(worker, of);
                core.may_tell_again(worker, of);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::Bench;
    use crate::gateway::changes::Op;
    use crate::gateway::{Keep, save::While};
    use meh_link::api::AgentsThere;
    use meh_link::{
        api::{
            AgentFailure, AgentVersion, Hidden, Order, Report, members::ReplaceDevice, order::What,
        },
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::profile::Account;
    use serde_json::Value;
    use tokio::sync::mpsc::UnboundedReceiver;

    const CODEX: Harness = Harness::Codex;

    fn join(gateway: &Gateway, at: u64) -> DeviceId {
        let id = DeviceId::made_at(at);
        let device = Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: format!("gpu-{at}"),
            kind: DeviceKind::Computer,
        };
        gateway.set(Op::Device { device }).unwrap();
        id
    }

    fn add(gateway: &Gateway, at: u64) -> ProfileId {
        let (id, harness) = (ProfileId::made_at(at), CODEX);
        let account = Account::Subscription {
            email: Some(format!("{at}@acme.dev")),
            plan: None,
        };
        let profile = Op::Profile {
            id,
            harness,
            account,
        };
        gateway.set(profile).unwrap();
        id
    }

    fn remove(gateway: &Gateway, id: ProfileId) {
        gateway.set(Op::ProfileGone { id }).unwrap();
    }

    fn has(profiles: &[ProfileId]) -> WorkerInfo {
        let version = AgentVersion {
            version: "0.200.0".into(),
            ..AgentVersion::default()
        };
        WorkerInfo {
            agents: AgentsThere {
                installed: vec![CODEX.name().into()],
                installing: Some(vec![]),
                versions: [(CODEX.name().to_owned(), version)].into(),
                profiles: profiles.iter().copied().collect(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        }
    }

    type Change<'a> = &'a dyn Fn(&mut WorkerInfo);

    struct Linked {
        worker: DeviceId,
        link: u64,
        orders: UnboundedReceiver<Order>,
    }

    impl Linked {
        fn new(gateway: &Gateway, worker: DeviceId) -> Self {
            let (link, orders) = gateway.link(worker);
            Self {
                worker,
                link,
                orders,
            }
        }

        fn that_has(gateway: &Gateway, worker: DeviceId, profiles: &[ProfileId]) -> Self {
            let linked = Self::new(gateway, worker);
            linked.says(gateway, has(profiles));
            linked
        }

        fn says(&self, gateway: &Gateway, info: WorkerInfo) {
            self.reports(gateway, Report::Info { info });
        }

        fn reports(&self, gateway: &Gateway, report: Report) {
            let is_heard = gateway.report(self.worker, self.link, vec![report]);
            assert!(is_heard.unwrap());
        }

        fn told(&mut self) -> Vec<u64> {
            let mut told = vec![];
            while let Ok(order) = self.orders.try_recv() {
                if let What::Worker(order::Worker { command }) = order.what
                    && let WorkerCommand::UseAgent(its) = command
                {
                    assert_eq!((its.harness, its.on), (CODEX, false));
                    told.push(order.id);
                }
            }
            told
        }

        async fn answers(&self, gateway: &Gateway, order: u64) {
            let result = Ok(Value::Null);
            self.reports(gateway, Report::Answer { order, result });
            let left = async || gateway.core().leftover.clone();
            meh_testing::until(left, |left| !left.contains_key(&self.worker)).await;
        }

        fn leaves(self, gateway: &Gateway) {
            gateway.unlink(self.worker, self.link);
        }
    }

    #[tokio::test]
    async fn a_device_that_was_off_removes_it_once_its_back() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (on, off) = (join(gateway, 2), join(gateway, 3));
        let profile = add(gateway, 1);
        let mut on = Linked::that_has(gateway, on, &[profile]);
        Linked::that_has(gateway, off, &[profile]).leaves(gateway);
        remove(gateway, profile);
        let told = on.told();
        assert_eq!(told.len(), 1);
        on.answers(gateway, told[0]).await;
        assert!(
            bench
                .audited()
                .contains(&"removed Codex on gpu-2".to_owned())
        );

        let gateway = &bench.opened_again();
        let mut back = Linked::new(gateway, off);
        assert!(back.told().is_empty(), "it hasn't said what it has");
        back.says(gateway, WorkerInfo::default());
        assert!(back.told().is_empty(), "it doesn't know yet");
        back.says(gateway, has(&[]));
        back.says(gateway, has(&[]));
        assert_eq!(back.told().len(), 1, "once for each time it's back");
        back.leaves(gateway);

        let mut again = Linked::that_has(gateway, off, &[]);
        let told = again.told();
        assert_eq!(told.len(), 1, "its answer got lost");
        again.answers(gateway, told[0]).await;
        again.leaves(gateway);
        let gateway = &bench.opened_again();
        assert!(Linked::that_has(gateway, off, &[]).told().is_empty());
    }

    #[tokio::test]
    async fn an_agent_stays_when_its_unclear_why_it_has_no_profile() {
        let given = |info: &mut WorkerInfo| {
            let versions = info.agents.versions.values_mut();
            versions.for_each(|its| its.is_given = true);
        };
        let coming = |info: &mut WorkerInfo| {
            info.agents.installing = Some(std::mem::take(&mut info.agents.installed));
        };
        let failed = |info: &mut WorkerInfo| {
            coming(info);
            let failed = (CODEX.name().to_owned(), AgentFailure::default());
            info.agents.failed_agents = Some([failed].into());
        };
        let cases: [(&str, Change); 7] = [
            ("it never had the profile", &|info| {
                info.agents.profiles.clear()
            }),
            ("it isn't meh's own copy", &given),
            ("nobody knows whose copy it is", &|info| {
                info.agents.versions.clear()
            }),
            ("it's being installed", &coming),
            ("it couldn't be installed", &failed),
            ("it didn't say what's installed", &|info| {
                info.agents.installing = None
            }),
            ("it has none", &|info| info.agents.installed.clear()),
        ];
        for (why, change) in cases {
            for is_off in [false, true] {
                let bench = Bench::new();
                let gateway = &bench.gateway;
                let (id, profile) = (join(gateway, 2), add(gateway, 1));
                let mut info = has(&[profile]);
                change(&mut info);
                if why.contains("didn't say") {
                    info.agents.installed.clear();
                }
                let mut its = Linked::new(gateway, id);
                its.says(gateway, info);
                if is_off {
                    its.leaves(gateway);
                    remove(gateway, profile);
                    its = Linked::new(gateway, id);
                } else {
                    remove(gateway, profile);
                }
                its.says(gateway, has(&[]));
                assert!(its.told().is_empty(), "{why}, {is_off}");
            }
        }
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        remove(gateway, profile);
        let mut its = Linked::that_has(gateway, id, &[]);
        assert!(its.told().is_empty(), "it never said anything before");
    }

    #[tokio::test]
    async fn what_isnt_mehs_own_when_a_device_is_back_stays() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        Linked::that_has(gateway, id, &[profile]).leaves(gateway);
        remove(gateway, profile);
        let mut info = has(&[]);
        info.agents
            .versions
            .values_mut()
            .for_each(|its| its.is_given = true);
        let mut its = Linked::new(gateway, id);
        its.says(gateway, info);
        its.says(gateway, has(&[]));
        assert!(its.told().is_empty());
    }

    #[tokio::test]
    async fn an_agent_goes_only_once_no_profile_is_left_for_it() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (a, b) = (join(gateway, 2), join(gateway, 3));
        let (first, second) = (add(gateway, 1), add(gateway, 2));
        Linked::that_has(gateway, a, &[first]).leaves(gateway);
        let mut b = Linked::that_has(gateway, b, &[second]);
        remove(gateway, first);
        let mut its = Linked::that_has(gateway, a, &[]);
        assert!(its.told().is_empty(), "the other one is left");
        its.leaves(gateway);

        remove(gateway, second);
        assert_eq!(b.told().len(), 1);
        let again = add(gateway, 3);
        let mut its = Linked::that_has(gateway, a, &[]);
        assert!(its.told().is_empty(), "there's one again");
        remove(gateway, again);
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn an_agent_someone_sets_up_again_stays() {
        let on = for_worker::UseAgent {
            harness: CODEX,
            on: true,
        };
        let sign_in = for_worker::SignIn {
            harness: CODEX,
            profile: None,
        };
        let key = for_worker::SetKey {
            harness: CODEX,
            key: Hidden("sk-1234".into()),
        };
        let finds = for_worker::FindAccounts {};
        let google = for_worker::UseAgentPlatform {
            project: "p".into(),
            location: "l".into(),
        };
        let commands: [(WorkerCommand, bool); 5] = [
            (on.into(), true),
            (sign_in.into(), true),
            (key.into(), true),
            (finds.into(), false),
            (google.into(), false),
        ];
        for (command, stays) in commands {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let (id, profile) = (join(gateway, 2), add(gateway, 1));
            Linked::that_has(gateway, id, &[profile]).leaves(gateway);
            remove(gateway, profile);
            let mut its = Linked::new(gateway, id);
            let (asks, own) = (gateway.clone(), gateway.id());
            let asked = tokio::spawn(async move { asks.command_worker(own, id, command).await });
            let is_passed_on = async || {
                let core = gateway.core();
                core.links.get(&id).unwrap().pending.len()
            };
            let before = is_passed_on().await;
            meh_testing::until(is_passed_on, |pending| *pending > before).await;
            asked.abort();
            its.says(gateway, has(&[]));
            let mut is_off = false;
            while let Ok(order) = its.orders.try_recv() {
                if let What::Worker(order::Worker { command }) = order.what
                    && let WorkerCommand::UseAgent(its) = command
                {
                    is_off |= !its.on;
                }
            }
            assert_eq!(is_off, !stays);
        }
    }

    #[tokio::test]
    async fn who_takes_a_devices_place_removes_its_agents_unless_someone_uses_them() {
        let says = |own: OwnSignIn, machine: &str| WorkerInfo {
            machine: Some(machine.into()),
            agents: AgentsThere {
                own_sign_ins: Some([(CODEX.name().to_owned(), own)].into()),
                ..has(&[]).agents
            },
            ..has(&[])
        };
        let cases = [
            (OwnSignIn::Nobody, false, true),
            (OwnSignIn::WithoutAProfile, false, false),
            (OwnSignIn::Unknown, false, false),
            (OwnSignIn::Nobody, true, false),
        ];
        for (own, is_set_up, is_removed) in cases {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let (old, new) = (join(gateway, 2), join(gateway, 3));
            let profile = add(gateway, 1);
            let mut info = has(&[profile]);
            info.machine = Some("tower".into());
            let its = Linked::new(gateway, old);
            its.says(gateway, info);
            its.leaves(gateway);
            remove(gateway, profile);
            assert!(gateway.core().leftover.contains_key(&old));
            Linked::new(gateway, new).says(gateway, says(own, "tower"));
            if is_set_up {
                gateway.core().is_set_up_again(new, CODEX);
            }
            let replaces = ReplaceDevice { device: new, old };
            let replaced = gateway
                .core()
                .save(While::ItsTheGateway, Keep::ForSure, |step| {
                    step.replace(&replaces)
                });
            replaced.unwrap();
            let mut its = Linked::new(gateway, new);
            its.says(gateway, says(own, "tower"));
            assert_eq!(its.told().len(), usize::from(is_removed), "{own:?}");
        }
    }

    #[tokio::test]
    async fn one_that_lost_its_profile_before_that_was_removed_hears_it_too() {
        let cases = [
            (Some(OwnSignIn::Nobody), true),
            (Some(OwnSignIn::Refused), true),
            (Some(OwnSignIn::WithAProfile), true),
            (Some(OwnSignIn::WithoutAProfile), false),
            (Some(OwnSignIn::Unknown), false),
            (None, false),
        ];
        for (own, goes) in cases {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let (id, profile) = (join(gateway, 2), add(gateway, 1));
            let mut its = Linked::that_has(gateway, id, &[profile]);
            let mut info = has(&[]);
            info.agents.own_sign_ins = own.map(|own| [(CODEX.name().to_owned(), own)].into());
            its.says(gateway, info);
            assert!(its.told().is_empty(), "the profile is still there");
            remove(gateway, profile);
            assert_eq!(its.told().len(), usize::from(goes), "{own:?}");
        }
    }

    #[tokio::test]
    async fn one_where_someone_signs_in_again_outside_meh_keeps_it() {
        let own = |own, profiles: &[ProfileId]| WorkerInfo {
            agents: AgentsThere {
                own_sign_ins: Some([(CODEX.name().to_owned(), own)].into()),
                ..has(profiles).agents
            },
            ..has(profiles)
        };
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        let mut its = Linked::new(gateway, id);
        its.says(gateway, own(OwnSignIn::WithAProfile, &[profile]));
        its.says(gateway, own(OwnSignIn::Nobody, &[]));
        assert_eq!(gateway.core().leftover.len(), 1);
        its.says(gateway, own(OwnSignIn::WithAProfile, &[profile]));
        assert!(gateway.core().leftover.is_empty(), "it has it again");

        its.says(gateway, own(OwnSignIn::Nobody, &[]));
        its.says(gateway, own(OwnSignIn::WithoutAProfile, &[]));
        remove(gateway, profile);
        assert!(its.told().is_empty(), "it's someone else's now");
    }

    #[tokio::test]
    async fn one_where_someone_may_have_signed_in_unseen_keeps_it() {
        let own = |own: Option<OwnSignIn>, profiles: &[ProfileId]| WorkerInfo {
            agents: AgentsThere {
                own_sign_ins: own.map(|own| [(CODEX.name().to_owned(), own)].into()),
                ..has(profiles).agents
            },
            ..has(profiles)
        };
        for signed_out in [OwnSignIn::Nobody, OwnSignIn::Refused] {
            for removed_early in [false, true] {
                let bench = Bench::new();
                let gateway = &bench.gateway;
                let (id, profile) = (join(gateway, 2), add(gateway, 1));
                let its = Linked::new(gateway, id);
                its.says(gateway, own(Some(OwnSignIn::WithAProfile), &[profile]));
                its.says(gateway, own(Some(signed_out), &[]));
                its.leaves(gateway);

                let gateway = &bench.opened_again();
                let mut back = Linked::new(gateway, id);
                if removed_early {
                    remove(gateway, profile);
                }
                back.says(gateway, own(None, &[]));
                back.says(gateway, own(Some(OwnSignIn::WithoutAProfile), &[]));
                if !removed_early {
                    remove(gateway, profile);
                }
                assert!(back.told().is_empty(), "{signed_out:?}, {removed_early}");
            }
        }
    }

    #[tokio::test]
    async fn one_where_someone_signs_in_outside_meh_beside_a_key_keeps_it() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, key) = (join(gateway, 2), add(gateway, 1));
        let mut its = Linked::new(gateway, id);
        for own in [OwnSignIn::Nobody, OwnSignIn::WithoutAProfile] {
            let own_sign_ins = Some([(CODEX.name().to_owned(), own)].into());
            its.says(
                gateway,
                WorkerInfo {
                    agents: AgentsThere {
                        own_sign_ins,
                        ..has(&[key]).agents
                    },
                    ..has(&[key])
                },
            );
        }
        remove(gateway, key);
        assert!(its.told().is_empty());
    }

    #[tokio::test]
    async fn one_that_loses_two_profiles_one_by_one_is_told() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let id = join(gateway, 2);
        let (first, second) = (add(gateway, 1), add(gateway, 2));
        let mut its = Linked::that_has(gateway, id, &[first, second]);
        remove(gateway, first);
        its.says(gateway, has(&[second]));
        let without = [(CODEX.name().to_owned(), OwnSignIn::WithoutAProfile)];
        its.says(
            gateway,
            WorkerInfo {
                agents: AgentsThere {
                    own_sign_ins: Some(without.into()),
                    ..has(&[]).agents
                },
                ..has(&[])
            },
        );
        remove(gateway, second);
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn one_whose_own_profile_went_first_is_told_though_its_still_signed_in() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, own, other) = (join(gateway, 2), add(gateway, 1), add(gateway, 2));
        let mut its = Linked::that_has(gateway, id, &[own]);
        remove(gateway, own);
        let without = [(CODEX.name().to_owned(), OwnSignIn::WithoutAProfile)];
        let own_sign_ins = Some(without.into());
        its.says(
            gateway,
            WorkerInfo {
                agents: AgentsThere {
                    own_sign_ins,
                    ..has(&[]).agents
                },
                ..has(&[])
            },
        );
        assert!(its.told().is_empty());
        remove(gateway, other);
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn one_whose_sign_in_was_already_refused_hears_it_too() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        let mut its = Linked::new(gateway, id);
        let refused = [(CODEX.name().to_owned(), OwnSignIn::Refused)];
        let own_sign_ins = Some(refused.into());
        its.says(
            gateway,
            WorkerInfo {
                agents: AgentsThere {
                    own_sign_ins,
                    ..has(&[]).agents
                },
                ..has(&[])
            },
        );
        remove(gateway, profile);
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn one_set_up_again_before_it_answered_is_told_the_next_time() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, first) = (join(gateway, 2), add(gateway, 1));
        let mut its = Linked::that_has(gateway, id, &[first]);
        remove(gateway, first);
        assert_eq!(its.told().len(), 1);
        gateway.core().is_set_up_again(id, CODEX);
        let second = add(gateway, 2);
        its.says(gateway, has(&[second]));
        remove(gateway, second);
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn an_agent_thats_still_coming_when_a_device_is_back_goes_once_its_there() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        Linked::that_has(gateway, id, &[profile]).leaves(gateway);
        remove(gateway, profile);
        let mut its = Linked::new(gateway, id);
        let mut coming = has(&[]);
        coming.agents.installing = Some(std::mem::take(&mut coming.agents.installed));
        its.says(gateway, coming);
        assert!(its.told().is_empty());
        its.says(gateway, has(&[]));
        assert_eq!(its.told().len(), 1);
    }

    #[tokio::test]
    async fn a_removed_device_leaves_no_note_behind() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        Linked::that_has(gateway, id, &[profile]).leaves(gateway);
        remove(gateway, profile);
        assert_eq!(gateway.core().leftover.len(), 1);
        gateway.set(Op::DeviceGone { id }).unwrap();
        assert!(gateway.core().leftover.is_empty());
        assert!(bench.opened_again().core().leftover.is_empty());
    }
}
