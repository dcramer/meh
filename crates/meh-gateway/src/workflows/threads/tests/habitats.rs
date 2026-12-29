use super::super::{start_thread, waits_for_a_check};
use super::*;
use crate::shared::api::ToThread;
use meh_link::{
    api::{SuggestionAct, WorkerRequest, threads::ActOnSuggestion, worker_rpc},
    habitat::{HabitatKind, HabitatsThere, Sandboxes},
    hardware::Hardware,
};
use meh_proto::id::SuggestionId;

fn starts_in(kind: HabitatKind) -> impl Fn(&GatewayRequest) -> bool {
    move |what| {
        let its = match what {
            GatewayRequest::Start(start) => (HabitatKind::Worktree, &start.start),
            GatewayRequest::StartInSandbox(gateway_rpc::StartInSandbox { start }) => {
                (HabitatKind::Sandbox, &start.start)
            }
            _ => return false,
        };
        its.0 == kind && its.1.habitat == Some(kind)
    }
}

pub(super) fn says(home: &Home, on: &Worker, sandboxes: impl Into<Option<Sandboxes>>) {
    let mut info = home.gateway.index().workers[&on.id].clone();
    info.habitats = HabitatsThere {
        sandboxes: sandboxes.into(),
        ..HabitatsThere::default()
    };
    on.reports(&home.gateway, Report::Info { info });
}

pub(super) fn uses_sandboxes(home: &Home) {
    let picked = home.bench.edits(|state| {
        state.habitat = HabitatKind::Sandbox;
        let mut projects = state.projects.values_mut();
        projects.next().unwrap().remote = Some("https://github.com/acme/api.git".into());
        let mut profiles = state.profiles.values_mut();
        profiles.next().unwrap().account = Account::key("sk-1234");
    });
    picked.unwrap();
}

#[tokio::test]
async fn a_thread_starts_in_the_projects_habitat_where_that_can_be() {
    let mut home = Home::new();
    let _started = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Worktree)).await;

    uses_sandboxes(&home);
    home.start.id = ThreadId::made_at(2);
    let refused = home.starts().await.unwrap().unwrap_err();
    assert_eq!(refused.to_string(), "No device can run sandboxes yet");
    says(&home, &home.near, Sandboxes::Refused("no".into()));
    says(&home, &home.far, Sandboxes::Ready);
    let _started = home.starts();
    home.far.is_asked(starts_in(HabitatKind::Sandbox)).await;
}

#[tokio::test]
async fn a_subthread_lives_as_the_thread_above_it_whatever_was_picked_since() {
    let mut home = Home::new();
    home.lists();
    let above = home.start.id;
    home.start.parent = Some(above);
    home.start.id = ThreadId::made_at(2);
    uses_sandboxes(&home);
    let _started = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Worktree)).await;

    says(&home, &home.near, Sandboxes::Ready);
    let mut sandboxed = home.its();
    sandboxed.is_sandboxed = true;
    home.has(&home.near, &[(above, sandboxed)]);
    let back = home
        .bench
        .edits(|state| state.habitat = HabitatKind::Worktree);
    back.unwrap();
    home.start.id = ThreadId::made_at(3);
    let _started = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
}

fn keeps_to_worktrees(home: &Home, on: &Worker) {
    let picked = home.bench.edits(|state| {
        let device = state.devices.get_mut(&on.id).unwrap();
        device.habitat = Some(HabitatKind::Worktree);
    });
    picked.unwrap();
}

#[tokio::test]
async fn a_device_can_keep_to_worktrees_while_the_others_have_sandboxes() {
    let mut home = Home::new();
    uses_sandboxes(&home);
    keeps_to_worktrees(&home, &home.near);
    says(&home, &home.far, Sandboxes::Ready);
    home.start.on = Where::Computer { id: home.near.id };
    let _started = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Worktree)).await;
    home.start.id = ThreadId::made_at(2);
    home.start.on = Where::Computer { id: home.far.id };
    let _started = home.starts();
    home.far.is_asked(starts_in(HabitatKind::Sandbox)).await;

    says(&home, &home.near, Sandboxes::Ready);
    home.start.id = ThreadId::made_at(3);
    home.start.on = Where::Computer { id: home.near.id };
    home.start.habitat = Some(HabitatKind::Sandbox);
    let asked = start_thread(home.gateway.clone(), home.someone(), home.start.clone());
    let _starting = tokio::spawn(asked);
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
}

#[tokio::test]
async fn a_device_that_keeps_to_worktrees_is_no_way_out_of_a_sandbox() {
    let mut home = Home::new();
    uses_sandboxes(&home);
    keeps_to_worktrees(&home, &home.near);
    says(&home, &home.far, Sandboxes::Ready);
    let above = home.start.id;
    let mut sandboxed = home.its();
    sandboxed.is_sandboxed = true;
    home.has(&home.far, &[(above, sandboxed)]);
    home.start.parent = Some(above);
    home.start.id = ThreadId::made_at(2);
    home.start.on = Where::Computer { id: home.near.id };
    home.start.habitat = Some(HabitatKind::Worktree);
    let refused = home.starts().await.unwrap().unwrap_err();
    assert_eq!(refused.to_string(), "gpu-2 has to update to run sandboxes");
    says(&home, &home.near, Sandboxes::Ready);
    let _started = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
}

#[tokio::test]
async fn a_thread_goes_on_starting_in_the_habitat_it_was_sent_with() {
    let mut home = Home::new();
    uses_sandboxes(&home);
    says(&home, &home.near, Sandboxes::Ready);
    let _lost = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
    let back = home
        .bench
        .edits(|state| state.habitat = HabitatKind::Worktree);
    back.unwrap();
    home.restarts();
    home.near.comes_back(&home.gateway);
    let _again = home.starts();
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
}

#[tokio::test]
async fn a_thread_starts_as_the_app_showed_it_or_in_what_was_picked_since() {
    let mut home = Home::new();
    let picks = |home: &Home, habitat| {
        let picked = home.bench.edits(|state| state.habitat = habitat);
        picked.unwrap();
    };
    uses_sandboxes(&home);
    says(&home, &home.near, Sandboxes::Ready);
    for (at, shown, picked) in [
        (2, Some(HabitatKind::Sandbox), HabitatKind::Worktree),
        (3, Some(HabitatKind::Worktree), HabitatKind::Sandbox),
        (4, None, HabitatKind::Sandbox),
    ] {
        picks(&home, picked);
        home.start.id = ThreadId::made_at(at);
        home.start.habitat = shown;
        let asked = start_thread(home.gateway.clone(), home.someone(), home.start.clone());
        let _starting = tokio::spawn(asked);
        home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
    }
}

#[tokio::test]
async fn a_device_that_knows_no_sandboxes_splits_off_nothing_that_needs_one() {
    let home = Home::new();
    home.lists();
    uses_sandboxes(&home);
    let splits_off = || {
        let asked = ActOnSuggestion {
            thread: home.start.id,
            suggestion: SuggestionId::made_at(1),
            act: SuggestionAct::Start,
        };
        relayed::<_, ToThread>(home.gateway.clone(), home.someone(), asked)
    };
    says(&home, &home.near, None);
    let refused = splits_off().await.unwrap_err();
    assert_eq!(refused.to_string(), "gpu-2 has to update to run sandboxes");
    says(&home, &home.near, Sandboxes::Ready);
    let asked = tokio::spawn(splits_off());
    let mut near = home.near;
    near.is_asked(|what| matches!(what, GatewayRequest::Thread(_)))
        .await;
    asked.abort();
}

#[test]
fn a_subthread_waits_until_its_device_knows_if_it_has_a_gpu() {
    let home = Home::new();
    let waits = |tag: &str, still_looking| {
        let mut info = home.gateway.index().workers[&home.near.id].clone();
        info.hardware = Some(Hardware {
            still_looking,
            ..Hardware::default()
        });
        home.near.reports(&home.gateway, Report::Info { info });
        let start = StartThread {
            on: Where::Tag { tag: tag.into() },
            ..home.start.clone()
        };
        home.gateway
            .with(|core| waits_for_a_check(&core.view(), &start))
    };
    assert!(waits("gpu", true));
    assert!(!waits("big", true));
    assert!(!waits("gpu", false));
}

#[tokio::test]
async fn a_subthread_waits_until_its_device_knows_if_it_can_run_sandboxes() {
    let mut home = Home::new();
    uses_sandboxes(&home);
    says(&home, &home.near, Sandboxes::Ready);
    let mut sandboxed = home.its();
    sandboxed.is_sandboxed = true;
    home.has(&home.near, &[(home.start.id, sandboxed)]);
    says(&home, &home.near, Sandboxes::Checking);
    let below = StartThread {
        id: ThreadId::made_at(2),
        parent: Some(home.start.id),
        on: Where::Computer { id: home.near.id },
        ..home.start.clone()
    };
    let what = WorkerRequest::Start(worker_rpc::Start {
        start: Box::new(below),
        from: None,
        parcel: None,
    });
    home.near
        .reports(&home.gateway, Report::Ask { ask: 7, what });
    meh_testing::comes_to_rest().await;
    let is_settled = |what: &GatewayRequest| {
        matches!(what, GatewayRequest::Answered(_)) || starts_in(HabitatKind::Sandbox)(what)
    };
    assert!(home.near.wasnt_asked(is_settled), "it waits");
    says(&home, &home.near, Sandboxes::Ready);
    home.near.is_asked(starts_in(HabitatKind::Sandbox)).await;
}
