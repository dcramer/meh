use super::*;
use meh_link::api::views::{HtmlPage, PageFiles};

const DETAILS: &str = "ReadThreadDetails";

fn rendered(only: &str) -> Looked {
    let files = PageFiles {
        html: "<main></main>".into(),
        code: "render()".into(),
    };
    let words = "Update meh to see this.".to_owned();
    let page = HtmlPage {
        api: 17,
        hash: files.hash(17),
        files: Some(files),
        data: json!({"only": only}),
        threads: None,
    };
    Looked {
        as_of: only.to_owned(),
        page: Some(Box::new(page)),
        ..looked(View::Text { text: words })
    }
}

fn with_threads(threads: &[ThreadId]) -> Looked {
    let mut its = rendered("all");
    let items: Vec<_> = threads.iter().map(|its| json!({"thread": its})).collect();
    if let Some(page) = &mut its.page {
        page.threads = Some(json!({"items": items, "omitted": 0}));
    }
    its
}

impl Shown {
    fn receives(&mut self, kind: &str) -> Value {
        let command = |said: &Value| {
            let js = said["js"].as_str()?;
            let command = js.strip_prefix("meh.receive(")?.strip_suffix(')')?;
            let command: Value = serde_json::from_str(command).ok()?;
            (command["type"] == kind).then_some(command)
        };
        command(&self.until(|said| command(said).is_some())).expect("it's sent")
    }
}

struct TestPage {
    its: Shown,
    token: String,
    document: Value,
}

impl TestPage {
    fn open(looked: &Looked) -> Self {
        let mut its = shown();
        its.says.holds(DETAILS);
        its.looks(json!({"step": 1}));
        its.answers(looked);
        let said = its.until(|said| said["heard"] == "look" && said["html"] == true);
        assert_eq!(said["view"], Value::Null, "nothing beside the page");
        assert_eq!(said["title"], "Toy");
        its.ask(json!({"ask": "page_said", "of": "html", "said": {"type": "ready"}}));
        let token = its.receives("start")["token"].as_str().expect("one").into();
        let document = its.receives("load")["document"].clone();
        let mut page = Self {
            its,
            token,
            document,
        };
        page.receive(json!({"type": "loaded"}));
        page
    }

    fn receive(&mut self, mut event: Value) {
        event["token"] = json!(self.token);
        event["document"] = self.document.clone();
        self.its
            .ask(json!({"ask": "page_said", "of": "html", "said": event}));
    }

    fn request(&mut self, request: &Value) {
        self.receive(json!({
            "type": "message", "message": request.to_string(), "user_activation": true,
        }));
    }

    fn reloads(&mut self) {
        assert_eq!(self.its.hears("reload_page")["of"], "html");
    }

    fn event(&mut self, kind: &str) -> Value {
        loop {
            let posted = self.its.receives("post");
            let message = posted["message"].as_str().expect("words");
            let event: Value = serde_json::from_str(message).expect("an event");
            if event["type"] == kind {
                return event;
            }
        }
    }

    fn gets_nothing_more(&mut self) {
        self.its.draws();
        let sent = self.its.heard.iter().find(|said| {
            let js = said["js"].as_str().unwrap_or_default();
            js.contains("\"post\"") || js.contains("\"load\"")
        });
        assert_eq!(sent, None);
    }

    fn looks(&mut self, step: u32, at: &str) {
        self.its.looks(json!({"step": step, "at": at}));
    }
}

#[test]
fn a_page_that_opens_a_step_stays_until_that_is_there_and_isnt_loaded_again() {
    let mut page = TestPage::open(&rendered("all"));
    assert_eq!(page.event("render")["data"], json!({"only": "all"}));

    let at = json!({"only": "working"});
    page.request(
        &json!({"type": "open", "id": 1, "target": {"kind": "at", "at": at, "replace": true}}),
    );
    page.its.hears_no_more("open_html_step");
    page.its.hears_no_more("look");
    page.its.answers(&rendered("working"));
    let opens = page.its.hears("open_html_step");
    assert_eq!(
        (&opens["step"], &opens["replace"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(opens["at"], at.to_string());
    page.gets_nothing_more();

    page.looks(2, &at.to_string());
    assert_eq!(page.its.hears("look")["html"], true, "without a wait");
    let draws = page.event("render");
    assert_eq!((&draws["at"], &draws["data"]), (&at, &at));
    assert_eq!(page.event("resolved")["id"], 1);

    page.looks(1, "");
    let back = page.event("render");
    assert_eq!(back["at"], Value::Null);
    assert_eq!(back["data"], json!({"only": "all"}), "back where it was");
    page.gets_nothing_more();
}

#[test]
fn a_step_that_fails_is_only_told_to_the_page() {
    let mut page = TestPage::open(&rendered("all"));
    page.event("render");
    page.request(
        &json!({"type": "open", "id": 4, "target": {"kind": "at", "at": "nowhere", "replace": false}}),
    );
    let failed = Looked {
        is: Saw::Failed("there's no such step".to_owned()),
        ..text("")
    };
    page.its.answers(&failed);
    let fails = page.event("rejected");
    assert_eq!(fails["id"], 4);
    assert_eq!(fails["reason"], "There's no such step.");
    page.its.hears_no_more("open_html_step");
    page.its.hears_no_more("look");
}

#[test]
fn an_action_that_asks_first_goes_only_once_its_confirmed() {
    let mut page = TestPage::open(&rendered("all"));
    let act = |id: u64| {
        json!({
            "type": "run_action", "id": id, "name": "asks", "about": 7, "confirm": "Sure?",
            "user_activation": true,
        })
    };
    page.request(&act(1));
    let asks = page.its.hears("confirm_html_action");
    assert_eq!(
        (&asks["question"], &asks["button"]),
        (&json!("Sure?"), &json!("Continue"))
    );
    page.its
        .ask(json!({"ask": "answer_html_confirmation", "number": asks["number"], "yes": false}));
    assert_eq!(page.event("rejected")["id"], 1);
    assert_eq!(page.its.asked(CLICK), Vec::<Value>::new());

    page.request(&act(2));
    let number = page.its.hears("confirm_html_action")["number"].clone();
    let done = json!({"did": "done", "nothing": true, "now": null});
    page.its.says.will_say_to(CLICK, Ok(done));
    let yes = json!({"ask": "answer_html_confirmation", "number": number, "yes": true});
    page.its.ask(yes.clone());
    let answers = page.event("resolved");
    assert_eq!(
        (&answers["id"], &answers["result"]["status"]),
        (&json!(2), &json!("done"))
    );
    page.its.ask(yes);
    let clicked = page.its.clicked();
    assert_eq!(clicked.len(), 1, "one yes is one click");
    assert_eq!(clicked[0]["user_activation"], Value::Null, "a click is one");
    assert_eq!(clicked[0]["action"], json!({"does": "asks", "about": 7}));
    page.its.hears_no_more("toasts");
}

#[test]
fn a_page_leads_to_a_thread_and_gets_details_only_of_its_own() {
    let (own, other) = (ThreadId::made_at(3), ThreadId::made_at(4));
    let mut page = TestPage::open(&with_threads(&[own]));
    page.request(&json!({"type": "open", "id": 1, "target": {"kind": "thread", "thread": own}}));
    assert_eq!(
        page.its.hears("open_thread_from_html")["thread"],
        json!(own)
    );

    page.request(&json!({"type": "thread_details", "id": 2, "thread": other}));
    assert_eq!(page.event("rejected")["id"], 2);
    page.its
        .says
        .will_say_to(DETAILS, Ok(json!({"groups": []})));
    page.request(&json!({"type": "thread_details", "id": 3, "thread": own}));
    let details = loop {
        let answers = page.event("resolved");
        if answers["id"] == 3 {
            break answers;
        }
    };
    assert_eq!(details["result"], json!({"groups": []}));
    let asked = page.its.asked(DETAILS);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["thread"], json!(own));
}

#[test]
fn a_page_goes_with_its_question_as_soon_as_its_extension_does() {
    let mut page = TestPage::open(&rendered("all"));
    page.request(&json!({"type": "run_action", "id": 1, "name": "asks", "confirm": "Sure?"}));
    let number = page.its.hears("confirm_html_action")["number"].clone();
    page.its.has(Some(vec![]));
    page.reloads();
    page.its
        .until(|said| said["heard"] == "confirm_html_action" && said["question"].is_null());
    page.its
        .ask(json!({"ask": "answer_html_confirmation", "number": number, "yes": true}));
    assert_eq!(page.its.asked(CLICK), Vec::<Value>::new());
}

#[test]
fn a_page_leaves_once_its_closed_but_not_while_the_app_is_in_the_back() {
    let mut page = TestPage::open(&rendered("all"));
    page.event("render");
    for ask in ["in_back", "in_front"] {
        page.its.ask(json!({"ask": ask}));
    }
    page.its.answers(&rendered("all"));
    page.gets_nothing_more();
    page.its.ask(json!({"ask": "look_away"}));
    page.reloads();
}

#[test]
fn an_action_no_click_led_to_says_so() {
    let mut page = TestPage::open(&rendered("all"));
    let done = json!({"did": "done", "nothing": true, "now": null});
    page.its.says.will_say_to(CLICK, Ok(done));
    page.request(&json!({"type": "run_action", "id": 1, "name": "saves"}));
    assert_eq!(page.event("resolved")["id"], 1);
    assert_eq!(page.its.clicked()[0]["user_activation"], false);
}

#[test]
fn a_page_that_crashed_is_loaded_again() {
    let mut page = TestPage::open(&rendered("all"));
    page.its.ask(json!({"ask": "page_crashed", "of": "html"}));
    page.reloads();
    let ready = json!({"ask": "page_said", "of": "html", "said": {"type": "ready"}});
    page.its.ask(ready);
    page.document = page.its.receives("load")["document"].clone();
    page.receive(json!({"type": "loaded"}));
    page.its.receives("post");
}

#[test]
fn a_page_that_keeps_leaving_is_closed_and_says_why() {
    let mut page = TestPage::open(&rendered("all"));
    page.receive(json!({"type": "navigated_away"}));
    page.document = page.its.receives("load")["document"].clone();
    page.receive(json!({"type": "navigated_away"}));
    page.reloads();
    let said = page.its.hears("look");
    assert_eq!(said["html"], false);
    let trouble = said["trouble"].as_str().expect("why");
    assert!(trouble.contains("went to another address"), "{trouble}");

    page.its.looks(json!({"step": 1, "again": true}));
    let ready = json!({"ask": "page_said", "of": "html", "said": {"type": "ready"}});
    page.its.ask(ready);
    page.its.receives("load");
}

#[test]
fn a_page_copies_text_and_refreshes_in_place() {
    let mut page = TestPage::open(&rendered("all"));
    assert_eq!(page.event("render")["data"], json!({"only": "all"}));

    page.request(&json!({"type": "copy", "id": 1, "text": "copied"}));
    assert_eq!(page.event("resolved")["id"], 1);
    assert_eq!(page.its.hears("copy")["text"], "copied");

    page.request(&json!({"type": "refresh", "id": 2}));
    page.its.answers(&rendered("fresh"));
    assert_eq!(page.event("render")["data"], json!({"only": "fresh"}));
    assert_eq!(page.event("resolved")["id"], 2);

    page.its.bench.actor.board.is_cut_off();
    page.request(&json!({"type": "refresh", "id": 3}));
    let rejected = page.event("rejected");
    assert_eq!(rejected["id"], 3);
    assert_eq!(rejected["reason"], meh_client::html_page::GATEWAY_IS_AWAY);
}

fn open_account_page(extension: &str, looked: &Looked) -> TestPage {
    let mut its = shown();
    its.says.holds("LookAtPage");
    its.says.holds("StartThread");
    let mut index = Box::new((*its.bench.actor.board.index).clone());
    let package = meh_proto::extension::Package::new("{}", "a");
    let mut kept = meh_proto::extension::InstalledExtension::without_files(&package);
    kept.installation = Some("1-0".into());
    index.state.extension_facts = None;
    index.state.extensions.insert(extension.to_owned(), kept);
    index.state.only_facts();
    index.state.accounts.insert(
        extension.parse().unwrap(),
        meh_link::shared::SignedIn {
            installation: Some("1-0".into()),
            since_ms: 10,
            is_over: false,
        },
    );
    index.views = Some(vec![Place {
        inside: Inside::Account,
        name: "Errors".into(),
        ..place(extension, &[])
    }]);
    its.bench.actor.told(Told::News(News::All { index }));
    its.draws();
    its.heard.clear();
    its.says.will_say_to("LookAtPage", Ok(json!(looked)));
    its.ask(json!({"ask": "look", "page": extension, "step": 1}));
    its.until(|said| said["heard"] == "look" && said["html"] == true);
    its.ask(json!({"ask": "page_said", "of": "html", "said": {"type": "ready"}}));
    let token = its.receives("start")["token"].as_str().expect("one").into();
    let document = its.receives("load")["document"].clone();
    let mut page = TestPage {
        its,
        token,
        document,
    };
    page.receive(json!({"type": "loaded"}));
    page.event("render");
    page
}

#[test]
fn a_locked_phone_refuses_a_prompt_from_html() {
    let mut page = TestPage::open(&rendered("all"));
    page.its.ask(json!({"ask": "choose_lock", "on": true}));
    page.its.ask(json!({"ask": "lock"}));
    page.its.heard.clear();
    page.request(&json!({
        "type": "open", "id": 1,
        "target": {"kind": "prompt", "text": "Fix it", "user_activation": true},
    }));
    page.its.hears_no_more("open_prompt_from_html");
    assert_eq!(page.its.bench.actor.board.drafts().text(&Of::New), "");
}

#[test]
fn opening_a_prompt_guards_existing_text_attachment_and_in_flight_attachments_without_resetting_other_drafts()
 {
    let mut page = TestPage::open(&rendered("all"));
    let thread = page.its.thread;
    let project = page.its.bench.actor.board.index.threads[&thread]
        .target
        .project()
        .unwrap();
    let set_before = page.its.bench.actor.writing.set();

    page.its
        .bench
        .actor
        .board
        .types(&Of::Thread(thread), "Unsaved thread draft");

    let file = page
        .its
        .bench
        .actor
        .board
        .drafts()
        .keeper()
        .keep("note.txt", Brings::Bytes(b"hi".to_vec()), 1)
        .unwrap();
    page.its.bench.actor.board.attaches(&Of::New, file);
    page.its.heard.clear();

    page.request(&json!({
        "type": "open", "id": 1,
        "target": {"kind": "prompt", "text": "Investigate issue", "user_activation": true},
    }));
    assert_eq!(page.event("resolved")["id"], 1);
    let asks = page.its.hears("confirm_html_action");
    assert_eq!(asks["question"], "Replace your draft in New thread?");
    assert_eq!(asks["button"], "Replace");
    page.its.hears_no_more("open_prompt_from_html");

    page.its.ask(json!({
        "ask": "answer_html_confirmation", "number": asks["number"], "yes": false
    }));
    page.its.hears_no_more("open_prompt_from_html");
    assert_eq!(
        page.its.bench.actor.board.drafts().attached(&Of::New).len(),
        1
    );

    page.request(&json!({
        "type": "open", "id": 2,
        "target": {"kind": "prompt", "text": "Investigate issue", "user_activation": true},
    }));
    let number = page.its.hears("confirm_html_action")["number"].clone();
    page.its.ask(json!({
        "ask": "answer_html_confirmation", "number": number, "yes": true
    }));
    let replaced = page.its.hears("replace_draft");
    assert_eq!(replaced["key"], "new");
    assert_eq!(replaced["text"], "Investigate issue");
    page.its.hears_no_more("drafts");
    assert_eq!(page.its.bench.actor.writing.set(), set_before);
    assert_eq!(
        page.its
            .bench
            .actor
            .board
            .drafts()
            .text(&Of::Thread(thread)),
        "Unsaved thread draft"
    );
    let opened = page.its.hears("open_prompt_from_html");
    assert_eq!(opened["project"], json!(project));
    assert_eq!(opened["needs_project"], false);
    assert_eq!(
        page.its.bench.actor.board.drafts().text(&Of::New),
        "Investigate issue"
    );
    assert!(
        page.its
            .bench
            .actor
            .board
            .drafts()
            .attached(&Of::New)
            .is_empty()
    );

    page.its.bench.actor.board.types(&Of::New, "");
    page.its.heard.clear();
    let generation = page
        .its
        .bench
        .actor
        .draft_generations
        .get(&Of::New)
        .copied()
        .unwrap_or(0);
    *page.its.bench.actor.arriving.entry(Of::New).or_default() += 1;
    page.request(&json!({
        "type": "open", "id": 3,
        "target": {"kind": "prompt", "text": "After in-flight", "user_activation": true},
    }));
    let in_flight_confirm = page.its.hears("confirm_html_action");
    assert_eq!(
        in_flight_confirm["question"],
        "Replace your draft in New thread?"
    );
    page.its.ask(json!({
        "ask": "answer_html_confirmation", "number": in_flight_confirm["number"], "yes": true
    }));
    page.its.hears("open_prompt_from_html");

    let stale = page
        .its
        .bench
        .actor
        .board
        .drafts()
        .keeper()
        .keep("stale.txt", Brings::Bytes(b"late".to_vec()), 2)
        .unwrap();
    page.its.heard.clear();
    page.its
        .bench
        .actor
        .finished(Done::Attached(Some(77), Of::New, generation, Ok(stale)));
    assert_eq!(page.its.hears("reply")["id"], 77);
    assert!(
        page.its
            .bench
            .actor
            .board
            .drafts()
            .attached(&Of::New)
            .is_empty()
    );
    assert!(!page.its.bench.actor.arriving.contains_key(&Of::New));

    page.its.bench.actor.board.types(&Of::New, "");
    page.its.heard.clear();
    let request = json!({
        "type": "open",
        "id": 4,
        "target": {"kind": "prompt", "text": "Native read in flight", "user_activation": true},
    });
    page.its.ask(json!({
        "ask": "page_said",
        "of": "html",
        "attaching_new": true,
        "said": {
            "type": "message",
            "token": page.token,
            "document": page.document,
            "message": request.to_string(),
            "user_activation": true,
        }
    }));
    let native_confirm = page.its.hears("confirm_html_action");
    assert_eq!(
        native_confirm["question"],
        "Replace your draft in New thread?"
    );
    page.its.hears_no_more("open_prompt_from_html");
}

#[test]
fn an_account_prompt_keeps_needs_project_across_recompose_and_carries_captured_source_on_start() {
    let mut page = open_account_page("sentry", &rendered("all"));
    let project = page.its.bench.actor.board.index.threads[&page.its.thread]
        .target
        .project()
        .unwrap();
    let chats = ProjectId::made_at(99);
    let device = DeviceId::made_at(1);
    let profile = ProfileId::made_at(1);
    let mut index = Box::new((*page.its.bench.actor.board.index).clone());
    index.state.devices.insert(
        device,
        meh_link::shared::Device::new(
            "laptop".into(),
            meh_link::pairing::DeviceKind::Computer,
            meh_link::keys::DeviceKey::generate().public(),
        ),
    );
    index.workers.insert(
        device,
        meh_link::api::WorkerInfo {
            online: true,
            projects: meh_link::api::ProjectsThere {
                has: [project, chats].into(),
                ..meh_link::api::ProjectsThere::default()
            },
            agents: meh_link::api::AgentsThere {
                profiles: [profile].into(),
                ..meh_link::api::AgentsThere::default()
            },
            ..meh_link::api::WorkerInfo::default()
        },
    );
    index.state.profiles.insert(
        profile,
        meh_link::shared::Profile {
            name: "Claude".into(),
            harness: meh_proto::profile::Harness::ClaudeCode,
            account: meh_proto::profile::Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            group: None,
        },
    );
    index.state.projects.insert(
        project,
        meh_link::shared::Project {
            name: "api".into(),
            remote: Some("git@x:y.git".into()),
            ..meh_link::shared::Project::default()
        },
    );
    index.state.projects.insert(
        chats,
        meh_link::shared::Project {
            name: "Chats".into(),
            is_for_chats: true,
            ..meh_link::shared::Project::default()
        },
    );
    page.its.bench.actor.told(Told::News(News::All { index }));
    page.its.draws();
    page.its.heard.clear();

    page.request(&json!({
        "type": "open", "id": 1,
        "target": {"kind": "prompt", "text": "Fix crash", "source": "org/api", "user_activation": true},
    }));
    let view = page.its.hears("view");
    assert_eq!(view["new_needs_project"], true);
    let start = page.its.hears("start");
    assert_eq!(start["project"], Value::Null);
    assert_eq!(start["title"]["name"], "Choose a project");
    let opened = page.its.hears("open_prompt_from_html");
    assert_eq!(opened["project"], Value::Null);
    assert_eq!(opened["needs_project"], true);

    page.its.heard.clear();
    page.its.ask(json!({"ask": "compose", "project": project}));
    page.its.draws();
    assert_eq!(page.its.hears("view")["new_needs_project"], true);
    assert_eq!(page.its.hears("start")["project"], Value::Null);

    page.its.heard.clear();
    page.its
        .ask(json!({"id": 9, "ask": "start", "project": project, "text": "Fix crash"}));
    assert_eq!(page.its.hears("reply")["error"], "Choose a project first.");
    assert!(page.its.asked("StartThread").is_empty());

    page.its.heard.clear();
    page.its
        .ask(json!({"ask": "pick", "pick": {"kind": "project", "project": project}}));
    page.its.draws();
    assert_eq!(page.its.hears("view")["new_needs_project"], false);
    assert_eq!(page.its.hears("start")["project"], json!(project));

    let drain_outbox = |page: &mut TestPage| {
        while page.its.bench.actor.board.waiting() > 0 {
            let it = page
                .its
                .bench
                ._runtime
                .block_on(meh_testing::soon(page.its.bench.happened.recv()))
                .expect("outbox settles");
            page.its.bench.actor.happened(it);
            page.its.draws();
        }
    };

    let mut switched = Box::new((*page.its.bench.actor.board.index).clone());
    switched
        .state
        .accounts
        .get_mut(&"sentry".parse().unwrap())
        .unwrap()
        .since_ms = 20;
    page.its
        .bench
        .actor
        .told(Told::News(News::All { index: switched }));
    page.its.draws();

    page.its
        .says
        .will_say_to("StartThread", Ok(json!({"thread": ThreadId::made_at(10)})));
    page.its
        .ask(json!({"id": 10, "ask": "start", "project": project, "text": "Fix crash"}));
    assert_eq!(page.its.hears("reply")["error"], Value::Null);
    drain_outbox(&mut page);
    let sent = page.its.asks("StartThread", 1);
    assert_eq!(
        sent[0]["prompt_source"],
        json!({
            "extension": "sentry",
            "installation": "1-0",
            "account_since_ms": 10,
            "source": "org/api",
        })
    );

    page.request(&json!({
        "type": "open", "id": 2,
        "target": {"kind": "prompt", "text": "Chat crash", "source": "org/api", "user_activation": true},
    }));
    page.its.hears("open_prompt_from_html");
    page.its.heard.clear();
    page.its
        .ask(json!({"id": 110, "ask": "start", "project": chats, "text": "Chat crash"}));
    assert_eq!(page.its.hears("reply")["error"], "Choose a project first.");
    assert!(page.its.asked("StartThread").is_empty());

    page.its
        .ask(json!({"ask": "pick", "pick": {"kind": "project", "project": chats}}));
    page.its.draws();
    page.its.heard.clear();
    page.its
        .says
        .will_say_to("StartThread", Ok(json!({"thread": ThreadId::made_at(11)})));
    page.its
        .ask(json!({"id": 11, "ask": "start", "project": chats, "text": "Chat crash"}));
    assert_eq!(page.its.hears("reply")["error"], Value::Null);
    drain_outbox(&mut page);
    let chat_sent = page.its.asks("StartThread", 1);
    assert_eq!(chat_sent[0]["prompt_source"], Value::Null);

    page.request(&json!({
        "type": "open", "id": 3,
        "target": {"kind": "prompt", "text": "Cleared draft", "source": "org/api", "user_activation": true},
    }));
    page.its.hears("open_prompt_from_html");
    assert!(page.its.bench.actor.board.drafts().needs_project());
    page.its.heard.clear();
    let set = page.its.bench.actor.writing.set();
    page.its
        .ask(json!({"ask": "draft", "key": "new", "text": "", "set": set}));
    page.its.draws();
    assert!(!page.its.bench.actor.board.drafts().needs_project());
    assert_eq!(page.its.hears("view")["new_needs_project"], false);
}

#[test]
fn native_prompt_button_opens_new_thread_and_respects_lock() {
    let mut page = TestPage::open(&rendered("all"));
    let thread = page.its.thread;
    let project = page.its.bench.actor.board.index.threads[&thread]
        .target
        .project()
        .unwrap();
    page.its.heard.clear();

    page.its.ask(json!({
        "ask": "open_prompt",
        "text": "Investigate CALC-4\u{200B}",
        "source": "acme/api",
        "attaching_new": false,
    }));
    let opened = page.its.hears("open_prompt_from_html");
    assert_eq!(opened["project"], json!(project));
    assert_eq!(opened["needs_project"], false);
    assert_eq!(
        page.its.bench.actor.board.drafts().text(&Of::New),
        "Investigate CALC-4"
    );

    page.its.ask(json!({"ask": "choose_lock", "on": true}));
    page.its.ask(json!({"ask": "lock"}));
    page.its.heard.clear();
    page.its.ask(json!({
        "ask": "open_prompt",
        "text": "Blocked while locked",
        "attaching_new": false,
    }));
    page.its.hears_no_more("open_prompt_from_html");
    assert_eq!(
        page.its.bench.actor.board.drafts().text(&Of::New),
        "Investigate CALC-4"
    );
}
