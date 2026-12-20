use super::*;
use serde_json::json;

fn thread() -> ThreadId {
    ThreadId::made_at(1)
}

fn before(asked: &impl Endpoint) -> (String, Value) {
    let BeforeV2 { path, body } = asked.before_v2().unwrap();
    (path, body.unwrap())
}

#[test]
fn a_gateway_before_v2_hears_what_it_knows() {
    let (thread, message) = (thread(), MessageId::made_at(2));
    let folder = UnsavedFolder {
        thread,
        uncommitted: true,
        unpushed: 2,
    };
    let content = vec![Block::text("Now the tests")];
    let its = json!([{"type": "text", "text": "Now the tests"}]);
    let choice = ModelChoice {
        model: "m".into(),
        effort: None,
    };
    let sent = SendMessage {
        thread,
        id: message,
        content: content.clone(),
        seen: Some(4),
    };
    let edit = EditMessage {
        thread,
        message,
        content,
    };
    let folders = vec![folder.clone()];
    let title = "Fix it".to_owned();
    let known = [
        (
            before(&sent),
            json!({"do": "send", "id": message, "content": its, "seen": 4}),
        ),
        (
            before(&edit),
            json!({"do": "edit", "message": message, "content": its}),
        ),
        (
            before(&RemoveMessage { thread, message }),
            json!({"do": "remove", "message": message}),
        ),
        (before(&StopThread { thread }), json!({"do": "interrupt"})),
        (
            before(&ReadThread { thread, upto: 7 }),
            json!({"do": "read", "upto": 7}),
        ),
        (before(&MarkUnread { thread }), json!({"do": "unread"})),
        (before(&ArchiveThread { thread }), json!({"do": "archive"})),
        (
            before(&ArchiveAndDrop { thread, folders }),
            json!({"do": "archive", "drop_folders": [folder]}),
        ),
        (before(&RestoreThread { thread }), json!({"do": "restore"})),
        (before(&DeleteThread { thread }), json!({"do": "delete"})),
        (
            before(&RenameThread { thread, title }),
            json!({"do": "rename", "title": "Fix it"}),
        ),
        (
            before(&ChooseModel { thread, choice }),
            json!({"do": "choose", "choice": {"model": "m"}}),
        ),
    ];
    for ((path, body), its) in known {
        assert_eq!(path, format!("/v1/threads/{thread}"));
        assert_eq!(body, its);
    }
}

#[test]
fn a_gateway_before_v2_is_read_at_its_own_paths() {
    let thread = thread();
    let path = |asked: Option<BeforeV2>| {
        let BeforeV2 { path, body } = asked.unwrap();
        assert_eq!(body, None);
        path.replace(&thread.to_string(), "it")
    };
    let mut follow = FollowThread {
        thread,
        after: 3,
        turns: None,
    };
    let events = "/v1/threads/it/events?after=3&brief=true";
    assert_eq!(path(follow.before_v2()), events);
    follow.turns = Some(30);
    assert_eq!(path(follow.before_v2()), format!("{events}&turns=30"));
    let turns = ListTurns {
        thread,
        before: Some(9),
        limit: Some(5),
    };
    let older = "/v1/threads/it/turns?limit=5&before=9";
    assert_eq!(path(turns.before_v2()), older);
    let mut log = ListEvents {
        thread,
        after: 8,
        limit: None,
        whole: false,
    };
    assert_eq!(path(log.before_v2()), "/v1/threads/it/log?after=8");
    log.whole = true;
    assert_eq!(path(log.before_v2()), "/v1/threads/it/log?after=8&limit=1");
    let search = SearchThreads {
        words: "the race".into(),
        project: None,
        file: Some("a&b.rs".into()),
    };
    let found = "/v1/search?words=the+race&file=a%26b.rs";
    assert_eq!(path(search.before_v2()), found);
}

#[test]
fn what_a_gateway_before_v2_answers_is_understood() {
    let (thread, device) = (thread(), DeviceId::made_at(2));
    let started = |said: Value| serde_json::from_value::<StartedThread>(said).unwrap();
    let on = |device| StartedThread { thread, device };
    assert_eq!(started(json!(thread)), on(None));
    let now = json!({"thread": thread, "device": device});
    assert_eq!(started(now), on(Some(device)));
    let events = |said: Value| serde_json::from_value::<EventList>(said).unwrap();
    assert_eq!(events(json!([])), EventList::default());
    let now = json!({"items": [], "next": 4});
    assert_eq!(events(now).next, Some(4));
}
