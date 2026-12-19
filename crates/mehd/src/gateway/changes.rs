use super::{
    Core, Gateway, GatewayError, Keep, Result, chats,
    save::{Step, While},
    shared::access::{Caller, not_suspended},
};
use crate::now_ms;
use meh_link::{
    api::Scope,
    shared::{Change, Op, Refused, Signed},
};
use meh_proto::{hlc::Stamp, id::DeviceId};

impl Core {
    fn dated(&mut self, ops: Vec<Op>) -> Vec<Change> {
        let now = now_ms();
        let date = |op| Change {
            stamp: self.clock.tick(now),
            op,
        };
        ops.into_iter().map(date).collect()
    }
}

fn put_all(step: &mut Step, changes: Vec<Change>) -> Result<()> {
    changes.into_iter().try_for_each(|it| put(step, it))
}

fn put(step: &mut Step, Change { stamp, op }: Change) -> Result<()> {
    let is_newer = step.is_newer(op.slot(), stamp);
    let is_gone = match &op {
        Op::Device { device } if step.settings().devices.contains_key(&device.id) => {
            return Err(Refused::Removed.into());
        }
        Op::Project { id, .. } => step.is_gone(*id),
        Op::Profile { id, .. } => step.is_gone(*id),
        Op::Connector { id, .. } => step.is_gone(*id),
        _ => step.settings().went_with_its_extension(&op, stamp),
    };
    if is_gone || !is_newer {
        return Ok(());
    }
    let before = step.settings().clone();
    let what = op.describe(&before);
    let stays = added_again_since(step, &op, stamp);
    step.edit(|state| {
        state.apply_at(op, stamp);
        for op in stays {
            state.apply_at(op, stamp);
        }
        Ok(())
    })?;
    if *step.settings() != before {
        step.log(what);
    }
    Ok(())
}

fn added_again_since(step: &Step, op: &Op, removed: Stamp) -> Vec<Op> {
    let Op::ExtensionKept { id, package: None } = op else {
        return vec![];
    };
    let settings = step.settings();
    let package = settings
        .extensions
        .get(id)
        .map(|package| Op::ExtensionKept {
            id: id.clone(),
            package: Some(package.clone()),
        });
    let choices = settings.projects.iter().filter_map(|(project, its)| {
        Some(Op::ProjectChoice {
            id: *project,
            by: id.clone(),
            choice: Some(its.choices.get(id)?.clone()),
        })
    });
    let all = package.into_iter().chain(choices);
    all.filter(|op| step.changed_after(op, removed)).collect()
}

impl Gateway {
    fn may_send(&self, core: &Core, change: &Change) -> Result<()> {
        let author = change.stamp.device;
        not_suspended(core.settings.state(), author)?;
        core.may_change(author, &change.op)?;
        let why = match &change.op {
            Op::Device { .. } => "a device can only be added with a code",
            Op::Gateway { .. } => "only the gateway says where it is",
            op if chats::is_fixed(op, core.settings.state()) => {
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
        let caller = core.may(device, Scope::Member)?;
        let mut has_a_connector = false;
        for signed in changes {
            if let Ok(change) = serde_json::from_str::<Change>(&signed.change) {
                self.may_send(&core, &change)?;
                if change.stamp.device != device {
                    return Err(Refused::NotAMember.into());
                }
                has_a_connector |= matches!(change.op, Op::Connector { .. });
            }
        }
        let mut clock = core.clock.clone();
        core.act(&caller, Keep::ForSure, |step| {
            for signed in changes {
                let is_gone = |id| step.is_gone(id);
                let change = signed.by_a_member(step.settings(), is_gone)?;
                clock
                    .observe(change.stamp, now_ms())
                    .map_err(Refused::from)?;
                put(step, change)?;
            }
            Ok(())
        })?;
        core.clock = clock;
        if has_a_connector {
            self.look_for_added_icons(&core);
        }
        Ok(())
    }

    pub fn set(&self, op: Op) -> Result<()> {
        self.decide(&mut self.core(), While::ItMoves, vec![op])
    }

    pub(super) fn decide(&self, core: &mut Core, during: While, ops: Vec<Op>) -> Result<()> {
        let changes = core.dated(ops);
        core.save(during, Keep::ForSure, |step| put_all(step, changes))
    }

    pub(super) fn add_for(&self, core: &mut Core, by: &Caller, ops: Vec<Op>) -> Result<()> {
        let changes = core.dated(ops);
        core.act(by, Keep::ForSure, |step| put_all(step, changes))
    }

    pub(super) fn cut_off(&self, core: &mut Core, device: DeviceId) {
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
            base::secrets::SecretId,
            bench::{Bench, Laptop, allow, project, with_a_thread},
            store::Store,
        },
    };
    use meh_link::{
        api::{News, Order, Report, WorkerInfo},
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
    fn a_change_that_arrives_late_doesnt_undo_a_newer_one() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (id, own) = (ProjectId::made_at(1), gateway.id());
        gateway.set(project(id, "api")).unwrap();
        let at = now_ms();
        let older = bench.sign(project(id, "older"), at);
        let newer = bench.sign(project(id, "newer"), at + 1000);
        let name = || gateway.index().state.projects[&id].name.clone();

        let database = bench.refuse("INSERT ON settings");
        let refused = gateway.change(own, std::slice::from_ref(&newer));
        refused.unwrap_err();
        allow(&database);
        gateway.change(own, std::slice::from_ref(&older)).unwrap();
        assert_eq!(name(), "older", "what was refused doesn't count");
        gateway.change(own, std::slice::from_ref(&newer)).unwrap();
        gateway.change(own, std::slice::from_ref(&older)).unwrap();
        assert_eq!(name(), "newer");
        let told = bench.audited();
        gateway.change(own, &[newer, older]).unwrap();
        assert_eq!((name(), bench.audited()), ("newer".into(), told));
        gateway.set(project(id, "last")).unwrap();
        assert_eq!(name(), "last");
    }

    #[test]
    fn a_change_made_after_all_the_news_is_kept() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (id, own) = (ProjectId::made_at(1), gateway.id());
        gateway.set(project(id, "api")).unwrap();
        let laptop = Laptop::joins(&gateway);
        let (index, mut news) = gateway.news();
        let mut newest = index.newest;
        let ahead = bench.sign(project(id, "api"), now_ms() + 60_000);
        gateway.change(own, &[ahead]).unwrap();
        while let Ok(heard) = news.try_recv() {
            if let (_, meh_link::api::News::State { newest: its, .. }) = heard {
                newest = its;
            }
        }
        let mut laptop = laptop.knows(newest);
        laptop.changes(&gateway, project(id, "later"));
        assert_eq!(gateway.index().state.projects[&id].name, "later");
    }

    #[test]
    fn what_was_added_after_an_extension_was_removed_stays_if_thats_heard_late() {
        let bench = Bench::new();
        let gateway = bench.gateway.clone();
        let mut laptop = Laptop::joins(&gateway);
        let (early, late) = (ProjectId::made_at(1), ProjectId::made_at(2));
        let by = || "acme.notes".to_owned();
        let kept = |package| Op::ExtensionKept { id: by(), package };
        let package = || Some(meh_proto::extension::Package::new("{}", "code"));
        let chooses = |id| Op::ProjectChoice {
            id,
            by: by(),
            choice: Some(serde_json::json!("this")),
        };
        for id in [early, late] {
            laptop.changes(&gateway, project(id, "api"));
        }
        laptop.changes(&gateway, kept(package()));
        laptop.changes(&gateway, chooses(early));
        let removed = laptop.signs(kept(None));
        let since = [laptop.signs(kept(package())), laptop.signs(chooses(late))];
        gateway.change(laptop.id, &since).unwrap();
        gateway.change(laptop.id, &[removed]).unwrap();
        for gateway in [gateway, bench.opened_again()] {
            let state = gateway.index().state.clone();
            assert!(state.extensions.contains_key(&by()));
            assert!(state.extensions_gone.contains_key(&by()));
            assert!(!state.projects[&early].choices.contains_key(&by()));
            assert!(state.projects[&late].choices.contains_key(&by()));
        }
    }

    #[test]
    fn a_key_that_an_unread_profile_shares_is_kept() {
        let bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (unread, twin) = (ProfileId::made_at(1), ProfileId::made_at(2));
        let harness = Harness::Codex;
        let with_the_key = |id| Op::Profile {
            id,
            harness,
            account: Account::key("sk-made-up-4f2a"),
        };
        gateway.set(with_the_key(unread)).unwrap();
        let ends = "4f2a".to_owned();
        let name = SecretId::Key { harness, ends };
        gateway
            .core()
            .save(While::ItsTheGateway, Keep::ForSure, |step| {
                Ok(step.secrets().set(&name, "sk-made-up-4f2a".into(), None)?)
            })
            .unwrap();
        let db = rusqlite::Connection::open(bench.database()).unwrap();
        let newer = "UPDATE settings SET json = json_set(json, '$.harness', 'a newer one')
                         WHERE id = ?1";
        assert_eq!(db.execute(newer, [unread.to_string()]).unwrap(), 1);
        let gateway = bench.opened_again();
        assert!(!gateway.index().state.profiles.contains_key(&unread));
        gateway.set(with_the_key(twin)).unwrap();
        gateway.set(Op::ProfileGone { id: twin }).unwrap();
        assert!(gateway.core().secrets.get(&name).is_some());
    }

    #[test]
    fn a_profile_of_an_agent_from_a_newer_meh_keeps_its_key() {
        let bench = Bench::new();
        let db = rusqlite::Connection::open(bench.database()).unwrap();
        let id = ProfileId::made_at(1).to_string();
        let profile = r#"{"name":"","harness":"later","account":{"type":"api_key","ends":"4f2a"},"group":null}"#;
        let add = "INSERT INTO settings VALUES ('profile', ?1, ?2)";
        db.execute(add, [&*id, profile]).unwrap();
        let add = "INSERT INTO secrets (name, value) VALUES ('later-key-4f2a', 'hush')";
        db.execute(add, []).unwrap();
        let gateway = bench.opened_again();
        gateway.set(project(ProjectId::made_at(1), "api")).unwrap();
        let count = |table: &str, what: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM {table} WHERE {what}");
            db.query_row(&sql, [], |row| row.get(0)).unwrap()
        };
        assert_eq!(count("settings", "kind = 'profile'"), 1);
        assert_eq!(count("secrets", "name = 'later-key-4f2a'"), 1);
    }

    #[test]
    fn only_who_signed_a_change_can_send_it() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let mut app = Laptop::joins(gateway);
        let (worker, _, _) = with_a_thread(&bench);
        let in_group = |name: &str| Op::DeviceGroup {
            id: worker,
            group: Some(name.to_owned()),
        };
        let once = app.signs(in_group("Work"));
        gateway.change(app.id, std::slice::from_ref(&once)).unwrap();
        app.changes(gateway, in_group("Sandbox"));
        let again = bench.opened_again();
        for gateway in [gateway, &again] {
            let refused = gateway.change(worker, std::slice::from_ref(&once));
            refused.unwrap_err();
            let its = gateway.index().state.devices[&worker].group.clone();
            assert_eq!(its.as_deref(), Some("Sandbox"));
        }
    }

    #[test]
    fn a_removed_profile_takes_its_key_along_beside_one_that_cant_be_read() {
        let bench = Bench::new();
        let db = rusqlite::Connection::open(bench.database()).unwrap();
        let add = "INSERT INTO settings VALUES ('profile', ?1, '{\"from\": \"a newer one\"}')";
        db.execute(add, [ProfileId::made_at(2).to_string()])
            .unwrap();
        let gateway = bench.opened_again();
        let id = ProfileId::made_at(1);
        let harness = Harness::Codex;
        let ends = "4f2a".to_owned();
        let name = SecretId::Key { harness, ends };
        let ends = "9c1d".to_owned();
        let may_be_the_unreads = SecretId::Key { harness, ends };
        let account = Account::key("sk-made-up-4f2a");
        gateway
            .set(Op::Profile {
                id,
                harness,
                account,
            })
            .unwrap();
        gateway
            .core()
            .save(While::ItsTheGateway, Keep::ForSure, |step| {
                let secrets = step.secrets();
                secrets.set(&name, "sk-made-up-4f2a".into(), None)?;
                Ok(secrets.set(&may_be_the_unreads, "sk-made-up-9c1d".into(), None)?)
            })
            .unwrap();
        gateway.set(Op::ProfileGone { id }).unwrap();
        let core = gateway.core();
        assert!(core.secrets.get(&name).is_none());
        assert!(core.secrets.get(&may_be_the_unreads).is_some());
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
        let database = bench.refuse("INSERT ON settings WHEN NEW.kind = 'project'");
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
        let ends = "4f2a".to_owned();
        let name = SecretId::Key { harness, ends };
        bench.is_given(&name, "sk-good-4f2a").unwrap();
        assert_eq!(bench.holds(&name), None, "nothing names it yet");
        let profile = Op::Profile {
            id,
            harness,
            account,
        };
        let add = [bench.sign(profile, now_ms())];

        for refused in ["INSERT ON secrets", "INSERT ON settings"] {
            let database = bench.refuse(refused);
            gateway.change(own, &add).unwrap_err();
            allow(&database);
            assert_eq!(bench.shown(), before);
            assert_eq!(bench.after_a_restart(), before);
            assert_eq!(bench.holds(&name), None);
        }
        let other = project(ProjectId::made_at(1), "api");
        gateway.set(other).unwrap();
        assert_eq!(bench.holds(&name), None);

        gateway.change(own, &add).unwrap();
        assert!(gateway.index().state.profiles.contains_key(&id));
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(bench.holds(&name).as_deref(), Some("sk-good-4f2a"));

        gateway.set(Op::ProfileGone { id }).unwrap();
        assert_eq!(bench.holds(&name), None, "it goes with its profile");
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
