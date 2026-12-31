use super::*;
use crate::{
    Core, GatewayError, Keep, While,
    components::notifications,
    shared::access::Moving,
    test_harness::{Bench, joins},
};
use meh_daemon_common::packs::copy::{Copy, sum_of_all, tests::files};
use meh_link::{api::members::RemoveDevice, pairing::DeviceKind};
use meh_proto::id::ThreadId;
use serde::Deserialize;
use std::collections::BTreeSet;

const ASKS: &str = "Rename the gateway?";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Rename {
    name: String,
}

impl GuardedAction for Rename {
    const NAME: &'static str = "rename";
    const SCOPES: &'static [Scope] = &[Scope::Manage, Scope::Admin];
    type Prepared = String;

    fn subject(&self) -> String {
        self.name.to_lowercase()
    }

    fn prompt(&self, _: &View) -> Result<std::result::Result<Prompt, Moot>> {
        Ok(Ok(Prompt {
            title: format!("Rename it to {}", self.name),
            doing: format!("Renaming it to {}", self.name),
            done: format!("You renamed it to {}", self.name),
            declined: "You didn't rename it".to_owned(),
            question: Question {
                title: ASKS.to_owned(),
                ..Question::default()
            },
            basis: String::new(),
            ..Prompt::default()
        }))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<String> {
        let by = approval.by();
        let who = look.settings(|settings| settings.device_name(by));
        Ok(format!("{who} says {}", approval.action().name))
    }

    fn apply(step: &mut Step, approval: Approval<Self>, ready: String) -> Result<Outcome> {
        let by = approval.by();
        step.edit(|state| {
            state.devices.get_mut(&by).unwrap().name = approval.into_action().name;
            Ok(())
        })?;
        Ok(Outcome {
            says: ready,
            renews_agent: false,
            awaits: None,
        })
    }
}

fn rename() -> Rename {
    Rename {
        name: "Desk".into(),
    }
}

fn asked(view: &View) -> StoredRequest {
    let prompt = rename().prompt(view).unwrap().unwrap();
    let asked = Asked {
        id: PermissionId::made_at(1),
        thread: ThreadId::made_at(1),
        call: "1".to_owned(),
        asked_ms: 1,
    };
    StoredRequest::new(asked, AnyAction::new(&rename()), &prompt)
}

fn says_yes(view: &View, caller: &Caller) -> Result<ApprovedRequest> {
    let request = asked(view);
    let looked = looked(view, &request);
    says_yes_to(view, caller, &request, &looked)
}

fn says_yes_to(
    view: &View,
    caller: &Caller,
    request: &StoredRequest,
    looked: &ApprovePermission,
) -> Result<ApprovedRequest> {
    match approve::<Rename>(view, caller, request, looked)? {
        Approved::Is { request, .. } => Ok(request),
        _ => panic!("it asks again"),
    }
}

fn looked(view: &View, request: &StoredRequest) -> ApprovePermission {
    let question = question::<Rename>(view, request).unwrap().unwrap();
    ApprovePermission {
        permission: request.id(),
        hash: question.hash,
        format: question.format,
        leaves_out: BTreeSet::new(),
        automation: None,
    }
}

#[test]
fn a_yes_that_leaves_something_out_of_an_undivided_action_is_refused() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let laptop = joins(gateway, 9, "laptop", DeviceKind::App);
    let caller = gateway.lets_in(laptop, &[Scope::Manage]).unwrap();
    gateway.with(|core| {
        let view = core.view();
        let request = asked(&view);
        let mut looked = looked(&view, &request);
        looked.leaves_out.insert("release-notes".to_owned());
        assert!(approve::<Rename>(&view, &caller, &request, &looked).is_err());
        looked.leaves_out.clear();
        says_yes_to(&view, &caller, &request, &looked).unwrap();
    });
}

#[test]
fn only_scopes_of_clients_can_guard_an_action() {
    use Scope::{Admin, App, Manage, Operate, Work};
    for scopes in [&[Operate][..], &[Manage, Admin], &[App]] {
        assert!(can_guard(scopes), "{scopes:?}");
    }
    assert!(!can_guard(&[]));
    assert!(!can_guard(&[Admin, Work]));
    let others = Scope::ALL
        .iter()
        .filter(|its| ![Operate, Manage, Admin, App].contains(its));
    for scope in others {
        assert!(!can_guard(&[*scope]), "{scope:?}");
    }
}

#[test]
fn a_yes_needs_every_scope_of_its_action() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let phone = joins(gateway, 8, "phone", DeviceKind::Phone);
    let laptop = joins(gateway, 9, "laptop", DeviceKind::App);
    let approvals = |device| {
        let caller = gateway.lets_in(device, &[Scope::Manage]).unwrap();
        gateway.with(|core| {
            let view = core.view();
            let by_hand = approve_by_hand(&view, &caller, rename()).map(|its| its.by());
            [by_hand, says_yes(&view, &caller).map(|_| device)]
        })
    };
    for refused in approvals(phone) {
        let why = refused.unwrap_err().to_string();
        assert!(why.contains("doesn't have permission"), "{why}");
    }
    assert_eq!(approvals(laptop).map(Result::unwrap), [laptop, laptop]);
}

#[tokio::test]
async fn whats_approved_is_done_in_the_name_of_who_said_yes() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let laptop = joins(gateway, 9, "laptop", DeviceKind::App);
    let caller = gateway.lets_in(laptop, &[Scope::Admin]).unwrap();
    let approval = gateway.with(|core| {
        let view = core.view();
        approve_by_hand(&view, &caller, rename()).unwrap()
    });
    let look = Look::new(gateway.clone());
    let ready = Rename::prepare(&look, &approval).await.unwrap();
    assert_eq!(gateway.index().state.devices[&laptop].name, "laptop");
    let outcome = gateway.with(|core| core.apply_approved(approval, ready));
    let done = Outcome {
        says: "laptop says Desk".to_owned(),
        renews_agent: false,
        awaits: None,
    };
    assert_eq!(outcome.unwrap(), Applied::Done(done));
    assert_eq!(gateway.index().state.devices[&laptop].name, "Desk");
    assert_eq!(
        (Rename::NAME, rename().subject()),
        ("rename", "desk".into())
    );
}

#[test]
fn a_yes_isnt_taken_from_who_is_out_or_lacks_a_scope_or_during_a_move() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let script = joins(gateway, 8, "script", DeviceKind::Script);
    let caller = gateway.lets_in(script, &[Scope::Manage]).unwrap();
    let yes = || {
        gateway.with(|core| {
            let view = core.view();
            let approved = says_yes(&view, &caller);
            let by_hand = approve_by_hand(&view, &caller, rename());
            assert_eq!(approved.is_ok(), by_hand.is_ok());
            approved.map(drop)
        })
    };
    let edits = |edit: fn(&mut meh_link::shared::Device)| {
        let edits = |state: &mut State| edit(state.devices.get_mut(&script).unwrap());
        bench.edits(edits).unwrap();
    };
    yes().unwrap();

    edits(|its| its.may = Some(["read", "operate", "manage"].map(str::to_owned).into()));
    let why = yes().unwrap_err().to_string();
    assert!(why.contains("doesn't have permission"), "{why}");
    edits(|its| its.may = None);
    yes().unwrap();

    edits(|its| its.suspended = Some(its.suspended_at(1)));
    assert!(matches!(yes(), Err(GatewayError::Suspended)));
    edits(|its| its.suspended = None);
    yes().unwrap();

    let moves = |moving| gateway.core().moves(moving);
    for moving in [
        Moving::Taking,
        Moving::From(script),
        Moving::To("desk".into()),
    ] {
        moves(moving);
        assert!(matches!(yes(), Err(GatewayError::Moving(_))));
    }
    moves(Moving::No);
    yes().unwrap();

    let nothing_named = gateway.with(|core| core.view().admits_all(&caller, &[]));
    nothing_named.unwrap_err();
    gateway.set(RemoveDevice { device: script }).unwrap();
    assert!(matches!(yes(), Err(GatewayError::NotPaired)));
}

#[test]
fn what_a_device_can_never_do_is_said_before_whats_turned_off() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let phone = joins(gateway, 8, "phone", DeviceKind::Phone);
    let turns_off_manage = |state: &mut State| {
        let its = state.devices.get_mut(&phone).unwrap();
        its.may = Some(BTreeSet::from(["read", "operate"].map(str::to_owned)));
    };
    let caller = gateway.lets_in(phone, &[Scope::Operate]).unwrap();
    bench.edits(turns_off_manage).unwrap();
    let whys = [
        [Scope::Manage, Scope::Install],
        [Scope::Install, Scope::Manage],
    ]
    .map(|scopes| {
        let why = gateway.with(|core| core.view().admits_all(&caller, &scopes));
        why.unwrap_err().to_string()
    });
    assert_eq!(whys[0], whys[1]);
    assert!(
        whys[0].contains("only the desktop app or gateway"),
        "{}",
        whys[0]
    );
}

#[test]
fn only_a_yes_by_hand_counts_as_using_the_device_when_its_done() {
    for is_by_hand in [true, false] {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let laptop = joins(gateway, 9, "laptop", DeviceKind::App);
        let caller = gateway.lets_in(laptop, &[Scope::Admin]).unwrap();
        gateway.with(|core| {
            let approval = if is_by_hand {
                approve_by_hand(&core.view(), &caller, rename()).unwrap()
            } else {
                let its = says_yes(&core.view(), &caller).unwrap();
                let id = its.id();
                core.save(While::ItsTheGateway, Keep::ForSure, |step| its.save(step))
                    .unwrap();
                approved(&core.view(), id).unwrap().unwrap()
            };
            assert_eq!(approval.request().is_none(), is_by_hand);
            let applied = core.apply_approved(approval, String::new()).unwrap();
            assert!(matches!(applied, Applied::Done(_)), "{applied:?}");
            let was_used = core
                .view()
                .mine::<notifications::State>()
                .has_heard_of(laptop);
            assert_eq!(was_used, is_by_hand);
        });
    }
}

#[test]
fn a_yes_comes_only_from_a_row_that_says_so_for_that_action() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Other {
        name: String,
    }
    impl GuardedAction for Other {
        const NAME: &'static str = "other";
        const SCOPES: &'static [Scope] = Rename::SCOPES;
        type Prepared = ();

        fn subject(&self) -> String {
            self.name.clone()
        }

        fn prompt(&self, _: &View) -> Result<std::result::Result<Prompt, Moot>> {
            Ok(Err(Moot::Gone(String::new())))
        }

        async fn prepare(_: &Look, _: &Approval<Self>) -> Result<()> {
            Ok(())
        }

        fn apply(_: &mut Step, _: Approval<Self>, (): ()) -> Result<Outcome> {
            unreachable!()
        }
    }
    let bench = Bench::new();
    let laptop = joins(&bench.gateway, 9, "laptop", DeviceKind::App);
    let caller = bench.gateway.lets_in(laptop, &[Scope::Admin]).unwrap();
    bench.gateway.with(|core| {
        let request = asked(&core.view());
        let looked = looked(&core.view(), &request);
        let id = request.id();
        let saves = |core: &mut Core, its: &StoredRequest| {
            let save = core.save(While::ItsTheGateway, Keep::ForSure, |step| its.save(step));
            save.unwrap();
        };
        let yes = |core: &mut Core| approved::<Rename>(&core.view(), id).unwrap();
        assert!(yes(core).is_none(), "nobody asked");
        saves(core, &request);
        assert!(yes(core).is_none(), "nobody said yes");
        let wrong = approve::<Other>(&core.view(), &caller, &request, &looked);
        assert!(wrong.is_err(), "it asks for something else");
        let its = says_yes_to(&core.view(), &caller, &request, &looked).unwrap();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| its.save(step))
            .unwrap();
        assert_eq!(yes(core).unwrap().action(), &rename());
        assert!(approved::<Other>(&core.view(), id).unwrap().is_none());
        let mut its = core.view().read(|db| one(db, id)).unwrap().unwrap();
        its.waits_again("it changed");
        saves(core, &its);
        assert!(yes(core).is_none(), "it asks again");
        let again = approve::<Rename>(&core.view(), &caller, &its, &looked).unwrap();
        assert!(matches!(again, Approved::Changed(_)), "that yes was used");
        its.is_declined();
        saves(core, &its);
        assert!(yes(core).is_none(), "somebody said no");
        assert!(approve::<Rename>(&core.view(), &caller, &its, &looked).is_err());
    });
}

#[test]
fn whats_done_for_a_thread_thats_gone_leaves_no_request_at_once() {
    let bench = Bench::new();
    let laptop = joins(&bench.gateway, 9, "laptop", DeviceKind::App);
    let caller = bench.gateway.lets_in(laptop, &[Scope::Admin]).unwrap();
    bench.gateway.with(|core| {
        let its = says_yes(&core.view(), &caller).unwrap();
        let id = its.id();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| its.save(step))
            .unwrap();
        let approval = approved::<Rename>(&core.view(), id).unwrap().unwrap();
        core.apply_approved(approval, String::new()).unwrap();
        assert_eq!(core.view().read(|db| one(db, id)).unwrap(), None);
    });
}

#[test]
fn files_of_extensions_and_skills_share_the_room_and_go_with_their_request() {
    let bench = Bench::new();
    let large = |byte: u8| vec![byte; 40 * 1024 * 1024];
    let keeps = |id, thread, action: &AnyAction| {
        bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                keep_files(step.tx(), (id, thread), action)
            })
        })
    };
    let counts = || {
        bench.gateway.with(|core| {
            let sql = "SELECT count(*) FROM permission_files";
            let count =
                |db: &rusqlite::Connection| Ok(db.query_row(sql, [], |row| row.get::<_, u32>(0))?);
            core.view().read(count).unwrap()
        })
    };
    let skills = |byte| [("sum".to_owned(), large(byte).into())].into();
    let has_skills = |byte| AnyAction::new(&rename()).with_skills(skills(byte));
    let mut request = bench.gateway.with(|core| asked(&core.view()));
    let (first, second) = (request.id(), PermissionId::made_at(2));
    let (one, other) = (request.thread(), ThreadId::made_at(2));
    let saves = |request: &StoredRequest, is: &str| {
        bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                let row = "INSERT INTO permissions VALUES (?1, ?2, '1', 1, ?3)";
                let (id, thread) = (request.id().to_string(), request.thread().to_string());
                let progress = serde_json::json!({"progress": {"is": is}}).to_string();
                step.tx().execute(row, (id, thread, progress)).unwrap();
                Ok(())
            })
        })
    };
    keeps(first, one, &has_skills(1)).unwrap();
    saves(&request, "waiting").unwrap();
    let package = Package::new("{}", "x".repeat(40 * 1024 * 1024));
    let has_package = AnyAction::new(&rename()).with_package(package);
    let why = keeps(second, other, &has_package).unwrap_err().to_string();
    assert!(why.contains("too much waits for an answer"), "{why}");
    assert_eq!(counts(), 1);
    let copy = Copy::of(files(&[("SKILL.md", "Hi", false)])).unwrap();
    let mut others = Look::new(bench.gateway.clone()).skill_files(other).unwrap();
    others.add(&sum_of_all(&copy.sums()), &copy).unwrap();
    let why = others.add("another", &copy).unwrap_err().to_string();
    assert!(why.contains("another version"), "{why}");
    let is_now = |is: &str| {
        let sql = "UPDATE permissions SET request = json_set(request, '$.progress.is', ?1)";
        let changed = bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                Ok(step.tx().execute(sql, [is]).unwrap())
            })
        });
        assert_eq!(changed.unwrap(), 1);
    };
    is_now("approved");
    let why = keeps(second, one, &has_package).unwrap_err().to_string();
    assert!(why.contains("too much waits for an answer"), "{why}");
    is_now("waiting");
    keeps(second, one, &has_package).unwrap();
    assert_eq!(counts(), 2);
    request.is_over("it's over");
    bench.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            request.goes(step)
        })
        .unwrap();
        let left = core
            .view()
            .read(|db| kept_files::skill_of_a_request(db, first, "sum"));
        assert_eq!(left.unwrap(), None);
    });
}
