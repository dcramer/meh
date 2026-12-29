use super::*;
use meh_proto::event::PermissionEnd;

struct Kept {
    folder: meh_testing::TestDir,
    thread: ThreadId,
}

fn old_rows(summary: &str, local: &str, log: &[&str], inbox: &str) -> Kept {
    let t = ThreadId::made_at(now_ms());
    let folder = meh_testing::TestDir::new();
    let path = folder.join("threads.db");
    let db = crate::store::tests::made_by_an_older_mehd(&path, 11);
    db.execute(
        "INSERT INTO threads (id, project, summary, local) VALUES (?1, ?2, ?3, ?4)",
        [
            t.to_string(),
            ProjectId::made_at(1).to_string(),
            summary.into(),
            local.into(),
        ],
    )
    .unwrap();
    for (seq, body) in (1..).zip(log) {
        db.execute(
            "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)",
            rusqlite::params![t.to_string(), seq, body.replace("SEQ", &format!("{seq}"))],
        )
        .unwrap();
    }
    if !inbox.is_empty() {
        db.execute(inbox, [t.to_string()]).unwrap();
    }
    Kept { folder, thread: t }
}

const SUMMARY: &str = r#"{"seq":4,"title":"t","profile":"00000000010000000000000000","choice":{"model":"m","effort":null},"running":false,"auto_resume":false,"question":null,"failed":false,"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"last_active_ms":1,"MORE":0}"#;
const LOCAL: &str = r#"{"repo":"/r","worktree":{"path":"/t","branch":"b","base":"c"},"session":"session-1","MORE":0}"#;
const MADE: &str = r#"{"seq":SEQ,"at_ms":1,"kind":"created","title":"t","profile":"00000000010000000000000000","choice":{"model":"m","effort":null},"parent":null}"#;
const SAID: &str = r#"{"seq":SEQ,"at_ms":1,"kind":"user_message","id":"00000000020000000000000000","content":[{"type":"text","text":"WORK"}],"device":"00000000030000000000000000"}"#;
const BEGAN: &str = r#"{"seq":SEQ,"at_ms":1,"kind":"turn_started"}"#;
const QUIT: &str = r#"{"seq":SEQ,"at_ms":1,"kind":"paused","window":"","until_ms":5,"auto_resume":true,"cut_off":"meh"}"#;

async fn opened(kept: Kept) -> (Fake, meh_testing::Scoped<Worker>) {
    let fake = Fake::default();
    let worker = kept.folder.holds(|folder| {
        let store = Store::open(&folder.join("threads.db")).unwrap();
        let fake = Arc::new(fake.clone());
        Worker::start(store, fake.clone(), fake).unwrap()
    });
    worker.settled().await;
    (fake, worker)
}

#[tokio::test]
async fn a_turn_an_older_mehd_paused_as_it_quit_carries_on() {
    let more = r#""paused_until_ms":5,"cut_off":"meh""#;
    let kept = old_rows(
        &SUMMARY
            .replace(r#""auto_resume":false"#, r#""auto_resume":true"#)
            .replace(r#""MORE":0"#, more),
        &LOCAL.replace(r#""MORE":0"#, r#""delivered":2"#),
        &[MADE, SAID, BEGAN, QUIT],
        "",
    );
    let (fake, _worker) = opened(kept).await;
    assert!(
        fake.heard()
            .iter()
            .any(|h| h.contains("Carry on where you left off")),
        "{:?}",
        fake.heard()
    );
}

#[tokio::test]
async fn news_an_older_mehd_had_handed_over_as_it_quit_is_heard() {
    let more = r#""paused_until_ms":5,"cut_off":"meh""#;
    let item = r#"INSERT INTO inbox (thread, id, place, body, state, starts, doubtful, handover, event) VALUES (?1, 'wait:w', 1, '{"is":"wait_over","note":"n","detail":"CHILD ENDED"}', 'handed', 1, 0, 'h', 3)"#;
    let kept = old_rows(
        &SUMMARY
            .replace(r#""auto_resume":false"#, r#""auto_resume":true"#)
            .replace(r#""MORE":0"#, more),
        &LOCAL.replace(r#""MORE":0"#, r#""delivered":2,"unheard":{"delivered":2}"#),
        &[MADE, SAID, BEGAN, QUIT],
        item,
    );
    let thread = kept.thread;
    let (fake, worker) = opened(kept).await;
    let says = worker.summary(thread).unwrap().now().doing;
    worker
        .send(thread, vec![Block::text("hi")], Some(DeviceId::made_at(1)))
        .await
        .unwrap();
    worker.settled().await;
    assert!(
        fake.heard().iter().any(|h| h.contains("CHILD ENDED")),
        "it says {says:?}, and heard {:?}",
        fake.heard()
    );
}

#[tokio::test]
async fn what_you_were_stopping_as_an_older_mehd_was_killed_stays_stopped() {
    let kept = old_rows(
        &SUMMARY
            .replace(r#""running":false"#, r#""running":true"#)
            .replace(r#""MORE":0"#, r#""failed_":0"#)
            .replace(r#""seq":4"#, r#""seq":3"#),
        &LOCAL.replace(
            r#""MORE":0"#,
            r#""delivered":2,"is_stopping":true,"unheard":{"delivered":1}"#,
        ),
        &[MADE, SAID, BEGAN],
        "",
    );
    let (fake, _worker) = opened(kept).await;
    assert!(fake.heard().is_empty(), "{:?}", fake.heard());
}

const SAID_AFTER: &str = r#"{"seq":SEQ,"at_ms":1,"kind":"user_message","id":"00000000030000000000000000","content":[{"type":"text","text":"INSTEAD"}],"device":"00000000030000000000000000","queued":true}"#;

async fn opened_while_stopping(local: &str, log: &[&str]) -> (Fake, meh_testing::Scoped<Worker>) {
    let kept = old_rows(
        &SUMMARY
            .replace(r#""running":false"#, r#""running":true"#)
            .replace(r#""seq":4"#, &format!(r#""seq":{}"#, log.len())),
        &LOCAL.replace(r#""MORE":0"#, &format!(r#""is_stopping":true,{local}"#)),
        log,
        "",
    );
    opened(kept).await
}

#[tokio::test]
async fn what_you_write_as_an_older_mehd_stops_a_turn_nobody_asked_for_goes() {
    let local = r#""delivered":2,"unheard":{"delivered":2,"notes":["CHECKS FAILED"]}"#;
    let (fake, _worker) = opened_while_stopping(local, &[MADE, SAID, BEGAN, SAID_AFTER]).await;
    let heard = fake.heard();
    let told = heard.iter().filter(|told| told.contains("INSTEAD"));
    assert_eq!(told.count(), 1, "{heard:?}");
}

#[tokio::test]
async fn a_check_doesnt_bring_back_what_an_older_mehd_was_stopping() {
    let local = r#""delivered":2,"nudge":"CHECKS FAILED","unheard":{"delivered":1,"notes":[]}"#;
    let (fake, _worker) = opened_while_stopping(local, &[MADE, SAID, BEGAN]).await;
    assert!(fake.heard().is_empty(), "{:?}", fake.heard());
}

#[tokio::test]
async fn an_answer_an_older_mehd_hadnt_passed_on_as_it_stopped_goes() {
    let answered = r#"{"seq":SEQ,"at_ms":1,"kind":"answered","id":"00000000040000000000000000","answer":"RED","device":"00000000030000000000000000","queued":true}"#;
    let local = r#""delivered":2,"nudge":"The person answered: RED","answers":["00000000040000000000000000"]"#;
    let (fake, _worker) = opened_while_stopping(local, &[MADE, SAID, BEGAN, answered]).await;
    let heard = fake.heard();
    let told = heard.iter().filter(|told| told.contains("RED"));
    assert_eq!(told.count(), 1, "{heard:?}");
}

#[tokio::test]
async fn an_older_mehds_thread_remembers_an_outcome_it_took() {
    let summary = SUMMARY.replace(r#""seq":4"#, r#""seq":2"#);
    let kept = old_rows(&summary, LOCAL, &[MADE, SAID], "");
    let thread = kept.thread;
    let (fake, worker) = opened(kept).await;
    let permission = PermissionId::made_at(1);
    for _ in 0..2 {
        let outcome = SavedOutcome {
            permission,
            end: PermissionEnd::Declined,
            note: "You said no.".into(),
            for_the_agent: "THEY SAID NO".into(),
            renews_agent: false,
        };
        worker.save_outcome(thread, outcome).await.unwrap();
        fake.say(finished(TurnEnd::Finished));
        worker.settled().await;
    }
    let heard = fake.heard();
    let told = heard.iter().filter(|heard| heard.contains("THEY SAID NO"));
    assert_eq!(told.count(), 1, "{heard:?}");
}
