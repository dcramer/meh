use super::{OTHER, T, turn_used};
use crate::api::{
    Listed, Report,
    threads::ArchivedThread,
    usage::{TurnUsed, Used},
    worker_rpc::{KnownThread, WorkerRequest},
};
use meh_proto::thread::ThreadTarget;
use serde::{Serialize, de::DeserializeOwned};

const PROJECT: &str = r#""project":"00000000050000000000000000""#;
const SPACE: &str = r#""space":"00000000050000000000000000""#;
const CHAT: &str = r#""chat":"00000000050000000000000000""#;

fn stays<R: Serialize + DeserializeOwned>(text: &str) -> R {
    let read: R = serde_json::from_str(text).unwrap_or_else(|error| panic!("{error} in {text}"));
    assert_eq!(serde_json::to_string(&read).unwrap(), text);
    read
}

fn summary() -> String {
    let summary = meh_testing::thread_summary("Fix race", T.parse().unwrap(), 0);
    serde_json::to_string(&summary.truncate()).unwrap()
}

fn in_each(text: &str) -> [(String, ThreadTarget); 3] {
    assert!(text.contains(PROJECT), "{text}");
    [
        (text.to_owned(), ThreadTarget::Project(T.parse().unwrap())),
        (
            text.replace(PROJECT, SPACE),
            ThreadTarget::Space(T.parse().unwrap()),
        ),
        (
            text.replace(PROJECT, CHAT),
            ThreadTarget::Chat(T.parse().unwrap()),
        ),
    ]
}

#[test]
fn a_listed_threads_target_is_beside_its_summary() {
    let its = format!(
        r#"{{"worker":"{OTHER}",{PROJECT},"summary":{},"whats_new":null}}"#,
        summary()
    );
    for (text, target) in in_each(&its) {
        assert_eq!(stays::<Listed>(&text).target, target);
        let known = text.replace(
            r#""whats_new":null"#,
            r#""whats_new":null,"hears_once":true"#,
        );
        assert_eq!(stays::<KnownThread>(&known).listed.target, target);
    }
}

#[test]
fn a_report_of_one_thread_has_its_target_beside_it() {
    let its = format!(
        r#"{{"report":"thread","thread":"{OTHER}",{PROJECT},"summary":{}}}"#,
        summary()
    );
    for (text, its) in in_each(&its) {
        match stays(&text) {
            Report::Thread { target, .. } => assert_eq!(target, its),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn reported_threads_keep_a_project_as_a_bare_id() {
    let threads = |target: &str| {
        let summary = summary();
        format!(
            r#"{{"report":"threads","threads":{{"{OTHER}":[{target},{summary}]}},"there":{{}}}}"#
        )
    };
    let project = (
        format!(r#""{T}""#),
        ThreadTarget::Project(T.parse().unwrap()),
    );
    let space = (
        format!("{{{SPACE}}}"),
        ThreadTarget::Space(T.parse().unwrap()),
    );
    let chat = (
        format!("{{{CHAT}}}"),
        ThreadTarget::Chat(T.parse().unwrap()),
    );
    for (text, its) in [project, space, chat] {
        let Report::Threads { threads: all, .. } = stays(&threads(&text)) else {
            panic!("{text}");
        };
        assert_eq!(all[&OTHER.parse().unwrap()].0, its);
        let hello = serde_json::to_string(&Report::Hello {
            info: Default::default(),
            threads: all,
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        });
        let hello = hello.unwrap();
        let sent = format!(r#""threads":{{"{OTHER}":[{text},{}]}}"#, summary());
        assert!(hello.contains(&sent), "{hello}");
        stays::<Report>(&hello);
    }
}

#[test]
fn what_a_device_asks_about_a_target_names_it_beside_the_rest() {
    for text in [
        format!(r#"{{"ask":"computers",{PROJECT}}}"#),
        format!(r#"{{"ask":"profiles",{PROJECT},"only":null}}"#),
        format!(r#"{{"ask":"projects",{PROJECT}}}"#),
        format!(r#"{{"ask":"threads",{PROJECT},"only":["{OTHER}"],"with_families":true}}"#),
    ] {
        for (text, _) in in_each(&text) {
            stays::<WorkerRequest>(&text);
        }
    }
}

#[test]
fn what_was_used_names_its_target_beside_the_rest() {
    let turn: TurnUsed = serde_json::from_value(turn_used()).unwrap();
    let turn = serde_json::to_string(&turn).unwrap();
    assert!(
        turn.contains(&format!(r#""seq":3,{PROJECT},"profile""#)),
        "{turn}"
    );
    for (text, target) in in_each(&turn) {
        assert_eq!(stays::<TurnUsed>(&text).target, target);
    }
    let used = format!(
        r#"{{"since_ms":1,"thread":"{OTHER}",{PROJECT},"profile":"{T}","usage":{{"input":1,"output":2,"cache_read":3,"cache_write":4}}}}"#
    );
    for (text, target) in in_each(&used) {
        assert_eq!(stays::<Used>(&text).target, target);
    }
}

#[test]
fn an_archived_thread_names_its_target_beside_the_rest() {
    let its = format!(r#"{{"thread":"{OTHER}","title":"a",{PROJECT},"archived_at_ms":1}}"#);
    for (text, target) in in_each(&its) {
        assert_eq!(stays::<ArchivedThread>(&text).target, target);
    }
}

#[test]
fn a_thread_without_exactly_one_target_isnt_read() {
    let its = format!(r#"{{"thread":"{OTHER}","title":"a","archived_at_ms":1}}"#);
    serde_json::from_str::<ArchivedThread>(&its).unwrap_err();
    for ambiguous in [
        format!("{PROJECT},{SPACE}"),
        format!("{SPACE},{PROJECT}"),
        format!("{PROJECT},{PROJECT}"),
        format!("{PROJECT},{CHAT}"),
        format!("{CHAT},{SPACE}"),
        format!("{PROJECT},{SPACE},{CHAT}"),
    ] {
        let its = format!(r#"{{"thread":"{OTHER}","title":"a",{ambiguous},"archived_at_ms":1}}"#);
        serde_json::from_str::<ArchivedThread>(&its).unwrap_err();
        let its = format!(r#"{{"ask":"computers",{ambiguous}}}"#);
        serde_json::from_str::<WorkerRequest>(&its).unwrap_err();
    }
}
