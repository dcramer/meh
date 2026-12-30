use super::*;
use crate::{
    api::{gateway_rpc, projects::ProjectsThere, threads::ThreadsThere, worker_rpc},
    shared::{Limits, State},
};
use meh_proto::id::{DeviceId, ProfileId, SpaceId, ThreadId};
use serde_json::json;

fn chat() -> ChatId {
    "00000000050000000000000000".parse().unwrap()
}

fn room() -> ChatRoom {
    ChatRoom {
        group: Some("Work".to_owned()),
        limits: Limits {
            subthreads: 3,
            depth: 1,
        },
        connectors: BTreeSet::new(),
        choices: [("own:notes".to_owned(), json!({"kept": true}))].into(),
    }
}

fn state() -> State {
    let web = Project {
        name: "web".to_owned(),
        ..Project::default()
    };
    State {
        projects: [(ProjectId::made_at(2), web)].into(),
        chats: [(chat(), room())].into(),
        ..State::default()
    }
}

fn listed(target: impl Into<ThreadTarget>) -> Listed {
    let summary = meh_testing::thread_summary("Fix race", ProfileId::made_at(1), 0);
    Listed::new(DeviceId::made_at(1), target, summary)
}

#[test]
fn a_chat_goes_to_an_older_one_and_back_with_all_it_has() {
    let ours = state();
    let mut older = ours.clone();
    older.chats_to_projects();
    assert!(older.chats.is_empty());
    let its = &older.projects[&chat().as_project()];
    assert_eq!((&*its.name, its.is_for_chats), ("Chats in Work", true));
    assert_eq!(
        (&its.choices, &its.limits),
        (&room().choices, &room().limits)
    );
    let sent = serde_json::to_string(&older).unwrap();
    let mut back: State = serde_json::from_str(&sent).unwrap();
    back.projects_to_chats();
    assert_eq!(back, ours);
    let once = back.clone();
    back.projects_to_chats();
    assert_eq!(back, once);
}

#[test]
fn a_real_project_wins_over_a_chat_with_its_id() {
    let mut state = state();
    let project = *state.projects.keys().next().unwrap();
    let same = ChatId::from_project(project);
    state.chats.insert(same, room());
    assert!(!state.is_legacy_chat(project));
    assert!(state.is_legacy_chat(chat().as_project()));
    assert_eq!(state.chat_ids(), [chat()].into());
    let target = ThreadTarget::from(project);
    assert_eq!(as_chat_in(&state.chat_ids())(target), target);
    state.chats_to_projects();
    assert_eq!(state.projects[&project].name, "web");
}

#[test]
fn only_a_chats_id_is_translated() {
    let (project, space) = (ProjectId::made_at(2), SpaceId::made_at(3));
    let chats = BTreeSet::from([chat()]);
    let to_chat = as_chat_in(&chats);
    for target in [project.into(), space.into()] {
        assert_eq!(as_project(target), target);
        assert_eq!(to_chat(target), target);
    }
    let older = as_project(chat().into());
    assert_eq!(older, chat().as_project().into());
    assert_eq!(to_chat(older), chat().into());
}

#[test]
fn an_index_for_an_older_app_has_chats_as_projects() {
    let thread = ThreadId::made_at(1);
    let (device, older) = (DeviceId::made_at(1), DeviceId::made_at(2));
    let mut index = Index {
        state: state(),
        threads: [(thread, listed(chat()))].into(),
        knows_chats: true,
        ..Index::default()
    };
    let knows = |knows_chats| WorkerInfo {
        threads: ThreadsThere {
            knows_chats,
            ..ThreadsThere::default()
        },
        ..WorkerInfo::default()
    };
    index.workers.insert(device, knows(true));
    index.workers.insert(older, knows(false));
    index.chats_to_projects();
    let said = serde_json::to_string(&index).unwrap();
    assert!(
        !said.contains(r#""chat":"#) && !said.contains(r#""chats":"#),
        "{said}"
    );
    let id = chat().as_project();
    assert_eq!(index.threads[&thread].target, id.into());
    assert!(index.workers[&device].projects.has.contains(&id));
    let older = &index.workers[&older];
    assert!(older.projects.has.is_empty(), "it can't have chats");
}

#[test]
fn a_device_has_chats_if_it_knows_them_or_listed_the_older_id() {
    let info = |knows_chats, has: &[ProjectId]| WorkerInfo {
        threads: ThreadsThere {
            knows_chats,
            ..ThreadsThere::default()
        },
        projects: ProjectsThere {
            has: has.iter().copied().collect(),
            ..ProjectsThere::default()
        },
        ..WorkerInfo::default()
    };
    assert!(info(true, &[]).takes_chat(chat()));
    assert!(info(false, &[chat().as_project()]).takes_chat(chat()));
    assert!(!info(false, &[]).takes_chat(chat()));
}

#[test]
fn what_a_device_asks_is_translated_wherever_it_names_a_target() {
    let search = SearchThreads {
        words: "race".to_owned(),
        chat: Some(chat()),
        project: None,
        space: None,
        kind: None,
        file: None,
        knows_spaces: true,
        knows_chats: true,
    };
    let finished = |from: ThreadTarget| {
        let its = json!({
            "thread": ThreadId::made_at(1), "parent": ThreadId::made_at(2), "title": "a",
            "summary": "b",
        });
        let its: Finished = serde_json::from_value(its).unwrap();
        gateway_rpc::Finished {
            finished: its.from(Some(from)),
        }
    };
    let chats = BTreeSet::from([chat()]);
    let to_chat = as_chat_in(&chats);
    let asks: [WorkerRequest; 4] = [
        worker_rpc::Search {
            search: search.clone(),
            in_group_of: None,
        }
        .into(),
        worker_rpc::Search {
            search: SearchThreads {
                words: "race".to_owned(),
                knows_spaces: true,
                knows_chats: true,
                ..SearchThreads::default()
            },
            in_group_of: Some(chat().into()),
        }
        .into(),
        worker_rpc::Computers {
            target: chat().into(),
        }
        .into(),
        finished(chat().into()).into(),
    ];
    for ours in asks {
        let mut its = ours.clone();
        its.retarget(&as_project);
        let sent = serde_json::to_value(&its).unwrap().to_string();
        assert!(!sent.contains("chat\":"), "{sent}");
        assert!(sent.contains(&chat().to_string()), "{sent}");
        its.retarget(&to_chat);
        assert_eq!(its, ours);
    }
}

fn start() -> StartThread {
    serde_json::from_value(json!({
        "id": ThreadId::made_at(5), "on":{"on":"anywhere"}, "profile":ProfileId::made_at(1),
        "chat":chat(),"choice":{"model":"m"},"content":[]
    }))
    .unwrap()
}

#[test]
fn every_chat_order_round_trips_through_an_old_peer() {
    let start = gateway_rpc::Start {
        start: Box::new(start()),
        from: None,
        extension: None,
        parcel: None,
        in_another_project: false,
        automation: None,
    };
    let thread = start.start.id;
    let worker = gateway_rpc::Worker {
        command: worker_commands::Skills {
            target: chat().into(),
            profile: start.start.profile,
            thread: None,
        }
        .into(),
    };
    let others = gateway_rpc::Others {
        thread,
        waits: vec![],
        are: [(thread, Some(listed(chat())))].into(),
    };
    let search = SearchThreads {
        chat: Some(chat()),
        project: None,
        space: None,
        kind: None,
        file: None,
        words: "race".into(),
        knows_spaces: true,
        knows_chats: true,
    };
    let orders: [GatewayRequest; 5] = [
        start.clone().into(),
        gateway_rpc::StartInSandbox { start }.into(),
        worker.into(),
        others.into(),
        gateway_rpc::Search {
            search,
            targets: Some(vec![chat().into()]),
        }
        .into(),
    ];
    for order in orders {
        let mut sent = order.clone();
        sent.chats_to_projects();
        let wire = serde_json::to_string(&sent).unwrap();
        assert!(
            wire.contains(&format!(r#""project":"{}""#, chat())),
            "{wire}"
        );
        assert!(!wire.contains(r#""chat":"#), "{wire}");
        let mut received: GatewayRequest = serde_json::from_str(&wire).unwrap();
        received.projects_to_chats(&state().chat_ids());
        assert_eq!(received, order);
    }
}

#[test]
fn requests_about_a_chat_keep_their_scope_and_thread_when_the_gateway_is_older() {
    let start = start();
    let (thread, target) = (start.id, start.target);
    let asks: [WorkerRequest; 6] = [
        worker_rpc::Profiles {
            target,
            only: Some(start.profile),
        }
        .into(),
        worker_rpc::Projects { target }.into(),
        worker_rpc::Threads {
            target,
            only: Some([thread].into()),
            in_its_group: false,
            with_families: true,
        }
        .into(),
        worker_rpc::Start {
            start: Box::new(start),
            from: None,
            parcel: None,
        }
        .into(),
        worker_rpc::Permission {
            thread,
            call: "one".into(),
            change: "enable".into(),
            with: json!({}),
        }
        .into(),
        worker_rpc::WantSkill {
            thread,
            skill: "review".into(),
            was_found: true,
        }
        .into(),
    ];
    for what in asks {
        let ours = Report::Ask { ask: 1, what };
        let mut sent = ours.clone();
        sent.retarget(&as_project);
        let wire = serde_json::to_string(&sent).unwrap();
        assert!(!wire.contains(r#""chat":"#), "{wire}");
        let mut back: Report = serde_json::from_str(&wire).unwrap();
        back.retarget(&as_chat_in(&state().chat_ids()));
        assert_eq!(back, ours);
    }
}
