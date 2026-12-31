use super::{
    home::{API, Home, ITS_OWN, OURS, has, on, with_all_there_is},
    why,
};
use crate::{
    GatewayError, Keep, While,
    base::secrets::SecretId,
    components::{agents::have_some_leftover, threads},
    shared::{access::is_for, api::listens},
    test_harness::{Worker, at_once, summary},
    workflows::threads::see_in_panel,
};
use axum::http::HeaderMap;
use meh_link::{
    api::{
        GatewayRequest, News, PanelItem, Report, Scope, ScreenRef, ThreadCommand, gateway_rpc,
        panel_unseen::MarkPanelSeen,
        threads::{FollowThread, There},
        usage::{Ended, TurnUsed},
    },
    shared::{Profile, Project, State},
    trust_alert::TrustAlert,
};
use meh_proto::{
    event::{ModelChoice, Usage},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use std::collections::BTreeSet;
use tokio::sync::watch;

fn all(some: &[ThreadId]) -> BTreeSet<ThreadId> {
    some.iter().copied().collect()
}

#[tokio::test]
async fn the_new_one_is_what_the_old_one_was() {
    let home = Home::whose_new_one_has(&OURS);
    let before = home.gateway().index().state.devices.clone();
    let (old, new) = (&before[&home.old.id], &before[&home.new.id]);
    home.replaces().unwrap();
    let devices = home.gateway().index().state.devices.clone();
    assert!(!devices.contains_key(&home.old.id));
    let its = &devices[&home.new.id];
    assert_eq!((&its.name, &its.group), (&old.name, &old.group));
    assert_eq!((&its.tags, its.no_threads), (&old.tags, old.no_threads));
    assert_eq!((its.most_turns, &its.key), (old.most_turns, &new.key));
    assert_eq!((its.habitat, old.habitat.is_some()), (old.habitat, true));
    assert!(its.concerns.is_empty(), "its question is settled");
    assert_eq!(home.bench.audited(), ["put tower 2 in the place of tower"]);
}

#[tokio::test]
async fn threads_the_new_one_has_go_on_there_and_never_leave_the_list() {
    let mut home = Home::whose_new_one_has(&OURS);
    let (_, mut news) = home.gateway().news();
    let before = home.gateway().index().notifications.clone();
    assert!(before.unread.contains_key(&OURS[0]));
    let was = home.listed();
    home.replaces().unwrap();
    assert_eq!(home.on(home.new.id), all(&OURS));
    for (id, listed) in home.listed() {
        assert_eq!(listed.summary, was[&id].summary);
    }
    let gone = |news: &News| matches!(news, News::ThreadGone { .. });
    let mut told = std::iter::from_fn(|| news.try_recv().ok());
    assert!(!told.any(|(_, it)| gone(&it)));
    assert_eq!(home.gateway().index().notifications, before);
    assert!(
        !home.gateway().is_linked(home.new.id),
        "it says again what it has"
    );

    home.new_comes_back_with(&OURS);
    assert_eq!(home.on(home.new.id), all(&OURS));
    let unread = &home.gateway().index().notifications.unread;
    assert!(unread.contains_key(&OURS[0]));
}

#[test]
fn threads_have_the_folders_of_the_new_one() {
    let home = Home::whose_new_one_has(&OURS[..1]);
    let on = |worker: &Worker, thread, branch: &str| {
        let there = There {
            branch: Some(branch.into()),
            ..There::default()
        };
        worker.reports(home.gateway(), Report::There { thread, there });
    };
    on(&home.new, OURS[0], "meh/new");
    home.replaces().unwrap();
    let branch = home.listed()[&OURS[0]].there.branch.clone();
    assert_eq!(branch.as_deref(), Some("meh/new"));
}

#[tokio::test]
async fn threads_the_new_one_lacks_go_only_once_it_said_so() {
    for has in [&OURS[..2], &[]] {
        let mut home = Home::whose_new_one_has(has);
        home.replaces().unwrap();
        assert_eq!(home.on(home.new.id), all(&OURS));
        home.new_comes_back_with(has);
        assert_eq!(home.on(home.new.id), all(has));
        assert_eq!(home.bench.after_a_restart(), home.bench.shown());
    }
}

#[tokio::test]
async fn threads_stay_while_the_new_one_is_off_and_after_a_restart() {
    let mut home = Home::whose_new_one_has(&OURS);
    home.gateway().unlink(home.new.id, home.new.link);
    home.replaces().unwrap();
    let again = home.bench.opened_again();
    assert_eq!(on(&again, home.new.id), all(&OURS));
    assert!(!again.index().workers[&home.new.id].online);
    let unread = &again.index().notifications.unread;
    assert!(unread.contains_key(&OURS[0]));

    home.new.comes_back(&again);
    home.new.reports(&again, has("tower", &OURS));
    assert_eq!(on(&again, home.new.id), all(&OURS));
}

#[tokio::test]
async fn only_what_the_new_one_has_on_screen_is_new() {
    let mut home = Home::whose_new_one_has(&OURS[..1]);
    let gateway = home.gateway().clone();
    let screens = vec![ScreenRef {
        by: "browser".into(),
        id: "a".into(),
    }];
    let there = There {
        screens: screens.clone(),
        ..There::default()
    };
    let says = |by: &Worker, thread: ThreadId| {
        let there = there.clone();
        by.reports(&gateway, Report::There { thread, there });
    };
    home.old.comes_back(&gateway);
    for thread in &OURS[..2] {
        says(&home.old, *thread);
        let seen = PanelItem::Screen(screens[0].clone());
        let seen = MarkPanelSeen {
            thread: *thread,
            what: seen,
        };
        let by = gateway.lets_in(home.laptop, &[Scope::Admin]).unwrap();
        at_once(see_in_panel(gateway.clone(), by, seen)).unwrap();
    }
    says(&home.new, OURS[0]);
    gateway.unlink(home.old.id, home.old.link);
    home.replaces().unwrap();
    let new = OURS[..2].iter().map(|thread| {
        let listed = &home.listed()[thread];
        let new = listed.whats_new.as_ref().unwrap().screens().to_vec();
        (listed.there.screens.clone(), new)
    });
    let its_own = (screens.clone(), screens);
    assert_eq!(new.collect::<Vec<_>>(), [its_own, (vec![], vec![])]);
}

#[tokio::test]
async fn the_old_one_takes_nothing_when_it_comes_back() {
    let mut home = Home::whose_new_one_has(&OURS);
    home.replaces().unwrap();
    let gateway = home.gateway().clone();
    let refused = gateway.lets_in(home.old.id, &[Scope::Member]);
    assert!(matches!(refused, Err(GatewayError::NotPaired)));
    let before = home.bench.everything();
    let (link, orders) = gateway.link(home.old.id);
    assert!(orders.is_closed() && !gateway.is_linked(home.old.id));
    let hello = has("tower", &OURS);
    assert!(
        !gateway
            .report(home.old.id, link, vec![hello.clone()])
            .unwrap()
    );
    let link = home.old.link;
    assert!(!gateway.report(home.old.id, link, vec![hello]).unwrap());
    assert_eq!(home.bench.everything(), before);
    home.new_comes_back_with(&OURS);
    assert_eq!(home.on(home.new.id), all(&OURS));
}

#[tokio::test]
async fn an_old_one_that_joins_again_has_what_the_new_one_lacks() {
    for says_first in [true, false] {
        let mut home = Home::whose_new_one_has(&OURS[..1]);
        home.replaces().unwrap();
        let gateway = home.gateway().clone();
        let third = Worker::joins(&gateway, 4);
        if says_first {
            third.reports(&gateway, has("tower", &OURS));
            assert_eq!(home.on(home.new.id), all(&OURS));
        }
        home.new_comes_back_with(&OURS[..1]);
        if !says_first {
            assert_eq!(home.on(home.new.id), all(&OURS[..1]));
            third.reports(&gateway, has("tower", &OURS));
        }
        assert_eq!(home.on(home.new.id), all(&OURS[..1]));
        assert_eq!(home.on(third.id), all(&OURS[1..]));
        assert!(gateway.is_linked(third.id), "it's not cut off for that");
    }
}

#[tokio::test]
async fn an_old_one_thats_on_keeps_its_place() {
    let mut home = Home::whose_new_one_has(&OURS);
    let gateway = home.gateway().clone();
    home.old.comes_back(&gateway);
    let refused = why(home.replaces());
    assert_eq!(refused, "tower is online, so nothing can take its place");
    home.old.reports(&gateway, has("tower", &OURS));
    assert_eq!(why(home.replaces()), refused);
    assert_eq!(home.on(home.old.id), all(&OURS));
}

#[tokio::test]
async fn a_thread_deleted_while_the_old_one_was_off_stays_deleted() {
    let mut home = Home::new();
    tokio::spawn(home.gateway().clone().works());
    home.is_deleted(OURS[1]).await;
    let left = all(&[OURS[0], OURS[2]]);
    let gateway = home.gateway().clone();
    home.new.reports(&gateway, has("tower", &OURS));
    let summary = || Box::new(summary(ProfileId::made_at(1)));
    let says = Report::Thread {
        thread: OURS[1],
        target: (*API).into(),
        summary: summary(),
    };
    home.new.reports(&gateway, says.clone());
    let shown: BTreeSet<_> = home.listed().into_keys().collect();
    assert_eq!(shown, left);

    home.replaces().unwrap();
    assert_eq!(home.on(home.new.id), left);
    home.new_comes_back_with(&OURS);
    home.new.reports(&gateway, says);
    assert_eq!(home.on(home.new.id), left);
    let deletes = |what: &GatewayRequest| {
        let delete = ThreadCommand::Delete.into();
        matches!(what, GatewayRequest::Thread(gateway_rpc::Thread { thread, command, .. })
            if *thread == OURS[1] && *command == delete)
    };
    home.new.is_asked(deletes).await;
    home.new
        .reports(&gateway, Report::ThreadGone { thread: OURS[1] });
    assert!(home.bench.still_to_delete(home.new.id).is_empty());
}

#[tokio::test]
async fn a_thread_deleted_as_the_old_one_is_replaced_is_deleted_on_the_new_one() {
    let home = Home::whose_new_one_has(&OURS);
    home.replaces().unwrap();
    home.is_deleted(OURS[0]).await;
    assert_eq!(home.bench.still_to_delete(home.new.id), [OURS[0]]);
    assert_eq!(home.on(home.new.id), all(&OURS[1..]));
}

#[tokio::test]
async fn a_thread_whose_start_wasnt_answered_goes_to_the_new_one() {
    let home = Home::whose_new_one_has(&OURS);
    let late = ThreadId::made_at(7);
    let old = home.old.id;
    let placed = home.gateway().with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            threads::goes_to(
                step,
                late,
                old,
                (None, meh_link::habitat::HabitatKind::Worktree),
            )
        })
    });
    placed.unwrap();
    home.replaces().unwrap();
    let goes_to = home.gateway().core().parts.threads.starts.placed_on(late);
    assert_eq!(goes_to.unwrap(), Some(home.new.id));
}

#[tokio::test]
async fn an_open_thread_goes_on_when_the_new_one_connects() {
    let mut home = Home::whose_new_one_has(&OURS);
    let gateway = home.gateway().clone();
    let watches = |on| {
        move |what: &GatewayRequest| {
            matches!(what, GatewayRequest::Watch(gateway_rpc::Watch { thread, watch })
                if *thread == OURS[0] && *watch == on)
        }
    };
    let caller = gateway.lets_in(gateway.id(), &[Scope::Read]).unwrap();
    let asked = FollowThread {
        thread: OURS[0],
        after: 0,
        turns: None,
        widgets: false,
        widgets_after: None,
    };
    let (_until_out, session) = watch::channel(());
    let its = (gateway, caller, asked);
    let headers = HeaderMap::new();
    let open = listens(its, session, &headers, threads::follow_thread);
    let open = open.await.unwrap();
    home.replaces().unwrap();
    home.new_comes_back_with(&OURS);
    home.new.is_asked(watches(true)).await;
    drop(open);
    home.new.is_asked(watches(false)).await;
}

#[tokio::test]
async fn the_new_ones_own_threads_stay() {
    let mut home = Home::whose_new_one_has(&[OURS[0], *ITS_OWN]);
    assert_eq!(home.on(home.new.id), all(&[*ITS_OWN]));
    home.replaces().unwrap();
    let both = all(&[OURS[0], OURS[1], OURS[2], *ITS_OWN]);
    assert_eq!(home.on(home.new.id), both);
    home.new_comes_back_with(&[OURS[0], *ITS_OWN]);
    assert_eq!(home.on(home.new.id), all(&[OURS[0], *ITS_OWN]));
}

#[tokio::test]
async fn a_stop_at_any_write_leaves_all_of_the_old_one_or_all_of_the_new_one() {
    let home = with_all_there_is();
    let refused = home.bench.refused_at_each_write(|| home.replaces());
    assert!(refused > 10, "{refused}");
    let gateway = home.gateway();
    let old = home.old.id;
    let named_in = home.tables_that_name(old);
    assert_eq!(named_in, ["gone", "kept"].map(str::to_owned).into());
    let core = gateway.core();
    assert_eq!(have_some_leftover(&core.parts.agents), [home.new.id]);
    assert_eq!(
        core.parts.projects.made_on().values().collect::<Vec<_>>(),
        [&Some(home.new.id)]
    );
    assert_eq!(
        core.parts
            .projects
            .brought_by()
            .values()
            .collect::<Vec<_>>(),
        [&Some(home.new.id)]
    );
}

#[tokio::test]
async fn sent_twice_it_does_the_same_once() {
    let home = with_all_there_is();
    home.replaces().unwrap();
    let before = home.bench.everything();
    home.replaces().unwrap();
    assert_eq!(home.bench.everything(), before);
    let renamed = home.bench.edits(|state| {
        let its = state.devices.get_mut(&home.new.id).unwrap();
        its.name = "attic".into();
    });
    renamed.unwrap();
    let before = home.bench.everything();
    home.replaces().unwrap();
    assert_eq!(home.bench.everything(), before);
}

#[tokio::test]
async fn only_someone_who_may_puts_a_device_in_the_place_of_one_on_that_computer() {
    let home = Home::whose_new_one_has(&OURS);
    let gateway = home.gateway().clone();
    let (laptop, old, new) = (home.laptop, home.old.id, home.new.id);
    let elsewhere = Worker::joins(&gateway, 5);
    elsewhere.reports(&gateway, has("attic", &[]));
    let says_nothing = Worker::joins(&gateway, 6);
    let before = home.bench.everything();
    let refused = |by, new, old| why(home.replaces_as(by, new, old));

    for other in [elsewhere.id, says_nothing.id] {
        let refused = refused(laptop, other, old);
        assert!(
            refused.contains("isn't the same computer as tower"),
            "{refused}"
        );
    }
    assert!(refused(laptop, new, gateway.id()).contains("your gateway"));
    assert!(
        refused(new, new, old).contains("this device itself"),
        "it's asked about"
    );
    let never_there = DeviceId::made_at(77);
    for (new, old) in [(new, never_there), (never_there, old)] {
        let gone = home.replaces_as(laptop, new, old).unwrap_err();
        assert!(gone.to_string().contains("was removed"), "{gone}");
    }
    home.replaces_as(laptop, laptop, old).unwrap_err();
    home.replaces_as(laptop, old, old).unwrap_err();
    assert_eq!(home.bench.everything(), before);
}

#[tokio::test]
async fn the_new_one_never_has_the_keys_of_another_group() {
    let mut home = Home::new();
    let gateway = home.gateway().clone();
    let harness = Harness::Codex;
    for (ends, group) in [("0ff1", "Office"), ("4f2a", "Home")] {
        let key = format!("sk-good-{ends}");
        let id = ProfileId::made_at(1);
        let name = SecretId::Key { profile: id };
        let account = Account::key(&key);
        let profile = Profile {
            name: group.into(),
            harness,
            account,
            group: Some(group.into()),
        };
        let project = Project {
            name: group.into(),
            group: Some(group.into()),
            ..Project::default()
        };
        let added = home.bench.edits(|state| {
            state.profiles.insert(id, profile);
            state.projects.insert(ProjectId::made_at(1), project);
            let its = state.devices.get_mut(&home.new.id).unwrap();
            its.group = Some("Lab".into());
            let old = state.devices.get_mut(&home.old.id).unwrap();
            old.no_threads = false;
        });
        added.unwrap();
        home.bench.is_given(&name, &key).unwrap();
    }
    home.new.reports(&gateway, has("tower", &OURS));
    let new = home.new.id;
    let lent = || {
        let core = gateway.core();
        let lent = core.links.get(&new)?.lent.clone()?;
        Some(lent.lent.0.into_values().collect::<BTreeSet<_>>())
    };
    assert_eq!(lent(), Some(BTreeSet::new()));
    let sees = |state: &State| {
        let all = state.projects.iter();
        let its = all.filter(|(id, it)| !it.is_for_chats && is_for(state, new, **id));
        its.map(|(_, it)| it.name.clone()).collect::<Vec<_>>()
    };
    assert!(sees(&gateway.index().state).is_empty());
    let lends = |what: &GatewayRequest| matches!(what, GatewayRequest::Lend(_));
    home.new.is_asked(lends).await;
    let (_, mut news) = gateway.news();
    home.replaces().unwrap();
    while let Ok((_, news)) = news.try_recv() {
        if let News::State { state, .. } = news {
            assert_eq!(sees(&state), ["Office"]);
        }
    }
    assert!(!gateway.is_linked(new), "it has to connect again first");
    assert!(home.new.wasnt_asked(lends));
    home.new_comes_back_with(&OURS);
    assert_eq!(lent(), Some(["sk-good-0ff1".to_owned()].into()));
}

#[tokio::test]
async fn a_new_one_that_isnt_trusted_stays_out() {
    let home = Home::whose_new_one_has(&OURS);
    let is_out = home.bench.edits(|state| {
        let its = state.devices.get_mut(&home.new.id).unwrap();
        its.concerns.insert(TrustAlert::CopiedKey, 2);
        its.suspended = Some(its.suspended_at(2));
    });
    is_out.unwrap();
    let its = || home.gateway().index().state.devices[&home.new.id].clone();
    let suspended = its().suspended;
    assert_eq!(suspended.unwrap().why, Some(TrustAlert::CopiedKey));
    home.replaces().unwrap();
    assert_eq!((its().name.as_str(), its().suspended), ("tower", suspended));
}

#[tokio::test]
async fn usage_the_old_device_reported_stays_with_its_replacement() {
    let home = Home::whose_new_one_has(&[]);
    let book = home.gateway().core().parts.usage.clone();
    let turn = TurnUsed {
        number: 1,
        thread: OURS[0],
        parent: None,
        seq: 1,
        target: (*API).into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "big".into(),
            effort: None,
        },
        began_ms: 1,
        ended_ms: 2,
        end: Ended::Finished,
        usage: Usage {
            output: 5,
            ..Usage::default()
        }
        .into(),
        by_itself: false,
        rests: vec![],
        pull_request: None,
        did: None,
        made: None,
    };
    book.take(home.old.id, "a", &[turn]).unwrap();
    home.replaces().unwrap();
    assert_eq!(book.devices().unwrap(), [home.new.id].into());
    let used = book.used(&[0]).unwrap();
    assert_eq!(used[0].usage.output, 5);
}
