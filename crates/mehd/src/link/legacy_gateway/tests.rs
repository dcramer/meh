use super::*;
use meh_link::{
    api::{WorkerInfo, gateway_rpc},
    shared::Project,
};
use meh_proto::{
    id::{ProfileId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
use std::collections::BTreeMap;

fn chat() -> ChatId {
    "00000000050000000000000000".parse().unwrap()
}

fn threads(at: u64, target: ThreadTarget) -> Report {
    let summary = meh_testing::thread_summary("Plan a trip", ProfileId::made_at(1), 0);
    Report::Threads {
        threads: [(ThreadId::made_at(at), (target, summary))].into(),
        there: BTreeMap::new(),
    }
}

fn hello() -> Report {
    Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: Default::default(),
        there: BTreeMap::new(),
        parts: 2,
    }
}

#[test]
fn an_older_gateway_hears_of_a_chat_as_a_project_for_chats() {
    let real = ProjectId::made_at(9);
    let mut reports = [
        threads(1, chat().into()),
        threads(2, real.into()),
        hello(),
        threads(3, chat().into()),
    ];
    let mut linked: Linked = serde_json::from_str(r#"{"link":1}"#).unwrap();
    let mut legacy = LegacyGateway::for_link(&linked).unwrap();
    linked.knows_chats = true;
    assert!(LegacyGateway::for_link(&linked).is_none());
    for report in &mut reports {
        legacy.report_as_known(&State::default(), report);
    }
    let sent = serde_json::to_string(&reports).unwrap();
    assert!(!sent.contains("\"chat\""), "{sent}");
    let Report::Hello { projects, .. } = &reports[2] else {
        panic!("{sent}");
    };
    assert_eq!(projects.keys().collect::<Vec<_>>(), [&chat().as_project()]);
    let its = &projects[&chat().as_project()];
    assert_eq!((its.is_for_chats, &*its.name), (true, "Chats"));
}

#[test]
fn what_an_older_gateway_says_of_chats_becomes_ours() {
    let id = chat().as_project();
    let project = Project {
        name: "Chats".into(),
        is_for_chats: true,
        ..Project::default()
    };
    let state = Box::new(State {
        projects: [(id, project)].into(),
        ..State::default()
    });
    let mut what = GatewayRequest::from(gateway_rpc::State { state });
    normalize_order(&State::default(), &mut what);
    let GatewayRequest::State(its) = &what else {
        panic!("it's still the settings");
    };
    assert!(its.state.projects.is_empty());
    assert!(its.state.chats.contains_key(&chat()));
    let known = its.state.clone();

    let (thread, parent) = (ThreadId::made_at(1), ThreadId::made_at(2));
    let finished = serde_json::json!({
        "thread": thread, "parent": parent, "title": "a", "summary": "b", "from_project": id,
    });
    let finished = serde_json::from_value(finished).unwrap();
    let mut what = GatewayRequest::from(gateway_rpc::Finished { finished });
    normalize_order(&known, &mut what);
    let GatewayRequest::Finished(its) = what else {
        panic!("it's still the news");
    };
    assert_eq!(its.finished.from_target(), Ok(Some(chat().into())));
}
