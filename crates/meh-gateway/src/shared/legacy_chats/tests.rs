use super::*;
use crate::{
    components::{
        threads::reading::{get_thread, list_threads, search_titles},
        usage::{get_activity, get_usage},
    },
    shared::access::Caller,
    test_harness::{self, Bench, Laptop, Worker, summary},
    workflows::{index_stream::get_index, threads::searches},
};
use meh_link::{
    api::{
        KnownProject, Scope, WorkerInfo, WorkerRequest,
        devices::GetIndex,
        mcp::Links,
        threads::{GetThread, ListThreads, SearchThreads, SearchTitles},
        worker_rpc,
    },
    search::Results,
    shared::{ChatRoom, Project},
};
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use serde::Serialize;
use serde_json::json;

const OLDER: Links = Links {
    knows_chats: false,
    ..Links::OURS
};

struct Office {
    bench: Bench,
    laptop: Laptop,
    worker: Worker,
    chat: ChatId,
    thread: ThreadId,
}

fn hello(target: ThreadTarget, thread: ThreadId, knows_chats: bool) -> Report {
    let mut info = WorkerInfo::default();
    info.threads.knows_chats = knows_chats;
    let mut says = test_harness::hello(info, []);
    if let Report::Hello { threads, .. } = &mut says {
        threads.insert(thread, (target, summary(ProfileId::made_at(1))));
    }
    says
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let worker = Worker::joins(&bench.gateway, 2);
        let (chat, thread) = (ChatId::made_at(3), ThreadId::made_at(1));
        let edited = bench.edits(|state| {
            state.chats.insert(chat, ChatRoom::default());
        });
        edited.unwrap();
        worker.reports(&bench.gateway, hello(chat.into(), thread, true));
        Self {
            bench,
            laptop,
            worker,
            chat,
            thread,
        }
    }

    fn gateway(&self) -> Gateway {
        self.bench.gateway.clone()
    }

    fn caller(&self) -> Caller {
        let scopes = [Scope::Member];
        self.gateway().lets_in(self.laptop.id, &scopes).unwrap()
    }

    fn target(&self) -> ThreadTarget {
        self.gateway().index().threads[&self.thread].target
    }

    fn says(&self, reply: &impl Serialize, knows_chats: bool) {
        let said = serde_json::to_string(reply).unwrap();
        let id = self.chat;
        let (chat, project) = (
            format!("\"chat\":\"{id}\""),
            format!("\"project\":\"{id}\""),
        );
        let has = (said.contains(&chat), said.contains(&project));
        assert_eq!(has, (knows_chats, !knows_chats), "{said}");
    }
}

#[tokio::test]
async fn an_older_app_reads_a_chat_as_a_project_and_a_newer_one_doesnt() {
    let office = Office::new();
    let id = office.chat.as_project();
    for knows_chats in [false, true] {
        let index = GetIndex {
            knows_chats,
            ..GetIndex::OURS
        };
        let index = get_index(office.gateway(), office.caller(), index);
        let index = index.await.unwrap();
        office.says(&index, knows_chats);
        assert_eq!(index.knows_chats, knows_chats);
        let its = index.state.projects.get(&id).map(|its| its.is_for_chats);
        assert_eq!(its, (!knows_chats).then_some(true));
        assert_eq!(index.state.chats.contains_key(&office.chat), knows_chats);

        let (project, chat) = match knows_chats {
            true => (None, Some(office.chat)),
            false => (Some(id), None),
        };
        let listed = ListThreads {
            project,
            chat,
            knows_spaces: true,
            knows_chats,
            ..ListThreads::default()
        };
        let listed = list_threads(office.gateway(), office.caller(), listed);
        let listed = listed.await.unwrap();
        assert_eq!(listed.items.len(), 1);
        office.says(&listed, knows_chats);

        let titles = SearchTitles {
            words: summary(ProfileId::made_at(1)).title,
            project,
            chat,
            limit: None,
            knows_spaces: true,
            knows_chats,
        };
        let found = search_titles(office.gateway(), office.caller(), titles);
        office.says(&found.await.unwrap(), knows_chats);

        let one = GetThread {
            thread: office.thread,
            knows_spaces: true,
            knows_chats,
        };
        let one = get_thread(office.gateway(), office.caller(), one);
        office.says(&one.await.unwrap(), knows_chats);
    }
}

#[test]
fn an_older_device_gets_the_settings_with_chats_as_projects_before_it_says_anything() {
    let mut office = Office::new();
    let gateway = office.gateway();
    office.worker.comes_back_as(&gateway, OLDER);
    let orders = std::iter::from_fn(|| office.worker.orders.try_recv().ok());
    let state = orders.filter_map(|order| match order.what {
        GatewayRequest::State(its) => Some(its.state),
        _ => None,
    });
    let state = state.last().expect("it's told right away");
    assert!(state.chats.is_empty());
    assert!(state.projects[&office.chat.as_project()].is_for_chats);
}

#[test]
fn a_chat_that_an_older_device_reports_stays_a_chat() {
    let mut office = Office::new();
    let gateway = office.gateway();
    office.worker.comes_back_as(&gateway, OLDER);
    let as_project = office.chat.as_project().into();
    let says = hello(as_project, office.thread, false);
    office.worker.reports(&gateway, says);
    assert_eq!(office.target(), office.chat.into());

    let mut its = summary(ProfileId::made_at(1));
    its.seq += 1;
    let says = Report::Thread {
        thread: office.thread,
        target: as_project,
        summary: Box::new(its),
    };
    office.worker.reports(&gateway, says);
    assert_eq!(office.target(), office.chat.into());
}

#[test]
fn a_chat_that_only_an_older_device_knows_becomes_one_here() {
    let mut office = Office::new();
    let gateway = office.gateway();
    office.worker.comes_back_as(&gateway, OLDER);
    let its = ProjectId::made_at(8);
    let mut says = hello(its.into(), office.thread, false);
    if let Report::Hello { projects, .. } = &mut says {
        let known = KnownProject {
            name: "Chats".into(),
            remote: None,
            is_for_chats: true,
            is_folder: false,
        };
        projects.insert(its, known);
    }
    office.worker.reports(&gateway, says);
    let state = gateway.index().state;
    assert_eq!(office.target(), ChatId::from_project(its).into());
    assert!(state.chats.contains_key(&ChatId::from_project(its)));
    assert!(!state.projects.contains_key(&its));
}

#[test]
fn a_real_project_is_never_taken_for_a_chat() {
    let (chat, thread) = (ChatId::made_at(3), ThreadId::made_at(1));
    let real = chat.as_project();
    let state = State {
        projects: [(real, Project::default())].into(),
        chats: [(chat, ChatRoom::default())].into(),
        ..State::default()
    };
    let mut says = hello(real.into(), thread, false);
    normalize_report(&state, &mut says);
    let Report::Hello { threads, .. } = says else {
        panic!("it's still its hello");
    };
    assert_eq!(threads[&thread].0, real.into());
}

#[tokio::test]
async fn replaying_an_older_workers_chat_turn_counts_it_once_for_both_apps() {
    let mut office = Office::new();
    let gateway = office.gateway();
    office.worker.comes_back_as(&gateway, OLDER);
    let chat = office.chat;
    office.worker.reports(
        &gateway,
        hello(chat.as_project().into(), office.thread, false),
    );
    let turn = json!({
        "thread": office.thread, "number":1, "seq": 1, "project": chat,
        "profile": ProfileId::made_at(1), "choice": {"model": "m"}, "began_ms": 1,
        "ended_ms": 2, "end": "finished", "usage": {"input": 1, "output": 1, "cache_read": 0, "cache_write": 0},
    });
    for ask in [1, 2] {
        let turns = vec![serde_json::from_value(turn.clone()).unwrap()];
        let what = WorkerRequest::from(worker_rpc::TurnsUsed {
            ledger: "a".into(),
            turns,
        });
        office.worker.reports(&gateway, Report::Ask { ask, what });
        loop {
            if let GatewayRequest::Answered(answer) = office.worker.next_order().await.what {
                assert_eq!(answer.result.unwrap(), json!(1));
                break;
            }
        }
    }
    for knows_chats in [false, true] {
        let mut query = json!({"since":"0","knows_chats":knows_chats});
        let usage = get_usage(
            gateway.clone(),
            office.caller(),
            serde_json::from_value(query.clone()).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(usage.used.len(), 1);
        office.says(&usage, knows_chats);
        query[if knows_chats { "chat" } else { "project" }] = json!(chat);
        let activity = get_activity(
            gateway.clone(),
            office.caller(),
            serde_json::from_value(query).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(activity.projects.len() + activity.chats.len(), 1);
        if knows_chats {
            assert_eq!(activity.chats[0].id, chat);
            assert_eq!(activity.chats[0].amounts.tokens, 2);
        } else {
            assert_eq!(activity.projects[0].id, chat.as_project());
            assert_eq!(activity.projects[0].amounts.tokens, 2);
        }
    }
}

#[tokio::test]
async fn an_older_app_searches_a_chat_by_its_project_and_finds_only_what_is_there() {
    let mut office = Office::new();
    let gateway = office.gateway();
    let (web, other) = (ProjectId::made_at(5), ThreadId::made_at(6));
    let elsewhere = Report::Thread {
        thread: other,
        target: web.into(),
        summary: Box::new(summary(ProfileId::made_at(1))),
    };
    office.worker.reports(&gateway, elsewhere);
    let search = SearchThreads {
        words: "race".into(),
        project: Some(office.chat.as_project()),
        chat: None,
        space: None,
        kind: None,
        file: None,
        knows_spaces: true,
        knows_chats: false,
    };
    let mut answers = searches(&gateway, &office.caller().into(), &search);
    let chat = office.chat.into();
    let is_search = |what: &GatewayRequest| matches!(what, GatewayRequest::Search(its) if its.search.target() == Some(chat));
    let order = office.worker.is_asked(is_search).await;
    let found = [office.thread, other]
        .map(|thread| json!({"thread": thread, "seq": 1, "at_ms": 1, "line": "the race"}));
    office.worker.answers(&gateway, order, &found);
    let Some(Results::Hits { hits, threads, .. }) = answers.recv().await else {
        panic!("nothing found");
    };
    let hits: Vec<_> = hits.iter().map(|hit| hit.thread).collect();
    assert_eq!(hits, [office.thread]);
    office.says(&threads, false);
}

#[tokio::test]
async fn a_split_hello_and_thread_list_keep_the_older_workers_chat() {
    let mut office = Office::new();
    let gateway = office.gateway();
    office.worker.comes_back_as(&gateway, OLDER);
    let project = office.chat.as_project();
    let mut report = hello(project.into(), office.thread, false);
    let Report::Hello { threads, parts, .. } = &mut report else {
        panic!()
    };
    *parts = 1;
    let chunk = Report::Threads {
        threads: std::mem::take(threads),
        there: Default::default(),
    };
    office.worker.reports(&gateway, chunk);
    office.worker.reports(&gateway, report);
    assert_eq!(office.target(), office.chat.into());
    let what = worker_rpc::Threads {
        target: project.into(),
        only: None,
        in_its_group: false,
        with_families: false,
    }
    .into();
    office
        .worker
        .reports(&gateway, Report::Ask { ask: 1, what });
    loop {
        if let GatewayRequest::Answered(answer) = office.worker.next_order().await.what {
            office.says(&answer.result.unwrap(), false);
            break;
        }
    }
}
