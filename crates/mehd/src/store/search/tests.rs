use super::*;
use crate::{
    migrate::migrate,
    store::{Local, STEPS},
};
use meh_proto::{
    event::{Checks, FileChange, ModelChoice, PrState, PullRequest, StepKind},
    id::{DeviceId, ProfileId, ProjectId, QuestionId},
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

    fn thread_in(&mut self, project: ProjectId, number: u64) -> ThreadId {
        let thread = ThreadId::made_at(number);
        let created = EventKind::Created {
            title: "New thread".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
        };
        let local = Local::default();
        self.store
            .create(thread, project, 1, vec![created], &local)
            .unwrap();
        thread
    }

    fn log(&mut self, thread: ThreadId, kind: EventKind) -> u64 {
        self.at_ms += 1;
        let (event, _) = self.store.append(thread, self.at_ms, kind).unwrap();
        event.seq
    }

    fn found(&self, words: &str) -> Vec<(ThreadId, u64, String)> {
        let search = Search {
            words: words.into(),
            project: None,
            file: None,
        };
        let hits = self.store.search(&search).unwrap().into_iter();
        hits.map(|hit| (hit.thread, hit.seq, hit.line)).collect()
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
    }
}

fn says(text: &str) -> EventKind {
    EventKind::AgentMessage {
        id: MessageId::made_at(99),
        content: vec![Block::text(text)],
    }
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
    };
    bench.log(thread, answered);
    assert_eq!(bench.lines("queries"), ["Commit the queries"]);
    let pr = PullRequest {
        number: 491,
        url: "https://github.com/acme/api/pull/491".into(),
        state: PrState::Open,
        checks: Checks::None,
        changes_requested: false,
    };
    let note = "Dana left a comment on due.rs.".to_owned();
    bench.log(thread, EventKind::PrChanged { pr, note });
    let expected = "#491: Dana left a comment on due.rs.";
    assert_eq!(bench.lines("#491"), [expected]);
}

#[test]
fn a_file_narrows_it_to_the_threads_that_changed_it() {
    let mut bench = Bench::new();
    let (changed, talked) = (bench.thread(1), bench.thread(2));
    let seq = bench.log(changed, step(StepStatus::Done));
    bench.log(changed, says("Rotate the token"));
    bench.log(talked, says("The token is in refresh_token.rs"));
    let search = |words: &str, file: &str| {
        let search = Search {
            words: words.into(),
            project: None,
            file: Some(file.into()),
        };
        bench.store.search(&search).unwrap()
    };
    let found = search("token", "Refresh_Token.rs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, "Rotate the token");
    let found = search("", "Auth/src");
    assert_eq!((found.len(), found[0].seq), (1, seq));
    assert_eq!(found[0].line, "crates/auth/src/refresh_token.rs");
    assert_eq!(&found[0].line[found[0].found[0].clone()], "auth/src");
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
    let check = "INSERT INTO said_index (said_index, rank) VALUES ('integrity-check', 1)";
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
    let search = Search {
        words: "sqlx".into(),
        project: Some(project),
        file: None,
    };
    let found = bench.store.search(&search).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].thread, own);
}

#[test]
fn anything_can_be_typed() {
    let mut bench = Bench::new();
    let thread = bench.thread(1);
    bench.log(thread, says("Naïve \"quotes\" AND a - dash (OR not)"));
    for words in ["", " ", "\"", "-", "*", "()", "NEAR(", "\u{0}"] {
        assert!(bench.found(words).is_empty(), "{words:?}");
    }
    for words in ["\"quotes\"", "naive", "AND", "- dash", "(or", "words:"] {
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
    let search = Search {
        words: "tok".into(),
        project: None,
        file: None,
    };
    let hit = bench.store.search(&search).unwrap().remove(0);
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

    let store = Store {
        db,
        spare: None,
        breaks: None,
    };
    let bench = Bench { store, at_ms: 40 };
    let expected = [
        (threads[0], 1, "Bump sqlx last".into()),
        (threads[1], 2, "Bump sqlx to 0.9".into()),
    ];
    assert_eq!(bench.found("sqlx"), expected);
}
