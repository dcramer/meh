use super::*;
use crate::sidebar::tests::Bench;
use meh_proto::{event::Archived, id::PermissionId, thread::Needs};

const NONE: [ThreadId; 0] = [];

struct App {
    beside: Beside,
    index: Index,
}

impl App {
    fn new(index: Index) -> Self {
        let beside = Beside::default();
        Self { beside, index }
    }

    fn opens(&mut self, open: impl IntoIterator<Item = ThreadId>) -> Vec<ThreadId> {
        self.beside.is_open(open.into_iter().collect());
        self.asks()
    }

    fn asks(&mut self) -> Vec<ThreadId> {
        self.beside.needs(&mut self.index, BTreeSet::new());
        self.beside.asks(&self.index)
    }

    fn hears(&mut self, news: News) -> Vec<ThreadId> {
        self.beside.hears(&mut self.index, news);
        self.asks()
    }

    fn connects(&mut self, index: &Index) -> Vec<ThreadId> {
        let index = Box::new(index.clone());
        self.hears(News::All { index })
    }

    fn gets(&mut self, thread: ThreadId, from: &Index) -> Vec<ThreadId> {
        let top = families(&from.threads, &[thread].into());
        let its = top.into_iter().map(|id| (id, from.threads[&id].clone()));
        let threads = its.collect();
        self.beside.came(&mut self.index, thread, Ok(threads));
        self.asks()
    }

    fn hears_its_gone(&mut self, thread: ThreadId) {
        let message = "no such thread".into();
        let code = ErrorCode::NoThread;
        let error = ClientError::Refused { code, message };
        self.beside.came(&mut self.index, thread, Err(error));
    }

    fn has(&self) -> Vec<ThreadId> {
        self.index.threads.keys().copied().collect()
    }
}

struct Gateway {
    all: Index,
    list: Index,
    old: ThreadId,
    below: ThreadId,
    new: ThreadId,
}

impl Gateway {
    fn new() -> Self {
        let mut bench = Bench::new();
        let is_old = |s: &mut meh_proto::thread::Summary| s.archived = Some(Archived::ByHand);
        let old = bench.thread("Old", is_old);
        let below = bench.thread("Below it", |s| {
            is_old(s);
            s.parent = Some(old);
        });
        let new = bench.thread("New", |_| {});
        let all = bench.index;
        let mut list = all.clone();
        list.threads.retain(|id, _| *id == new);
        Self {
            all,
            list,
            old,
            below,
            new,
        }
    }

    fn renamed(&self, thread: ThreadId, title: &str) -> Box<Listed> {
        let mut listed = self.all.threads[&thread].clone();
        listed.summary.title = title.into();
        Box::new(listed)
    }
}

#[test]
fn an_old_thread_is_there_with_its_family_while_its_open() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.list.clone());
    assert_eq!(app.opens([gateway.new]), NONE, "it's on the list");
    assert_eq!(app.opens([gateway.below]), [gateway.below]);
    assert_eq!(app.asks(), NONE, "it asks once");
    assert_eq!(app.gets(gateway.below, &gateway.all), NONE);
    assert_eq!(app.has(), [gateway.old, gateway.below, gateway.new]);
    assert_eq!(app.opens([gateway.new]), NONE);
    assert_eq!(app.index, gateway.list, "as if it had just connected");
}

#[test]
fn an_open_thread_stays_when_it_leaves_the_list_and_is_asked_for() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.all.clone());
    assert_eq!(app.opens([gateway.old]), NONE);
    let threads = vec![gateway.old, gateway.below];
    let left = News::LeftTheList { threads };
    assert_eq!(app.hears(left.clone()), [gateway.old]);
    assert_eq!(app.index, gateway.all);
    app.opens([]);
    assert_eq!(app.index, gateway.list);

    let mut app = App::new(gateway.all.clone());
    assert_eq!(app.hears(left), NONE);
    assert_eq!(app.index, gateway.list, "nobody has it open");
}

#[test]
fn an_open_thread_is_asked_for_again_after_each_connection() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.all.clone());
    app.opens([gateway.old]);
    assert_eq!(app.connects(&gateway.list), [gateway.old]);
    assert_eq!(app.index, gateway.all, "it doesn't go away meanwhile");
    assert_eq!(app.connects(&gateway.list), NONE, "it's being asked for");
    assert_eq!(app.gets(gateway.old, &gateway.all), [gateway.old]);
    app.gets(gateway.old, &gateway.all);
    assert_eq!(app.asks(), NONE);

    app.connects(&gateway.list);
    app.hears_its_gone(gateway.old);
    assert!(
        !app.index.threads.contains_key(&gateway.old),
        "it's deleted"
    );
    assert_eq!(app.asks(), NONE);
    assert!(!app.beside.not_known(&app.index).contains(&gateway.old));
}

#[test]
fn whats_new_of_a_thread_beside_the_list_is_only_for_who_has_it() {
    let gateway = Gateway::new();
    let (thread, other) = (gateway.old, gateway.below);
    let news = |listed| News::NotOnTheList { thread, listed };
    let mut app = App::new(gateway.list.clone());
    app.hears(news(Some(gateway.renamed(thread, "Named"))));
    assert_eq!(app.index, gateway.list);

    app.opens([thread]);
    app.hears(news(Some(gateway.renamed(thread, "Named"))));
    let again = app.gets(thread, &gateway.all);
    assert_eq!(again, [thread], "the answer may be older than the news");
    app.gets(thread, &gateway.all);
    app.hears(news(Some(gateway.renamed(thread, "Named"))));
    assert_eq!(app.index.threads[&thread].summary.title, "Named");

    let listed = gateway.renamed(thread, "Restored");
    app.hears(News::Thread { thread, listed });
    app.opens([]);
    assert!(app.index.threads.contains_key(&thread), "it's on the list");
    assert!(!app.index.threads.contains_key(&other));
}

#[test]
fn an_answer_never_undoes_what_the_list_says() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.list.clone());
    app.opens([gateway.old]);
    let thread = gateway.old;
    let listed = gateway.renamed(thread, "Restored");
    app.hears(News::Thread { thread, listed });
    app.gets(thread, &gateway.all);
    assert_eq!(app.index.threads[&thread].summary.title, "Restored");
}

#[test]
fn what_waits_isnt_given_up_before_the_gateway_said_its_gone() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.list.clone());
    let waits = BTreeSet::from([gateway.old]);
    app.beside.needs(&mut app.index, waits.clone());
    assert_eq!(app.beside.not_known(&app.index), waits);
    assert_eq!(app.beside.asks(&app.index), [gateway.old]);
    let lost = Err(ClientError::Lost);
    app.beside.came(&mut app.index, gateway.old, lost);
    assert_eq!(app.beside.not_known(&app.index), waits, "nobody answered");
    app.hears_its_gone(gateway.old);
    assert_eq!(app.beside.not_known(&app.index), BTreeSet::new());
}

#[test]
fn a_subthread_deleted_while_the_app_was_away_is_gone_when_its_back() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.all.clone());
    app.opens([gateway.old]);
    let mut now = gateway.all.clone();
    now.threads.remove(&gateway.below);
    app.connects(&now);
    assert_eq!(app.asks(), NONE, "its parent is on the list");
    assert_eq!(app.index, now, "as if it had just connected");
}

#[test]
fn a_subthread_missing_from_the_answer_is_gone() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.list.clone());
    app.opens([gateway.old]);
    app.gets(gateway.old, &gateway.all);
    let mut now = gateway.all.clone();
    now.threads.remove(&gateway.below);
    assert_eq!(app.connects(&gateway.list), [gateway.old]);
    app.gets(gateway.old, &now);
    app.gets(gateway.old, &now);
    assert_eq!(app.asks(), NONE);
    assert_eq!(app.has(), [gateway.old, gateway.new]);
}

#[test]
fn a_thread_that_couldnt_be_asked_for_is_asked_for_again_while_its_open() {
    let gateway = Gateway::new();
    let mut app = App::new(gateway.list.clone());
    app.opens([gateway.old]);
    let lost = Err(ClientError::Lost);
    app.beside.came(&mut app.index, gateway.old, lost);
    assert_eq!(app.asks(), NONE, "not at once");
    app.beside.tries_again(gateway.old);
    assert_eq!(app.asks(), [gateway.old]);
}

#[test]
fn a_thread_the_gateway_keeps_until_it_can_start_isnt_asked_for_and_leaves_with_it() {
    let gateway = Gateway::new();
    let mut before = gateway.list.clone();
    let thread = ThreadId::made_at(900);
    let mut listed = gateway.all.threads[&gateway.new].clone();
    listed.summary.seq = 0;
    let start = serde_json::json!({
        "start": {
            "id": thread, "on": {"on": "anywhere"}, "project": listed.target.project(),
            "profile": listed.summary.profile, "choice": listed.summary.choice, "content": [],
        },
        "at_ms": 1,
    });
    let starting = serde_json::from_value(start).unwrap();
    before.starting.insert(thread, starting);
    let mut app = App::new(before.clone());
    assert_eq!(app.opens([thread]), NONE);
    assert!(!app.beside.not_known(&app.index).contains(&thread));
    assert!(matches!(
        app.beside.brought(&app.index, thread),
        Brought::Here
    ));

    app.index.threads.insert(thread, listed);
    app.connects(&gateway.list);
    assert!(
        !app.index.threads.contains_key(&thread),
        "it was removed while this app was offline"
    );
}

#[test]
fn a_waiting_request_still_counts_after_a_connection_and_a_local_change() {
    let mut bench = Bench::new();
    let thread = bench.thread("a", |_| {});
    let request = serde_json::json!({"thread": thread, "state": "waiting",
        "scopes": ["admin"], "format": 1, "title": "Add Toy?", "asked_ms": 3});
    let request = serde_json::from_value(request).unwrap();
    bench
        .index
        .permissions
        .insert(PermissionId::made_at(1), request);
    let mut app = App::new(Index::default());
    app.connects(&bench.index);
    let needs = |app: &mut App| {
        let listed = app.index.threads.get_mut(&thread).unwrap();
        listed.changes(|summary| summary.title = "b".into());
        (listed.status.needs, listed.status.needs_since_ms)
    };
    assert_eq!(needs(&mut app), (Some(Needs::Answer), Some(3)));
    app.beside
        .puts(&mut app.index, thread, bench.index.threads[&thread].clone());
    assert_eq!(needs(&mut app), (Some(Needs::Answer), Some(3)));
}

#[test]
fn an_open_chat_read_before_its_room_is_known_stays_a_chat_off_the_list() {
    let mut bench = Bench::new();
    let chat = bench.chats_in(None);
    let thread = bench.chat(chat, "Old");
    let mut old = bench.index.clone();
    old.chats_to_projects();
    let mut app = App::new(Index::default());
    app.opens([thread]);
    app.gets(thread, &old);
    bench.index.threads.clear();
    app.connects(&bench.index);
    assert_eq!(app.index.threads[&thread].target, chat.into());
    app.gets(thread, &old);
    assert_eq!(app.index.threads[&thread].target, chat.into());
}
