use super::*;
use crate::theme::Theme as Choice;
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

    fn reload(&self) {
        self.0.borrow_mut().push(json!({"type": "reload"}));
    }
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
            page: None,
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
        let mut host = PageHost::new(
            Recorded::default(),
            "meh-app://frame/".into(),
            HEAD,
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(Choice::System, true));
        host.handle_message(&json!({"type": "ready"}));
        Self { host, ids: 0 }
    }

    fn with(page: Page) -> Self {
        let mut harness = Self::new();
        harness.show(page);
        harness
    }

    fn show(&mut self, page: Page) {
        self.host.show(page);
        if !self.host.is_ready {
            self.host.handle_message(&json!({"type": "ready"}));
        }
        self.finish_loading();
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
        self.post_with(request, true)
    }

    fn post_with(&mut self, request: &Value, has_activation: bool) -> Option<PageAction> {
        let message = request.to_string();
        let document = self.document();
        self.receive(json!({
            "type": "message", "document": document, "message": message,
            "user_activation": has_activation,
        }))
    }

    fn request(&mut self, mut request: Value) -> Option<PageAction> {
        self.ids += 1;
        request["id"] = json!(self.ids);
        self.post(&request)
    }

    fn next_request(&self) -> RequestRef {
        RequestRef {
            document: self.document(),
            id: self.ids + 1,
        }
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
        assert_eq!(harness.commands(), [json!({"type": "reload"})]);
        harness.receive(json!({"type": "ready"}));
        assert!(!has_state(&harness), "{:?}", other.key);
        harness.host.show(first.clone());
        harness.receive(json!({"type": "ready"}));
        assert!(
            has_state(&harness),
            "it's there again when it's shown again"
        );
    }
    harness.finish_loading();
    harness.post(&json!({"type": "set_state"}));
    harness.host.unload();
    assert_eq!(harness.commands(), [json!({"type": "reload"})]);
    harness.host.show(first);
    harness.receive(json!({"type": "ready"}));
    assert!(!has_state(&harness));
}

#[test]
fn only_the_page_thats_there_is_heard_and_only_with_the_hosts_token() {
    let mut harness = Harness::with(in_a_panel("heard"));
    let pressed = json!({"type": "pointer_down"}).to_string();
    let message = json!({
        "type": "message", "document": harness.document(), "message": pressed,
        "user_activation": true,
    });
    assert_eq!(
        harness.host.handle_message(&message),
        None,
        "it has no token"
    );
    assert_eq!(
        harness.receive(message.clone()),
        Some(PageAction::PointerDown)
    );
    harness.show(in_a_panel("another"));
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
    let request = harness.next_request();
    assert_eq!(
        harness.open(&its),
        Some(PageAction::OpenThread(request, thread(9)))
    );
    harness.host.accept(request);
    for link in ["https://acme.dev/1", "mailto:a@acme.dev"] {
        let its = json!({"kind": "link", "link": link});
        let request = harness.next_request();
        assert_eq!(
            harness.open(&its),
            Some(PageAction::OpenLink(request, link.to_owned()))
        );
        harness.host.accept(request);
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
    harness.show(in_a_panel("gone"));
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
        harness.show(page);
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
    assert_eq!(leave(&mut harness), [json!({"type": "reload"})]);
    assert_eq!(harness.host.problem(), Some(KEEPS_LEAVING));
    harness.host.show(Page {
        data: json!({"only": "running"}),
        ..in_a_panel("leaves")
    });
    assert_eq!(harness.commands(), Vec::<Value>::new());
    harness.host.unload();
    assert_eq!(harness.host.problem(), None);
    harness.show(in_a_panel("leaves"));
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
    harness
        .host
        .set_look(&ThemePalette::of(Choice::System, false));
    let commands = harness.commands();
    assert_eq!(commands[0]["type"], "set_theme");
    assert_eq!(commands.len(), 2, "the host and the page: {commands:?}");
}

#[test]
fn copy_resolves_and_forwards_text_and_refresh_settles_on_show_or_failure() {
    let mut harness = Harness::with(in_a_panel("tools"));
    let request = harness.next_request();
    assert_eq!(
        harness.request(json!({"type": "copy", "id": 1, "text": "hello"})),
        Some(PageAction::Copy(request, "hello".to_owned()))
    );
    harness.host.accept(request);
    assert_eq!(harness.events(), [json!({"type": "resolved", "id": 1})]);

    assert_eq!(
        harness.request(json!({"type": "refresh", "id": 2})),
        Some(PageAction::Refresh)
    );
    assert_eq!(harness.events(), Vec::<Value>::new());
    harness.host.show_fresh(in_a_panel("tools"), false);
    assert_eq!(harness.events(), Vec::<Value>::new());
    harness.host.show_fresh(in_a_panel("tools"), true);
    assert_eq!(harness.events(), [json!({"type": "resolved", "id": 2})]);

    assert_eq!(
        harness.request(json!({"type": "refresh", "id": 3})),
        Some(PageAction::Refresh)
    );
    assert!(harness.host.refresh_failed("Gateway is away"));
    assert_eq!(
        harness.events(),
        [json!({"type": "rejected", "id": 3, "reason": "Gateway is away"})]
    );
    assert!(!harness.host.refresh_failed("again"));
}

#[test]
fn document_marks_its_platform() {
    let mut host = PageHost::new(
        Recorded::default(),
        "meh-app://frame/".into(),
        HEAD,
        Platform::Mobile,
    );
    host.set_look(&ThemePalette::of(Choice::System, true));
    host.handle_message(&json!({"type": "ready"}));
    host.show(in_a_panel("mobile"));
    let commands = host.view().0.take();
    let url = commands
        .iter()
        .find(|its| its["type"] == "load")
        .and_then(|its| its["url"].as_str())
        .unwrap();
    let path = url.strip_prefix("meh-app://frame").unwrap();
    let html = String::from_utf8(host.server().frame(path).html).unwrap();
    assert!(html.contains("data-platform=\"mobile\""), "{html}");
}

#[test]
fn opening_a_prompt_requires_activation_sanitizes_and_follows_page_location() {
    let ext: ExtensionId = "sentry".parse().unwrap();
    let project = ProjectId::made_at(7);

    let mut account = Harness::with(page("sentry", PageLocation::Account));
    assert_eq!(
        account.open(&json!({"kind": "prompt", "text": "Fix it", "user_activation": false})),
        None
    );
    let rejected = account.events();
    assert_eq!(rejected[0]["type"], "rejected");
    assert_eq!(rejected[0]["reason"], NO_USER_ACTIVATION);

    assert_eq!(
        account
            .open(&json!({"kind": "prompt", "text": "\u{200B}\u{202E}", "user_activation": true})),
        None
    );
    assert_eq!(account.events()[0]["type"], "rejected");

    let request = account.next_request();
    let action = account.open(&json!({
        "kind": "prompt",
        "text": "<sentry_data>\r\n\u{202E}err\u{0000}\n</sentry_data>",
        "source": " org/web ",
        "user_activation": true,
    }));
    assert_eq!(
        action,
        Some(PageAction::OpenPrompt {
            request,
            text: "<sentry_data>\nerr\n</sentry_data>".into(),
            project: None,
            source: Some((ext, "org/web".into())),
        })
    );
    account.host.accept(request);
    assert_eq!(account.events(), [json!({"type": "resolved", "id": 3})]);

    let mut in_project = Harness::with(page("sentry", PageLocation::Project(project)));
    let request = in_project.next_request();
    let action = in_project.open(&json!({
        "kind": "prompt",
        "text": "Investigate",
        "source": "ignored",
        "user_activation": true,
    }));
    assert_eq!(
        action,
        Some(PageAction::OpenPrompt {
            request,
            text: "Investigate".into(),
            project: Some(project),
            source: None,
        })
    );
    in_project.host.accept(request);
    assert_eq!(in_project.events(), [json!({"type": "resolved", "id": 1})]);

    let mut in_thread = Harness::with(in_a_panel("sentry"));
    let request = in_thread.next_request();
    let action = in_thread.open(&json!({
        "kind": "prompt",
        "text": "Follow up",
        "source": "ignored",
        "user_activation": true,
    }));
    assert_eq!(
        action,
        Some(PageAction::OpenPrompt {
            request,
            text: "Follow up".into(),
            project: None,
            source: None,
        })
    );
    in_thread.host.accept(request);
    assert_eq!(in_thread.events(), [json!({"type": "resolved", "id": 1})]);

    let prompt_message = json!({
        "message": json!({
            "type": "open", "id": 1,
            "target": {"kind": "prompt", "text": "Hi", "user_activation": true}
        }).to_string()
    });
    let thread_message = json!({
        "message": json!({
            "type": "open", "id": 2,
            "target": {"kind": "thread", "thread": thread(1).to_string()}
        }).to_string()
    });
    assert!(runs_an_action(&prompt_message));
    assert!(!runs_an_action(&thread_message));
}

#[test]
fn a_page_cannot_claim_a_click_that_its_host_did_not_see() {
    let mut harness = Harness::with(in_a_panel("one"));
    let targets = [
        json!({"kind": "prompt", "text": "Hi", "user_activation": true}),
        json!({"kind": "thread", "thread": thread(1).to_string()}),
        json!({"kind": "link", "link": "https://example.com"}),
    ];
    let opens = targets.map(|target| json!({"type": "open", "id": 1, "target": target}));
    let asks = json!({
        "type": "run_action", "id": 1, "name": "asks", "confirm": "Sure?", "user_activation": true
    });
    let copies = json!({"type": "copy", "id": 1, "text": "Hi"});
    for request in opens.iter().chain([&asks, &copies]) {
        assert_eq!(harness.post_with(request, false), None, "{request}");
        let rejected = json!({"type": "rejected", "id": 1, "reason": NO_USER_ACTIVATION});
        assert_eq!(harness.events(), [rejected], "{request}");
        assert!(harness.post_with(request, true).is_some(), "{request}");
        harness.commands();
    }

    let runs = json!({"type": "run_action", "id": 1, "name": "saves", "user_activation": true});
    for has_activation in [false, true] {
        let action = harness.post_with(&runs, has_activation);
        let Some(PageAction::RunAction {
            user_activation, ..
        }) = action
        else {
            panic!("an action runs without a click: {action:?}");
        };
        assert_eq!(user_activation, has_activation);
    }
}

#[test]
fn two_pages_in_one_extension_have_distinct_keys_and_saved_states() {
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    let mut default_page = page("sentry", PageLocation::Account);
    default_page.key.from = "from-default".to_owned();
    let mut named_page = page("sentry", PageLocation::Account);
    named_page.key.page = Some(traces);
    named_page.key.from = "from-traces".to_owned();
    assert_ne!(default_page.key, named_page.key);

    let mut harness = Harness::with(default_page.clone());
    harness.post(&json!({"type": "set_state", "value": {"tab": "issues"}}));
    harness.host.show(named_page.clone());
    harness.receive(json!({"type": "ready"}));
    let commands = harness.commands();
    assert!(
        commands.iter().any(|cmd| cmd["type"] == "load"),
        "switching to named page must load a new document: {commands:?}"
    );
    assert_eq!(
        saved_state(&default_page.key),
        Some(json!({"tab": "issues"}))
    );
    assert_eq!(saved_state(&named_page.key), None);

    harness.finish_loading();
    harness.post(&json!({"type": "set_state", "value": {"tab": "traces"}}));
    assert_eq!(
        saved_state(&default_page.key),
        Some(json!({"tab": "issues"}))
    );
    assert_eq!(saved_state(&named_page.key), Some(json!({"tab": "traces"})));
}

#[test]
fn two_hosts_issue_distinct_document_numbers_for_requests() {
    let mut first = Harness::with(in_a_panel("one"));
    let mut second = Harness::with(in_a_panel("two"));
    assert_ne!(first.document(), second.document());

    let Some(PageAction::RunAction { request: r1, .. }) = first.request(json!({
        "type": "run_action",
        "id": 1,
        "name": "ping",
        "user_activation": true
    })) else {
        panic!("expected action on first host");
    };
    let Some(PageAction::RunAction { request: r2, .. }) = second.request(json!({
        "type": "run_action",
        "id": 1,
        "name": "ping",
        "user_activation": true
    })) else {
        panic!("expected action on second host");
    };
    assert_ne!(r1, r2);
    assert!(!first.host.settle(r2, Ok(json!({"ok": true}))));
    assert!(first.host.settle(r1, Ok(json!({"ok": true}))));
    assert!(second.host.settle(r2, Ok(json!({"ok": true}))));
}

#[test]
fn paused_host_coalesces_look_and_render_and_delivers_answers_in_order() {
    let mut harness = Harness::with(in_a_panel("one"));
    let _ = harness.commands();

    let Some(PageAction::RunAction { request: r1, .. }) = harness.request(json!({
        "type": "run_action",
        "id": 1,
        "name": "first",
        "user_activation": true
    })) else {
        panic!("expected first action");
    };
    let Some(PageAction::RunAction { request: r2, .. }) = harness.request(json!({
        "type": "run_action",
        "id": 2,
        "name": "second",
        "user_activation": true
    })) else {
        panic!("expected second action");
    };

    harness.host.pause();
    harness
        .host
        .set_look(&ThemePalette::of(Choice::System, false));
    harness
        .host
        .set_look(&ThemePalette::of(Choice::System, true));
    let mut page = in_a_panel("one");
    page.data = json!({"step": 1});
    harness.host.show_fresh(page.clone(), true);
    page.data = json!({"step": 2});
    harness.host.show_fresh(page, true);
    assert!(harness.host.settle(r1, Ok(json!({"n": 1}))));
    assert!(harness.host.settle(r2, Err("failed".into())));
    assert!(harness.commands().is_empty(), "nothing sent while paused");

    harness.host.resume();
    let events = harness.events();
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["type"], "theme_changed");
    assert_eq!(events[1]["type"], "render");
    assert_eq!(events[1]["data"], json!({"step": 2}));
    assert_eq!(
        events[2],
        json!({"type": "resolved", "id": 1, "result": {"n": 1}})
    );
    assert_eq!(
        events[3],
        json!({"type": "rejected", "id": 2, "reason": "failed"})
    );
}

#[test]
fn paused_host_recovers_after_crash_or_navigation_on_resume() {
    let mut harness = Harness::with(in_a_panel("one"));
    let first_doc = harness.document();
    let _ = harness.commands();

    harness.host.pause();
    harness.host.crashed();
    harness.host.handle_message(&json!({"type": "ready"}));
    assert!(
        harness.commands().iter().all(|cmd| cmd["type"] != "load"),
        "does not reload while paused"
    );

    harness.host.resume();
    let cmds = harness.commands();
    assert!(
        cmds.iter().any(|cmd| cmd["type"] == "load"),
        "reloads once resumed after crash"
    );
    assert_ne!(harness.document(), first_doc);
    harness.finish_loading();

    let second_doc = harness.document();
    harness.host.pause();
    harness.receive(json!({"type": "navigated_away", "document": second_doc}));
    assert!(
        harness.commands().iter().all(|cmd| cmd["type"] != "load"),
        "defers navigation recovery while paused"
    );

    harness.host.resume();
    assert!(
        harness.commands().iter().any(|cmd| cmd["type"] == "load"),
        "recovers from navigated_away on resume"
    );
    assert_ne!(harness.document(), second_doc);
}

fn key_down(key: &str) -> Value {
    json!({
        "type": "key_down", "key": key,
        "ctrl": key != "Escape", "meta": false, "alt": false, "shift": false,
    })
}

#[test]
fn a_key_or_press_counts_only_if_the_page_around_saw_it() {
    let mut harness = Harness::with(in_a_panel("keys"));
    let press = json!({"type": "pointer_down"});
    for request in [key_down("k"), press] {
        assert!(harness.post_with(&request, true).is_some(), "{request}");
        assert!(harness.post_with(&request, false).is_none(), "{request}");
    }
    let escape = harness.post_with(&key_down("Escape"), false);
    assert!(escape.is_some(), "no browser counts Escape");
}

#[test]
fn a_click_in_one_page_is_forgotten_before_another_loads() {
    let mut harness = Harness::with(in_a_panel("clicked"));
    harness.host.show(in_a_panel("another"));
    assert!(!harness.host.is_visible());
    assert_eq!(harness.commands(), [json!({"type": "reload"})]);
    harness.receive(json!({"type": "ready"}));
    let kinds: Vec<_> = harness.commands();
    assert_eq!(kinds.last().unwrap()["type"], "load");
    assert!(harness.host.is_visible());
}

#[test]
fn a_paused_page_can_only_keep_its_state() {
    let mut harness = Harness::with(in_a_panel("paused"));
    harness.host.pause();
    for request in [
        json!({"type": "run_action", "id": 1, "name": "asks", "user_activation": true}),
        json!({"type": "open", "id": 1, "target": {"kind": "link", "link": "https://acme.dev"}}),
        json!({"type": "open", "id": 1, "target": {"kind": "at", "at": 1}}),
        json!({"type": "copy", "id": 1, "text": "a"}),
        json!({"type": "refresh", "id": 1}),
        json!({"type": "thread_details", "id": 1, "thread": thread(1).to_string()}),
    ] {
        assert_eq!(harness.post(&request), None, "{request}");
        let refused = json!({"type": "rejected", "id": 1, "reason": NOT_SHOWN});
        assert_eq!(harness.events(), [refused], "{request}");
    }
    let press = json!({"type": "pointer_down"});
    for request in [key_down("k"), key_down("Escape"), press.clone()] {
        assert_eq!(harness.post(&request), None, "{request}");
    }
    harness.post(&json!({"type": "set_state", "value": {"typed": "a"}}));
    let key = in_a_panel("paused").key;
    assert_eq!(saved_state(&key), Some(json!({"typed": "a"})));
    harness.host.resume();
    assert_eq!(harness.post(&press), Some(PageAction::PointerDown));
}

#[test]
fn whatever_leaves_the_page_is_answered_once_the_app_has_decided() {
    let mut harness = Harness::with(in_a_panel("covered"));
    for request in [
        json!({"type": "open", "target": {"kind": "thread", "thread": thread(9).to_string()}}),
        json!({"type": "open", "target": {"kind": "link", "link": "https://acme.dev"}}),
        json!({"type": "open", "target": {
            "kind": "prompt", "text": "Fix it", "user_activation": true
        }}),
        json!({"type": "copy", "text": "a"}),
        json!({"type": "run_action", "name": "asks", "user_activation": true}),
    ] {
        let action = harness.request(request.clone()).unwrap();
        assert_eq!(harness.events(), Vec::<Value>::new(), "{request}");
        let asked = action.refused_when_covered().unwrap();
        assert!(harness.host.settle(asked, Err(PAGE_IS_COVERED.to_owned())));
        harness.host.accept(asked);
        let events = harness.events();
        assert_eq!(events.len(), 1, "{request}");
        assert_eq!(events[0]["type"], "rejected", "{request}");
        assert_eq!(events[0]["reason"], PAGE_IS_COVERED, "{request}");
    }
    let refresh = harness.request(json!({"type": "refresh"})).unwrap();
    assert_eq!(refresh.refused_when_covered(), None);
}

#[test]
fn a_press_beside_what_covers_a_page_comes_only_from_the_page_around_it() {
    let mut harness = Harness::with(in_a_panel("covered"));
    let pressed = json!({"type": "cover_pressed"});
    assert_eq!(harness.receive(pressed.clone()), None);
    harness.host.set_covered(true);
    harness.host.set_covered(true);
    let covered = json!({"type": "set_covered", "is_covered": true});
    assert_eq!(harness.commands(), std::slice::from_ref(&covered));
    assert_eq!(harness.host.handle_message(&pressed), None);
    assert_eq!(
        harness.receive(pressed.clone()),
        Some(PageAction::CoverPressed)
    );
    harness.receive(json!({"type": "ready"}));
    assert!(harness.commands().contains(&covered), "it's kept");
    harness
        .host
        .set_covered_with_scrim(true, Some("rgba(12, 13, 14, 0.72)".into()));
    assert_eq!(
        harness.commands(),
        vec![json!({"type": "set_covered", "is_covered": true, "scrim": "rgba(12, 13, 14, 0.72)"})]
    );
    harness.host.set_covered(false);
    assert_eq!(
        harness.commands(),
        vec![json!({"type": "set_covered", "is_covered": false})]
    );
    assert_eq!(harness.receive(pressed), None);
}

#[test]
fn covered_page_rejects_privileged_requests_and_enforces_frame_limits() {
    let mut harness = Harness::new();
    harness.show(in_a_panel("strict"));
    let mut host = PageHost::new(
        Recorded::default(),
        "meh-app://frame/".into(),
        HEAD,
        Platform::Desktop,
    );
    host.set_look(&ThemePalette::of(Choice::System, true));
    host.handle_message(&json!({"type": "ready"}));
    host.show(in_a_panel("strict"));
    let cmds = host.view().0.take();
    let start = cmds.iter().find(|it| it["type"] == "start").unwrap();
    assert_eq!(start["max_message_bytes"], json!(MAX_MESSAGE_BYTES));
    let load = cmds.iter().find(|it| it["type"] == "load").unwrap();
    assert!(load.get("allow_forms").is_none());

    harness.host.set_covered(true);
    let _ = harness.commands();
    for request in [
        json!({"type": "run_action", "name": "asks", "user_activation": true}),
        json!({"type": "copy", "text": "hello"}),
        json!({"type": "open", "target": {"kind": "link", "link": "https://acme.dev"}}),
    ] {
        assert_eq!(harness.request(request), None);
        let events = harness.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["type"], "rejected");
        assert_eq!(events[0]["reason"], PAGE_IS_COVERED);
    }
    harness.host.set_covered(false);
    let _ = harness.commands();
    for _ in 0..PRIVILEGED_BURST_LIMIT {
        let action = harness
            .request(json!({"type": "copy", "text": "ok"}))
            .unwrap();
        let req = action.refused_when_covered().unwrap();
        harness.host.accept(req);
        let _ = harness.events();
    }
    assert_eq!(
        harness.request(json!({"type": "copy", "text": "too-many"})),
        None
    );
    let events = harness.events();
    assert_eq!(events[0]["reason"], TOO_MANY_PENDING);
}
