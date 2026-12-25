use super::*;
use crate::look::Theme as Choice;
use meh_link::api::views::Did;
use std::{cell::RefCell, sync::OnceLock};

const HEAD: &str = "<style></style><script>connect()</script>";

#[derive(Default)]
struct Recorded(RefCell<Vec<Value>>);

impl View for Recorded {
    fn run(&self, script: &str) {
        let its = script.strip_prefix("meh.receive(").unwrap();
        let its = its.strip_suffix(')').unwrap();
        self.0.borrow_mut().push(serde_json::from_str(its).unwrap());
    }

    fn reload(&self) {}
}

fn thread(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn device(at: u64) -> DeviceId {
    format!("{at:026}").parse().unwrap()
}

fn page(extension: &str, location: PageLocation) -> Page {
    let files = PageFiles {
        html: "<main></main>".into(),
        code: "render()".into(),
    };
    Page {
        key: PageKey {
            gateway: device(1),
            extension: extension.to_owned(),
            from: "one".to_owned(),
            location,
            hash: files.hash(17),
        },
        title: "Graph".to_owned(),
        at: None,
        files,
        data: json!({"only": "all"}),
        threads: Some(json!({"items": [{"thread": thread(1).to_string()}], "omitted": 0})),
    }
}

fn in_a_panel(extension: &str) -> Page {
    page(extension, PageLocation::Thread(thread(1)))
}

struct Harness {
    host: PageHost<Recorded>,
    ids: u64,
}

impl Harness {
    fn new() -> Self {
        let mut host = PageHost::new(Recorded::default(), "meh-app://frame/".into(), HEAD);
        host.set_look(&Look::of(Choice::System, true));
        host.handle_message(&json!({"type": "ready"}));
        Self { host, ids: 0 }
    }

    fn with(page: Page) -> Self {
        let mut harness = Self::new();
        harness.host.show(page);
        harness.finish_loading();
        harness
    }

    fn commands(&self) -> Vec<Value> {
        self.host.view().0.take()
    }

    fn events(&self) -> Vec<Value> {
        let commands = self.commands().into_iter();
        let events = commands.filter_map(|its| {
            let message = its["message"].as_str()?;
            serde_json::from_str(message).ok()
        });
        events.collect()
    }

    fn document(&self) -> u64 {
        self.host.loaded.as_ref().unwrap().document
    }

    fn receive(&mut self, mut message: Value) -> Option<PageAction> {
        message["token"] = json!(self.host.token);
        self.host.handle_message(&message)
    }

    fn finish_loading(&mut self) -> Vec<Value> {
        let document = self.document();
        self.commands();
        self.receive(json!({"type": "loaded", "document": document}));
        self.events()
    }

    fn post(&mut self, request: &Value) -> Option<PageAction> {
        let message = request.to_string();
        let document = self.document();
        self.receive(json!({"type": "message", "document": document, "message": message}))
    }

    fn request(&mut self, mut request: Value) -> Option<PageAction> {
        self.ids += 1;
        request["id"] = json!(self.ids);
        self.post(&request)
    }

    fn open(&mut self, target: &Value) -> Option<PageAction> {
        self.request(json!({"type": "open", "target": target}))
    }

    fn url(&self) -> Option<String> {
        let commands = self.commands().into_iter().rev();
        let mut urls = commands.filter_map(|its| Some(its["url"].as_str()?.to_owned()));
        urls.next()
    }
}

#[test]
fn a_page_is_loaded_once_and_then_only_gets_what_is_new() {
    let mut harness = Harness::new();
    harness.commands();
    harness.host.show(in_a_panel("once"));
    let at = harness.url().unwrap();
    let path = at.strip_prefix("meh-app://frame").unwrap();
    let framed = harness.host.server().frame(path);
    assert!(String::from_utf8(framed.html).unwrap().contains("render()"));
    let again = harness.host.server().frame(path);
    assert_eq!(again.html, LEFT.as_bytes(), "its address works once");
    let events = harness.finish_loading();
    assert_eq!(events[0]["type"], "theme_changed");
    assert_eq!(events[1]["data"], json!({"only": "all"}));

    harness.host.show(in_a_panel("once"));
    assert_eq!(harness.commands(), Vec::<Value>::new(), "nothing is new");
    harness.host.show(Page {
        at: Some(json!({"step": 2})),
        data: json!({"only": "running"}),
        ..in_a_panel("once")
    });
    let events = harness.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["at"], json!({"step": 2}));
    assert_eq!(events[0]["data"], json!({"only": "running"}));
}

#[test]
fn another_place_account_or_file_is_another_page_with_nothing_kept() {
    let first = in_a_panel("kept");
    let with = |change: fn(&mut PageKey)| {
        let mut page = first.clone();
        change(&mut page.key);
        page
    };
    let others = [
        with(|key| key.gateway = device(2)),
        with(|key| key.extension = "another".to_owned()),
        with(|key| key.from = "two".to_owned()),
        with(|key| key.location = PageLocation::Thread(thread(2))),
        with(|key| key.hash = "changed".to_owned()),
    ];
    let mut harness = Harness::with(first.clone());
    harness.post(&json!({"type": "set_state", "value": {"zoom": 2}}));
    let has_state = |harness: &Harness| {
        let at = harness.url().expect("it's loaded");
        let path = at.strip_prefix("meh-app://frame").unwrap();
        let framed = harness.host.server().frame(path);
        String::from_utf8(framed.html)
            .unwrap()
            .contains("{&quot;zoom&quot;:2}")
    };
    for other in others {
        harness.commands();
        harness.host.show(other.clone());
        assert!(!has_state(&harness), "{:?}", other.key);
        harness.host.show(first.clone());
        assert!(
            has_state(&harness),
            "it's there again when it's shown again"
        );
    }
    harness.finish_loading();
    harness.post(&json!({"type": "set_state"}));
    harness.host.unload();
    assert_eq!(harness.commands(), [json!({"type": "unload"})]);
    harness.host.show(first);
    assert!(!has_state(&harness));
}

#[test]
fn only_the_page_thats_there_is_heard_and_only_with_the_hosts_token() {
    let mut harness = Harness::with(in_a_panel("heard"));
    let pressed = json!({"type": "pointer_down"}).to_string();
    let message = json!({"type": "message", "document": harness.document(), "message": pressed});
    assert_eq!(
        harness.host.handle_message(&message),
        None,
        "it has no token"
    );
    assert_eq!(
        harness.receive(message.clone()),
        Some(PageAction::PointerDown)
    );
    harness.host.show(in_a_panel("another"));
    assert_eq!(harness.receive(message), None, "it's from the page before");
    for odd in [
        json!({"type": "app", "id": 1}),
        json!({"type": "openLink", "url": "https://a.dev"}),
        json!({"type": "message", "document": harness.document()}),
        json!({"type": "message", "document": harness.document(), "message": "{"}),
        json!({"type": "message", "document": harness.document(), "message": "a".repeat(100_000)}),
        json!([]),
    ] {
        assert_eq!(harness.host.handle_message(&odd), None);
        if odd.is_object() {
            assert_eq!(harness.receive(odd), None);
        }
    }
}

#[test]
fn what_a_page_opens_is_what_a_row_could() {
    let mut harness = Harness::with(in_a_panel("opens"));
    let its = json!({"kind": "thread", "thread": thread(9).to_string()});
    assert_eq!(harness.open(&its), Some(PageAction::OpenThread(thread(9))));
    for link in ["https://acme.dev/1", "mailto:a@acme.dev"] {
        let its = json!({"kind": "link", "link": link});
        assert_eq!(
            harness.open(&its),
            Some(PageAction::OpenLink(link.to_owned()))
        );
    }
    assert_eq!(harness.events().len(), 3, "each is answered");
    for refused in [
        json!({"kind": "thread", "thread": "../1"}),
        json!({"kind": "link", "link": "javascript:alert(1)"}),
        json!({"kind": "link", "link": "file:///etc/passwd"}),
        json!({"kind": "link", "link": "meh://page/"}),
        json!({"kind": "panel", "panel": "files"}),
    ] {
        assert_eq!(harness.open(&refused), None, "{refused}");
        let events = harness.events();
        assert_eq!(events[0]["type"], "rejected", "{refused}");
    }
}

#[test]
fn the_newest_step_wins_and_the_older_one_ends_without_an_error() {
    let mut harness = Harness::with(in_a_panel("steps"));
    let at = |step: u64| json!({"kind": "at", "at": step});
    let first = harness.open(&at(1));
    let one = PageAction::OpenStep {
        at: json!(1),
        replace: false,
    };
    assert_eq!(first, Some(one));
    assert_eq!(harness.events(), Vec::<Value>::new());
    harness.open(&at(2));
    assert_eq!(harness.events(), [json!({"type": "resolved", "id": 1})]);
    let rendered = |step: u64| Page {
        at: Some(json!(step)),
        ..in_a_panel("steps")
    };
    harness.host.show(rendered(2));
    let events = harness.events();
    assert_eq!(events[0]["type"], "render");
    assert_eq!(events[1], json!({"type": "resolved", "id": 2}));
    assert_eq!(harness.open(&at(2)), None, "it's there already");
    assert_eq!(harness.events(), [json!({"type": "resolved", "id": 3})]);
    harness.open(&at(3));
    assert!(harness.host.open_failed(Some(&json!(3)), "It answered 503"));
    assert!(!harness.host.open_failed(Some(&json!(3)), "It answered 503"));
    let failed = json!({"type": "rejected", "id": 4, "reason": "It answered 503"});
    assert_eq!(harness.events(), [failed]);
}

#[test]
fn an_action_answers_with_what_the_gateway_said_of_it() {
    let mut harness = Harness::with(in_a_panel("acts"));
    let mut run = |confirm: &str| {
        let request = json!({
            "type": "run_action", "name": "asks", "about": {"text": "a"}, "confirm": confirm,
            "user_activation": true,
        });
        match harness.request(request).unwrap() {
            PageAction::RunAction {
                request,
                action,
                confirm,
                user_activation,
            } => {
                assert!(user_activation);
                (request, action, confirm)
            }
            other => panic!("{other:?}"),
        }
    };
    let (first, action, confirm) = run("Ask?");
    assert_eq!(action, json!({"does": "asks", "about": {"text": "a"}}));
    assert_eq!(confirm.as_deref(), Some("Ask?"));
    let (second, _, confirm) = run(" ");
    assert_eq!(confirm, None);
    let why = "No".to_owned();
    let told = |did: Did| {
        let told = OnceLock::new();
        told.set(did).unwrap();
        Arc::new(told)
    };
    let refused = told(Did::Refused { why });
    assert!(harness.host.finish_action(first, &refused, None));
    harness.host.cancel(second);
    let events = harness.events();
    let refused = json!({"status": "refused", "reason": "No"});
    assert_eq!(
        events[0],
        json!({"type": "resolved", "id": 1, "result": refused})
    );
    assert_eq!(events[1]["type"], "rejected");
    let done = told(Did::DONE);
    let is_answered = harness.host.finish_action(first, &done, None);
    assert!(!is_answered, "it was answered before");
}

#[test]
fn an_action_without_a_click_says_so() {
    let mut harness = Harness::with(in_a_panel("alone"));
    let action = harness.request(json!({"type": "run_action", "name": "asks"}));
    let has_activation = match action {
        Some(PageAction::RunAction {
            user_activation, ..
        }) => user_activation,
        other => panic!("{other:?}"),
    };
    assert!(!has_activation);
}

#[test]
fn an_answer_for_a_page_thats_gone_is_nobodys() {
    let mut harness = Harness::with(in_a_panel("gone"));
    let action = harness.request(json!({"type": "run_action", "name": "asks"}));
    let Some(PageAction::RunAction { request, .. }) = action else {
        panic!("it runs an action");
    };
    harness.host.unload();
    let told = SharedDid::default();
    assert!(!harness.host.finish_action(request, &told, None));
    harness.host.show(in_a_panel("gone"));
    harness.finish_loading();
    assert!(!harness.host.settle(request, Ok(json!(1))));
    assert_eq!(harness.events(), Vec::<Value>::new());
}

#[test]
fn only_a_panel_has_actions_and_only_a_thread_it_was_given_has_details() {
    let its = |at: u64| json!({"type": "thread_details", "thread": thread(at).to_string()});
    let mut harness = Harness::with(in_a_panel("details"));
    let Some(PageAction::ReadThreadDetails { read, .. }) = harness.request(its(1)) else {
        panic!("it was given that one");
    };
    assert_eq!((read.thread, &*read.from), (thread(1), "one"));
    assert_eq!(harness.request(its(2)), None);
    assert_eq!(harness.events()[0]["reason"], UNKNOWN_THREAD);
    let project = page("details", PageLocation::Project(ProjectId::made_at(1)));
    let account = page("details", PageLocation::Account);
    for (page, has_threads) in [(project, true), (account, false)] {
        harness.host.show(page);
        harness.finish_loading();
        assert_eq!(
            harness.request(json!({"type": "run_action", "name": "asks"})),
            None
        );
        assert_eq!(harness.events()[0]["reason"], NO_ACTIONS);
        assert_eq!(harness.request(its(1)).is_some(), has_threads);
    }
}

#[test]
fn it_waits_for_only_so_much_at_once() {
    let mut harness = Harness::with(in_a_panel("many"));
    let details = json!({"type": "thread_details", "thread": thread(1).to_string()});
    let all = (0..=MAX_PENDING_REQUESTS).filter_map(|_| harness.request(details.clone()));
    assert_eq!(all.count(), MAX_PENDING_REQUESTS);
    assert_eq!(harness.events()[0]["reason"], TOO_MANY_PENDING);
}

#[test]
fn a_page_that_leaves_comes_back_once_and_then_says_why_until_its_opened_again() {
    let mut harness = Harness::with(in_a_panel("leaves"));
    let leave = |harness: &mut Harness| {
        let document = harness.document();
        harness.receive(json!({"type": "navigated_away", "document": document}));
        harness.commands()
    };
    assert_eq!(leave(&mut harness)[0]["type"], "load");
    assert_eq!(harness.host.problem(), None);
    assert_eq!(leave(&mut harness), [json!({"type": "unload"})]);
    assert_eq!(harness.host.problem(), Some(KEEPS_LEAVING));
    harness.host.show(Page {
        data: json!({"only": "running"}),
        ..in_a_panel("leaves")
    });
    assert_eq!(harness.commands(), Vec::<Value>::new());
    harness.host.unload();
    assert_eq!(harness.host.problem(), None);
    harness.host.show(in_a_panel("leaves"));
    assert_eq!(harness.commands()[0]["type"], "load");
    assert_eq!(leave(&mut harness)[0]["type"], "load", "it starts afresh");
}

#[tokio::test(start_paused = true)]
async fn a_page_that_crashes_loads_again_until_it_keeps_crashing() {
    let mut harness = Harness::with(in_a_panel("crashes"));
    for _ in 0..2 {
        harness.host.crashed();
        assert!(!harness.host.is_visible());
        harness.receive(json!({"type": "ready"}));
        assert_eq!(harness.commands().last().unwrap()["type"], "load");
        let document = harness.document();
        harness.receive(json!({"type": "loaded", "document": document}));
        assert_eq!(harness.events().last().unwrap()["type"], "render");
    }
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    for _ in 0..3 {
        assert_eq!(harness.host.problem(), None);
        harness.host.crashed();
    }
    assert_eq!(harness.host.problem(), Some(KEEPS_CRASHING));
    harness.receive(json!({"type": "ready"}));
    let commands = harness.commands();
    assert!(commands.iter().all(|its| its["type"] != "load"));
    harness.host.unload();
    harness.host.show(in_a_panel("crashes"));
    assert_eq!(harness.commands()[0]["type"], "load", "it starts afresh");
}

#[test]
fn another_look_doesnt_load_it_again() {
    let mut harness = Harness::with(in_a_panel("looks"));
    harness.host.set_look(&Look::of(Choice::System, false));
    let commands = harness.commands();
    assert_eq!(commands[0]["type"], "set_theme");
    assert_eq!(commands.len(), 2, "the host and the page: {commands:?}");
}
