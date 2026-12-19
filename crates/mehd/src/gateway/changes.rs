use super::{
    Core, Gateway, GatewayError, Keep, Result, chats,
    save::While,
    shared::access::not_suspended,
    store::{Gone, put_changes},
    suspending::suspended,
    together::removal,
};
use crate::now_ms;
use meh_link::{
    api::{News, order},
    shared::{Change, Op, Refused, Shared, Signed, State},
};
use meh_proto::id::DeviceId;
use std::collections::BTreeSet;

impl Core {
    fn gone_in(&self, next: &State) -> Gone {
        let now = &self.index.state;
        let devices = now.devices.keys().copied();
        let devices = devices.filter(|id| !next.devices.contains_key(id));
        let devices = devices.collect::<Vec<_>>();
        let profiles = now.profiles.keys().copied();
        let profiles = profiles.filter(|id| !next.profiles.contains_key(id));
        let threads = self.index.threads.iter();
        let threads = threads.filter(|(_, listed)| devices.contains(&listed.worker));
        Gone {
            profiles: profiles.collect(),
            threads: threads.map(|(id, _)| *id).collect(),
            devices,
            slots: vec![],
        }
    }
}

impl Gateway {
    fn may_send(&self, core: &Core, change: &Change) -> Result<()> {
        let author = change.stamp.device;
        not_suspended(core.shared.state(), author)?;
        core.may_change(author, &change.op)?;
        let why = match &change.op {
            Op::Device { .. } => "a device can only be added with a code",
            Op::Gateway { .. } => "only the gateway says where it is",
            op if chats::is_fixed(op, core.shared.state()) => {
                "that's where meh keeps chats, so it can't be changed"
            }
            Op::DeviceGone { id } => {
                core.access.not_the_gateway(*id)?;
                return match author == *id {
                    true => Ok(()),
                    false => core.beyond_doubt(author),
                };
            }
            Op::DeviceConcern {
                id,
                concern,
                since_ms,
            } => {
                return self.may_settle(core, author, *id, *concern, *since_ms);
            }
            Op::DeviceSuspended { id, .. } => {
                return self.may_suspend(core, author, *id);
            }
            _ => return Ok(()),
        };
        Err(GatewayError::Worker(why.into()))
    }

    pub fn change(&self, device: DeviceId, changes: &[Signed]) -> Result<()> {
        let mut core = self.changing()?;
        let mut has_a_connector = false;
        for signed in changes {
            if let Ok(change) = serde_json::from_str::<Change>(&signed.change) {
                self.may_send(&core, &change)?;
                has_a_connector |= matches!(change.op, Op::Connector { .. });
            }
        }
        for what in self.accept(&mut core, While::ItsTheGateway, changes, Shared::accept)? {
            self.audit(&mut core, device, &what, false);
        }
        if has_a_connector {
            self.look_for_added_icons(&core);
        }
        self.settle_what_is_moot(&mut core, While::ItsTheGateway)
    }

    pub fn set(&self, op: Op) -> Result<()> {
        let mut core = self.core();
        self.decide(&mut core, While::ItMoves, vec![op])?;
        self.settle_what_is_moot(&mut core, While::ItMoves)
    }

    pub(super) fn decide(&self, core: &mut Core, during: While, ops: Vec<Op>) -> Result<()> {
        let changes = self.signed(core, ops);
        self.accept(core, during, &changes, Shared::accept)
            .map(drop)
    }

    pub(super) fn add(&self, core: &mut Core, during: While, ops: Vec<Op>) -> Result<Vec<String>> {
        let changes = self.signed(core, ops);
        self.accept(core, during, &changes, Shared::accept_added)
    }

    pub(super) fn add_for(&self, core: &mut Core, device: DeviceId, ops: Vec<Op>) -> Result<()> {
        for what in self.add(core, While::ItsTheGateway, ops)? {
            self.audit(core, device, &what, false);
        }
        Ok(())
    }

    fn signed(&self, core: &mut Core, ops: Vec<Op>) -> Vec<Signed> {
        let sign = |op| core.shared.sign(op, &self.0.key, now_ms());
        ops.into_iter().map(sign).collect()
    }

    fn accept(
        &self,
        core: &mut Core,
        during: While,
        changes: &[Signed],
        by: fn(&mut Shared, &Signed, u64) -> std::result::Result<Option<Change>, Refused>,
    ) -> Result<Vec<String>> {
        let mut next = core.shared.clone();
        let (mut newer, mut did) = (vec![], vec![]);
        for signed in changes {
            let before = next.state().clone();
            if let Some(change) = by(&mut next, signed, now_ms())? {
                newer.push((change.op.slot(), signed));
                if *next.state() != before {
                    did.push(change.op.describe(&before));
                }
            }
        }
        if newer.is_empty() {
            return Ok(did);
        }
        let slots: BTreeSet<_> = next.changes().map(|(slot, _)| slot).collect();
        newer.retain(|(slot, _)| slots.contains(&**slot));
        let before = core.shared.changes().map(|(slot, _)| slot);
        let gone = Gone {
            slots: before
                .filter(|slot| !slots.contains(slot))
                .map(str::to_owned)
                .collect(),
            ..core.gone_in(next.state())
        };
        core.secrets.keep(next.state(), &core.new_secrets)?;
        core.save(during, Keep::ForSure, |step| {
            put_changes(step.tx(), &newer, &gone)?;
            removal::forget(step, &gone.devices, &gone.profiles, next.state())
        })?;
        let were_suspended = suspended(core.shared.state());
        let had_agents = core.agents_of(&gone.profiles);
        core.shared = next;
        core.index.index_mut().state = core.shared.state().clone();
        core.note_leftover(had_agents);
        for profile in &gone.profiles {
            core.index.index_mut().quotas.remove(profile);
        }
        for device in gone.devices {
            self.cut_off(core, device);
        }
        for thread in gone.threads {
            self.unlist(core, thread);
        }
        self.follow_suspensions(core, &were_suspended);
        core.index.index_mut().newest = core.shared.newest();
        let (state, newest) = (Box::new(core.index.state.clone()), core.index.newest);
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(
                worker,
                None,
                order::State {
                    state: state.clone(),
                },
            );
        }
        for worker in core.leftover.keys().copied().collect::<Vec<_>>() {
            self.remove_leftover(core, worker);
        }
        core.index.show(News::State { state, newest });
        self.0.builds_changed.notify_one();
        self.settle_skills(core);
        self.0.skills_wanted.notify_one();
        self.0.agents_wanted.notify_one();
        self.tidy(core);
        self.make_room_for_chats(core, during)?;
        Ok(did)
    }

    fn cut_off(&self, core: &mut Core, device: DeviceId) {
        let gone = core.index.index_mut().workers.remove(&device);
        self.shut_out(core, device);
        self.forget_receipt(core, device);
        core.index.index_mut().loads.remove(&device);
        if let Some(machine) = gone.and_then(|gone| gone.machine) {
            let took_its_place = core.index.workers.iter();
            let took_its_place = took_its_place
                .filter(|(_, info)| info.machine.as_ref() == Some(&machine))
                .filter(|(id, _)| core.index.state.devices.contains_key(id))
                .map(|(id, _)| *id);
            for id in took_its_place.collect::<Vec<_>>() {
                self.end_link(core, id);
            }
        }
        core.index.index_mut().apps.remove(&device);
        core.forget_handed(device);
        core.forget_leftover(device);
        self.0.builds_changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        aside::tests::{goes_on_while_locked, locked},
        gateway::{
            bench::{Bench, allow, project, with_a_thread},
            store::Store,
        },
        secrets::{Secrets, key_name},
    };
    use meh_link::{
        api::{Order, Report, WorkerInfo},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::{
        id::{ProfileId, ProjectId},
        profile::{Account, Harness},
    };
    use std::collections::BTreeMap;
    use tokio::sync::mpsc::UnboundedReceiver;

    #[test]
    fn a_change_that_couldnt_be_saved_leaves_nothing_behind() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let first = [bench.sign(project(ProjectId::made_at(1), "first"), now_ms())];
        let second = [bench.sign(project(ProjectId::made_at(2), "second"), now_ms())];
        let (_, mut news) = gateway.news();
        let other = locked(&bench.database());
        let error = gateway.change(own, &first).unwrap_err();
        assert!(error.to_string().contains("database is locked"), "{error}");
        assert!(news.try_recv().is_err());
        drop(other);
        assert_eq!(bench.shown(), before);

        gateway.change(own, &second).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 1);
        assert_eq!(bench.after_a_restart(), bench.shown());

        gateway.change(own, &first).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 2);
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(
            bench.audited(),
            ["added project second", "added project first"]
        );
    }

    #[test]
    fn a_list_of_changes_happens_whole_or_not_at_all() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let id = ProjectId::made_at(1);
        let remote = Some("git@github.com:acme/api.git".to_owned());
        let list = [project(id, "api"), Op::ProjectRemote { id, remote }];
        let list = list.map(|op| bench.sign(op, now_ms()));
        let database = bench.refuse("INSERT ON changes WHEN NEW.slot LIKE '%/remote'");
        let error = gateway.change(own, &list).unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        let far = bench.sign(
            project(ProjectId::made_at(2), "web"),
            now_ms() + 60 * 60 * 1000,
        );
        let error = gateway.change(own, &[list[0].clone(), far]).unwrap_err();
        assert!(matches!(error, GatewayError::Refused(Refused::Clock(_))));
        let gone = bench.sign(Op::DeviceGone { id: own }, now_ms());
        let error = gateway.change(own, &[list[0].clone(), gone]).unwrap_err();
        assert!(matches!(error, GatewayError::Worker(_)));
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(bench.audited().is_empty());

        gateway.change(own, &list).unwrap();
        assert!(gateway.index().state.projects[&id].remote.is_some());
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(
            bench.audited(),
            ["added project api", "set where api is cloned from"]
        );
    }

    #[test]
    fn a_device_that_couldnt_be_removed_keeps_all_it_had() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (worker, ..) = with_a_thread(&bench);
        let before = bench.shown();
        assert_eq!(before.1.len(), 1);

        let database = bench.refuse("DELETE ON threads");
        let error = gateway.set(Op::DeviceGone { id: worker }).unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(gateway.is_linked(worker));
        assert!(gateway.index().workers.contains_key(&worker));

        gateway.set(Op::DeviceGone { id: worker }).unwrap();
        assert!(gateway.index().threads.is_empty());
        assert!(!gateway.index().workers.contains_key(&worker));
        assert!(!gateway.is_linked(worker));
        assert_eq!(bench.after_a_restart(), bench.shown());
        let store = Store::open(&bench.database()).unwrap();
        assert!(store.workers().unwrap().is_empty());
    }

    fn pair_on_one_machine(bench: &Bench, at: u64) -> (DeviceId, UnboundedReceiver<Order>) {
        let device = Introduction {
            id: DeviceId::made_at(at),
            key: DeviceKey::generate().public(),
            name: format!("device {at}"),
            kind: DeviceKind::Computer,
        };
        let id = device.id;
        bench.gateway.set(Op::Device { device }).unwrap();
        (id, link_on_one_machine(bench, id))
    }

    fn link_on_one_machine(bench: &Bench, worker: DeviceId) -> UnboundedReceiver<Order> {
        let (link, orders) = bench.gateway.link(worker);
        let info = WorkerInfo {
            machine: Some("one-machine".into()),
            ..WorkerInfo::default()
        };
        let hello = Report::Hello {
            info,
            threads: BTreeMap::new(),
            projects: BTreeMap::new(),
            profiles: BTreeMap::new(),
        };
        bench.gateway.report(worker, link, vec![hello]).unwrap();
        orders
    }

    #[test]
    fn the_other_worker_on_a_removed_devices_machine_is_offline_until_it_links_again() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (first, _first_orders) = pair_on_one_machine(&bench, 2);
        let (second, mut orders) = pair_on_one_machine(&bench, 3);
        let is_online = || {
            let shown = gateway.index().workers[&second].online;
            assert_eq!(shown, gateway.is_linked(second));
            shown
        };
        assert!(is_online());

        let (_, mut news) = gateway.news();
        gateway.set(Op::DeviceGone { id: first }).unwrap();
        while orders.try_recv().is_ok() {}
        assert!(orders.is_closed(), "it has to link again");
        assert!(!is_online());
        assert!(gateway.index().workers[&second].gone_ms.is_some());
        let mut all = std::iter::from_fn(|| news.try_recv().ok());
        let went = |(_, it)| matches!(it, News::Worker { worker, info } if worker == second && !info.online);
        assert!(all.any(went), "apps hear of it");

        let _orders = link_on_one_machine(&bench, second);
        assert!(is_online());
    }

    #[test]
    fn devices_on_one_machine_that_are_removed_together_are_all_forgotten() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let all = [2, 3].map(|at| pair_on_one_machine(&bench, at));
        let gone = all.each_ref().map(|(id, _)| Op::DeviceGone { id: *id });
        let gone = gone.map(|op| bench.sign(op, now_ms()));
        gateway.change(gateway.id(), &gone).unwrap();
        assert!(gateway.index().workers.is_empty());
        let store = Store::open(&bench.database()).unwrap();
        assert!(store.workers().unwrap().is_empty());
    }

    #[test]
    fn a_profile_isnt_saved_without_its_key_nor_loses_it() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let (harness, account) = (Harness::Codex, Account::key("sk-good-4f2a"));
        let id = ProfileId::made_at(1);
        let name = key_name(harness, "4f2a");
        let key = "sk-good-4f2a".to_owned();
        gateway.core().new_secrets.insert(name.clone(), key.clone());
        let profile = Op::Profile {
            id,
            harness,
            account,
        };
        let add = [bench.sign(profile, now_ms())];

        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        gateway.change(own, &add).unwrap_err();
        std::fs::remove_dir(&in_the_way).unwrap();
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        let database = bench.refuse("INSERT ON changes");
        gateway.change(own, &add).unwrap_err();
        allow(&database);
        let other = project(ProjectId::made_at(1), "api");
        gateway.set(other).unwrap();
        assert_eq!(gateway.core().secrets.get(&name), None);

        gateway.change(own, &add).unwrap();
        assert!(gateway.index().state.profiles.contains_key(&id));
        assert_eq!(bench.after_a_restart(), bench.shown());
        let kept = Secrets::open(&gateway.folder().join("secrets.json")).unwrap();
        assert_eq!(kept.get(&name), Some(key));
    }

    #[test]
    fn a_setting_that_was_saved_isnt_reported_as_failed() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        gateway.core().secrets.set("unused", "old").unwrap();
        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        gateway.set(project(ProjectId::made_at(1), "api")).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 1);
        std::fs::remove_dir(&in_the_way).unwrap();
        gateway.set(project(ProjectId::made_at(2), "web")).unwrap();
        assert_eq!(gateway.core().secrets.get("unused"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_slow_database_holds_up_nothing_else() {
        let folder = meh_testing::Folder::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let adds = |at| {
            let gateway = gateway.clone();
            async move {
                let account = Account::Subscription {
                    email: None,
                    plan: None,
                };
                let profile = Op::Profile {
                    id: ProfileId::made_at(at),
                    harness: Harness::Codex,
                    account,
                };
                gateway.set(profile).unwrap();
            }
        };
        goes_on_while_locked(&folder.join("gateway.db"), vec![adds(1), adds(2)]).await;
        assert_eq!(gateway.index().state.profiles.len(), 2);
    }
}
