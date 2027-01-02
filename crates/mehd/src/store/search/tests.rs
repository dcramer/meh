use super::{
    begin::{WHO, note_words},
    *,
};
use crate::store::{Local, STEPS, Store};
use meh_daemon_common::migrate::migrate;
use meh_link::api::threads::TargetKind;
use meh_proto::{
    content::Block,
    event::{Checks, FileChange, PrState, PrStatus, PullRequest, Sender, Step, StepKind},
    id::{ChatId, DeviceId, ProfileId, ProjectId, QuestionId, SpaceId},
    thread::ThreadTarget,
};

struct Bench {
    store: Store,
    at_ms: u64,
}

impl Bench {
    fn new() -> Self {
        let store = Store::in_memory().unwrap();
        Self { store, at_ms: 1 }
    }

    fn thread(&mut self, number: u64) -> ThreadId {
        self.thread_in(ProjectId::made_at(1), number)
    }

    fn thread_in(&mut self, target: impl Into<ThreadTarget>, number: u64) -> ThreadId {
        let thread = ThreadId::made_at(number);
        let created = meh_testing::created_event("New thread", ProfileId::made_at(1));
        let local = Local::default();
        self.store
            .create(thread, target, 1, vec![created], &local)
            .unwrap();
        thread
    }

    fn log(&mut self, thread: ThreadId, kind: EventKind) -> u64 {
        self.at_ms += 1;
        let (event, _) = self.store.append(thread, self.at_ms, kind).unwrap();
        event.seq
    }

    fn hits(&self, words: &str) -> Vec<Hit> {
        let search = SearchThreads {
            chat: None,
            knows_chats: true,
            words: words.into(),
            project: None,
            space: None,
            kind: None,
            file: None,
            knows_spaces: true,
        };
        self.store.reads().search(&search).unwrap()
    }

    fn found(&self, words: &str) -> Vec<(ThreadId, u64, String)> {
        let hits = self.hits(words).into_iter();
        hits.map(|hit| (hit.thread, hit.best.seq, hit.best.line))
            .collect()
    }

    fn lines(&self, words: &str) -> Vec<String> {
        self.found(words).into_iter().map(|(.., it)| it).collect()
    }
}

fn asks(id: MessageId, text: &str) -> EventKind {
    EventKind::UserMessage {
        id,
        content: vec![Block::text(text)],
        device: None,
        queued: false,
        from: None,
        artifact: None,
        reply_to: None,
    }
}

fn says(text: &str) -> EventKind {
    EventKind::AgentMessage {
        id: MessageId::made_at(99),
        content: vec![Block::text(text)],
    }
}

fn ran(subject: &str) -> EventKind {
    let EventKind::Step(step) = step(StepStatus::Done) else {
        unreachable!()
    };
    EventKind::Step(Step {
        subject: subject.into(),
        files: vec![],
        ..step
    })
}

fn step(status: StepStatus) -> EventKind {
    let file = |path: &str| FileChange {
        path: path.into(),
        added: 1,
        removed: 0,
    };
    EventKind::Step(Step {
        id: "1".into(),
        kind: StepKind::Run,
        subject: "cargo fix --lib".into(),
        status,
        files: vec![file("crates/auth/src/refresh_token.rs")],
        result: vec![Block::text("password=hunter2")],
        helper: None,
        tool: None,
        brief: None,
        about: None,
        mcp: None,
    })
}

#[test]
fn each_thread_is_found_once_by_the_newest_thing_said() {
    let mut bench = Bench::new();
    let (old, new) = (bench.thread(1), bench.thread(2));
    bench.log(
        new,
        asks(MessageId::made_at(1), "Look at the refresh token"),
    );
    bench.log(old, says("The refresh token is fine"));
    let seq = bench.log(new, says("Two requests refresh one token"));
    let found = bench.found("refresh token");
    let threads: Vec<_> = found.iter().map(|(thread, ..)| *thread).collect();
    assert_eq!(threads, [new, old]);
    assert_eq!(found[0].1, seq);
    assert!(bench.found("refresh cookie").is_empty(), "every word");
}

#[test]
fn commands_files_questions_and_pull_requests_are_found_but_not_what_was_printed() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(thread, step(StepStatus::Running));
    assert!(bench.lines("cargo").is_empty(), "once it's over");
    bench.log(thread, step(StepStatus::Done));
    assert_eq!(bench.lines("cargo fix"), ["cargo fix --lib"]);
    let path = "crates/auth/src/refresh_token.rs";
    assert_eq!(bench.lines("auth/src/refresh_tok"), [path]);
    assert!(bench.lines("hunter2").is_empty());

    let id = QuestionId::made_at(1);
    let asked = EventKind::Asked {
        id,
        question: "Offline mode?".into(),
        choices: vec![],
        pick: None,
        blocks: false,
        offer: None,
    };
    bench.log(thread, asked);
    assert_eq!(bench.lines("offline"), ["Offline mode?"]);
    let answered = EventKind::Answered {
        id,
        answer: "Commit the queries".into(),
        device: DeviceId::made_at(1),
        queued: false,
        from: None,
    };
    bench.log(thread, answered);
    assert_eq!(bench.lines("queries"), ["Commit the queries"]);
    let by_a_thread = EventKind::Answered {
        id,
        answer: "Leave the migrations".into(),
        device: DeviceId::made_at(1),
        queued: false,
        from: Some(Sender {
            thread,
            title: "Parent".into(),
        }),
    };
    bench.log(thread, by_a_thread);
    let hits = bench.hits("migrations");
    assert_eq!(hits[0].best.by, By::Thread);
    let pr = PullRequest {
        node: String::new(),
        title: String::new(),
        number: 491,
        url: "https://github.com/acme/api/pull/491".into(),
        state: PrState::Open,
        checks: Checks::None,
        changes_requested: false,
        status: PrStatus::of(PrState::Open, Checks::None, false),
    };
    let note = "Dana left a comment on due.rs.".to_owned();
    bench.log(thread, EventKind::PrChanged { pr, note });
    let expected = "#491: Dana left a comment on due.rs.";
    assert_eq!(bench.lines("#491"), [expected]);
}

#[test]
fn what_was_said_comes_before_what_was_done() {
    let mut bench = Bench::new();
    let (talked, ran_it) = (bench.thread(1), bench.thread(2));
    let first = bench.log(talked, asks(MessageId::made_at(1), "Bump sqlx"));
    bench.log(talked, says("Bumped sqlx to 0.9"));
    for command in ["cargo add sqlx", "cargo test -p sqlx", "cargo add sqlx"] {
        bench.log(talked, ran(command));
        bench.log(ran_it, ran(command));
    }
    let hits = bench.hits("sqlx");
    let lines = |hit: &Hit| {
        let all = std::iter::once(&hit.best).chain(&hit.more);
        let all = all.map(|its| (its.by, its.line.clone()));
        all.collect::<Vec<_>>()
    };
    assert_eq!(hits[0].thread, talked);
    let expected = [
        (By::Agent, "Bumped sqlx to 0.9".into()),
        (By::You, "Bump sqlx".into()),
        (By::Ran, "cargo add sqlx".into()),
    ];
    assert_eq!(lines(&hits[0]), expected);
    assert_eq!(hits[0].more[0].seq, first);
    let expected = [
        (By::Ran, "cargo add sqlx".into()),
        (By::Ran, "cargo test -p sqlx".into()),
    ];
    assert_eq!(lines(&hits[1]), expected, "each command once");
}

#[test]
fn threads_that_only_ran_it_dont_crowd_out_one_that_said_it() {
    let mut bench = Bench::new();
    let talked = bench.thread(1);
    bench.log(talked, says("Bump sqlx"));
    for number in 2..=30 {
        let thread = bench.thread(number);
        bench.log(thread, ran("cargo add sqlx"));
    }
    let found = bench.found("sqlx");
    assert_eq!((found.len(), found[0].0), (MOST_THREADS, talked));
}

#[test]
fn a_link_is_shown_by_its_words() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(
        thread,
        says("See **the** [panels](/docs/desktop/#panel) of `it`"),
    );
    assert_eq!(bench.lines("panels"), ["See the panels of it"]);
    let whole = "See **the** [panels](/docs/desktop/#panel) of `it`";
    assert_eq!(bench.lines("desktop"), [whole], "only the address has it");
    bench.log(thread, ran("echo `date` **"));
    assert_eq!(bench.lines("date"), ["echo `date` **"]);
}

#[test]
fn a_file_narrows_it_to_the_threads_that_changed_it() {
    let mut bench = Bench::new();
    let (changed, talked) = (bench.thread(1), bench.thread(2));
    let seq = bench.log(changed, step(StepStatus::Done));
    bench.log(changed, says("Rotate the token"));
    bench.log(talked, says("The token is in refresh_token.rs"));
    let search = |words: &str, file: &str| {
        let search = SearchThreads {
            chat: None,
            knows_chats: true,
            words: words.into(),
            project: None,
            space: None,
            kind: None,
            file: Some(file.into()),
            knows_spaces: true,
        };
        bench.store.reads().search(&search).unwrap()
    };
    let found = search("token", "Refresh_Token.rs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].best.line, "Rotate the token");
    let found = search("", "Auth/src");
    assert_eq!((found.len(), found[0].best.seq), (1, seq));
    assert_eq!(found[0].best.line, "crates/auth/src/refresh_token.rs");
    assert_eq!(
        &found[0].best.line[found[0].best.found[0].clone()],
        "auth/src"
    );
    assert!(search("", "auth%").is_empty());
    assert!(search("", " ").is_empty());
}

#[test]
fn a_message_is_found_as_it_was_sent() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    let id = MessageId::made_at(1);
    bench.log(thread, asks(id, "Use tabs"));
    let content = vec![Block::text("Use spaces")];
    let edited = bench.log(thread, EventKind::MessageEdited { id, content });
    assert!(bench.found("tabs").is_empty());
    assert_eq!(bench.found("spaces")[0].1, edited);
    bench.log(thread, EventKind::MessageRemoved { id });
    assert!(bench.found("spaces").is_empty());
}

#[test]
fn a_message_edited_to_nothing_is_found_again_once_it_says_something() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    let ids = [1, 2].map(MessageId::made_at);
    bench.log(thread, asks(ids[0], "Use tabs"));
    bench.log(thread, asks(ids[1], " "));
    let edit = |id, text: &str| EventKind::MessageEdited {
        id,
        content: vec![Block::text(text)],
    };
    bench.log(thread, edit(ids[0], ""));
    assert!(bench.found("tabs").is_empty());
    for id in ids {
        let edited = bench.log(thread, edit(id, "Use spaces"));
        assert_eq!(bench.found("spaces")[0].1, edited);
    }
    assert_eq!(who_said(&bench.store.db), [By::You, By::You]);
}

#[test]
fn a_long_command_is_found_by_what_is_shown_of_it() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    let command = format!("varnish {} sandpaper", "é ".repeat(500));
    bench.log(thread, ran(&command));
    assert!(bench.lines("varnish")[0].starts_with("varnish é"));
    assert!(bench.found("sandpaper").is_empty());
}

#[test]
fn what_is_found_is_marked_the_way_it_was_looked_for() {
    let store = Store::in_memory().unwrap();
    let index = "SELECT sql FROM sqlite_schema WHERE name = 'said_index'";
    let index: String = store.db.query_row(index, [], |row| row.get(0)).unwrap();
    assert!(index.contains(TOKENS), "{index}");
}

#[test]
fn a_deleted_thread_isnt_found() {
    let mut bench = Bench::new();
    let (gone, kept) = (bench.thread(1), bench.thread(2));
    for thread in [gone, kept] {
        bench.log(thread, says("Bump sqlx"));
    }
    bench.store.delete(gone, 0).unwrap();
    let found = bench.found("sqlx");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, kept);
    let left = "SELECT count(*) FROM said_index_docsize";
    let left: i64 = bench
        .store
        .db
        .query_row(left, [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 1);
    let check = "INSERT INTO said_index (said_index) VALUES ('integrity-check')";
    bench.store.db.execute_batch(check).unwrap();
}

#[test]
fn an_agent_finds_only_its_own_project() {
    let mut bench = Bench::new();
    let project = ProjectId::made_at(1);
    let own = bench.thread_in(project, 1);
    let other = bench.thread_in(ProjectId::made_at(2), 2);
    for thread in [own, other] {
        bench.log(thread, says("Bump sqlx"));
    }
    let search = SearchThreads {
        chat: None,
        knows_chats: true,
        words: "sqlx".into(),
        project: Some(project),
        space: None,
        kind: None,
        file: None,
        knows_spaces: true,
    };
    let found = bench.store.reads().search(&search).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].thread, own);
}

#[test]
fn a_chat_is_searched_without_what_newer_projects_say() {
    let mut bench = Bench::new();
    let (project, chat) = (ProjectId::made_at(1), ChatId::made_at(2));
    let own = bench.thread_in(chat, 1);
    let others = 2..=MOST_THREADS as u64 + 2;
    let others: Vec<_> = others.map(|at| bench.thread_in(project, at)).collect();
    for thread in std::iter::once(own).chain(others) {
        bench.log(thread, says("Bump sqlx"));
        bench.log(thread, step(StepStatus::Done));
    }
    for (words, file) in [("sqlx", None), ("", Some("refresh_token.rs"))] {
        let search = SearchThreads {
            chat: Some(chat),
            knows_chats: true,
            words: words.into(),
            project: None,
            space: None,
            kind: None,
            file: file.map(str::to_owned),
            knows_spaces: true,
        };
        let found = bench.store.reads().search(&search).unwrap();
        let found: Vec<_> = found.iter().map(|hit| hit.thread).collect();
        assert_eq!(found, [own], "{words:?} {file:?}");
    }
}

#[test]
fn a_space_or_target_kind_is_searched_without_newer_projects_crowding_it_out() {
    let mut bench = Bench::new();
    let (project, chat) = (ProjectId::made_at(1), ChatId::made_at(2));
    let [space_a, space_b] = [3, 4].map(SpaceId::made_at);
    let in_space_a = bench.thread_in(space_a, 1);
    let in_space_b = bench.thread_in(space_b, 2);
    let in_chat = bench.thread_in(chat, 3);
    let in_projects: Vec<_> = (4..=MOST_THREADS as u64 + 5)
        .map(|at| bench.thread_in(project, at))
        .collect();
    for thread in [in_space_a, in_space_b, in_chat]
        .into_iter()
        .chain(in_projects.iter().copied())
    {
        bench.log(thread, says("Bump sqlx"));
        bench.log(thread, step(StepStatus::Done));
    }
    let find = |space: Option<SpaceId>, kind: Option<TargetKind>, file: Option<&str>| {
        let search = SearchThreads {
            words: if file.is_some() { "" } else { "sqlx" }.into(),
            project: None,
            chat: None,
            space,
            kind,
            file: file.map(str::to_owned),
            knows_spaces: true,
            knows_chats: true,
        };
        bench
            .store
            .reads()
            .search(&search)
            .unwrap()
            .into_iter()
            .map(|hit| hit.thread)
            .collect::<Vec<_>>()
    };
    assert_eq!(find(Some(space_a), None, None), [in_space_a]);
    assert_eq!(
        find(Some(space_a), None, Some("refresh_token.rs")),
        [in_space_a]
    );
    assert_eq!(
        find(None, Some(TargetKind::Space), None),
        [in_space_b, in_space_a]
    );
    assert_eq!(
        find(None, Some(TargetKind::Space), Some("refresh_token.rs")),
        [in_space_b, in_space_a]
    );
    assert_eq!(find(None, Some(TargetKind::Chat), None), [in_chat]);
    let projects_only = find(None, Some(TargetKind::Project), None);
    assert!(!projects_only.is_empty());
    assert!(projects_only.iter().all(|id| in_projects.contains(id)));

    let search_all = SearchThreads {
        words: "sqlx".into(),
        knows_spaces: true,
        knows_chats: true,
        ..SearchThreads::default()
    };
    let narrowed = bench
        .store
        .reads()
        .search_in(&search_all, Some(&[space_a.into(), chat.into()]))
        .unwrap();
    let narrowed: Vec<_> = narrowed.iter().map(|hit| hit.thread).collect();
    assert_eq!(narrowed, [in_chat, in_space_a]);

    let without_spaces = SearchThreads {
        words: "sqlx".into(),
        knows_spaces: false,
        knows_chats: true,
        ..SearchThreads::default()
    };
    let no_spaces = bench
        .store
        .reads()
        .search_in(&without_spaces, Some(&[space_a.into(), chat.into()]))
        .unwrap();
    let no_spaces: Vec<_> = no_spaces.iter().map(|hit| hit.thread).collect();
    assert_eq!(no_spaces, [in_chat]);
}

#[test]
fn anything_can_be_typed() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(thread, says("Naïve \"quotes\" AND a - dash (OR not)"));
    for words in ["", " ", "\"", "-", "*", "()", "NEAR(", "\u{0}"] {
        assert!(bench.found(words).is_empty(), "{words:?}");
    }
    for words in [
        "\"quotes\"",
        "naive",
        "AND",
        "- dash",
        "(or",
        "a\0dash",
        "words:",
    ] {
        let expected = usize::from(words != "words:");
        assert_eq!(bench.found(words).len(), expected, "{words:?}");
    }
}

#[test]
fn the_line_starts_near_the_word_and_says_where_it_is() {
    let long = format!("{} the token {}", "before ".repeat(30), "after ".repeat(60));
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(thread, says(&format!("First\n\n  - {long}\nLast token")));
    let hit = bench.hits("tok").remove(0).best;
    assert!(hit.line.starts_with("…before "), "{}", hit.line);
    assert!(hit.line.ends_with('…'), "{}", hit.line);
    assert!(hit.line.chars().count() <= LONGEST_LINE + 2);
    let found: Vec<_> = hit.found.iter().map(|it| &hit.line[it.clone()]).collect();
    assert_eq!(found, ["token"]);
}

#[test]
fn a_line_comes_without_its_bullet() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(thread, says("Two things:\n  - Bump sqlx\n  - Rest"));
    assert_eq!(bench.lines("sqlx"), ["Bump sqlx"]);
    assert_eq!(bench.lines("bump"), ["Bump sqlx"]);
}

fn who_said(db: &Connection) -> Vec<By> {
    let mut who = db.prepare("SELECT by FROM said ORDER BY id").unwrap();
    let who = who.query_map([], |row| Ok(read(row.get(0)?))).unwrap();
    who.map(std::result::Result::unwrap).collect()
}

#[test]
fn what_was_said_before_there_was_a_search_is_found_too() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, None, &STEPS[..2]).unwrap();
    let threads = [ThreadId::made_at(1), ThreadId::made_at(2)];
    for thread in threads {
        let thread = thread.to_string();
        db.execute(
            "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', '{}', '{}')",
            [thread],
        )
        .unwrap();
    }
    let log = |thread: usize, seq, at_ms, kind| {
        let event = Event { seq, at_ms, kind };
        let body = serde_json::to_string(&event).unwrap();
        let its = params![threads[thread].to_string(), seq as i64, body];
        let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
        db.execute(add, its).unwrap();
    };
    log(0, 1, 30, says("Bump sqlx last"));
    let id = MessageId::made_at(1);
    log(1, 1, 10, asks(id, "Bump sqlx"));
    let content = vec![Block::text("Bump sqlx to 0.9")];
    log(1, 2, 20, EventKind::MessageEdited { id, content });
    migrate(&mut db, None, &STEPS).unwrap();

    assert_eq!(who_said(&db), [By::You, By::Agent]);
    let store = Store::of(db, None);
    let bench = Bench { store, at_ms: 40 };
    let expected = [
        (threads[0], 1, "Bump sqlx last".into()),
        (threads[1], 2, "Bump sqlx to 0.9".into()),
    ];
    assert_eq!(bench.found("sqlx"), expected);
}

#[test]
fn who_said_it_is_the_same_for_old_threads_and_new_ones() {
    let mut db = Connection::open_in_memory().unwrap();
    let before = STEPS
        .iter()
        .position(|step| matches!(step, meh_daemon_common::migrate::Step::Sql(sql) if *sql == WHO))
        .unwrap();
    migrate(&mut db, None, &STEPS[..before]).unwrap();
    let thread = ThreadId::made_at(1);
    let its = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', '{}', '{}')";
    db.execute(its, [thread.to_string()]).unwrap();
    let sender = meh_proto::event::Sender {
        thread: ThreadId::made_at(2),
        title: "Another".into(),
    };
    let from_a_thread = EventKind::UserMessage {
        id: MessageId::made_at(2),
        content: vec![Block::text("from a thread")],
        device: None,
        queued: false,
        from: Some(sender),
        artifact: None,
        reply_to: None,
    };
    let asked = EventKind::Asked {
        id: QuestionId::made_at(1),
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks: false,
        offer: None,
    };
    let kinds = [
        asks(MessageId::made_at(1), "from you"),
        from_a_thread,
        says("from the agent"),
        asked,
        step(StepStatus::Done),
    ];
    let kinds = kinds.into_iter().chain(
        [
            StepKind::Read,
            StepKind::Edit,
            StepKind::Search,
            StepKind::Other,
        ]
        .map(|kind| {
            let EventKind::Step(step) = ran("something") else {
                unreachable!()
            };
            EventKind::Step(Step { kind, ..step })
        }),
    );
    let mut expected = vec![];
    for (seq, kind) in (1..).zip(kinds) {
        let Some(Change::Says(by, ..)) = change(&kind) else {
            unreachable!()
        };
        expected.push(by);
        let event = Event {
            seq,
            at_ms: seq,
            kind,
        };
        let body = serde_json::to_string(&event).unwrap();
        let add = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
        db.execute(add, params![thread.to_string(), seq as i64, body])
            .unwrap();
        note_words(&db, thread, &event).unwrap();
    }
    migrate(&mut db, None, &STEPS).unwrap();
    assert_eq!(who_said(&db), expected);
}
