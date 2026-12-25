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
        self.receive(json!({"type": "message", "message": request.to_string()}));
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
    page.its.hears_no_more("trouble");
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
    page.its.receives("unload");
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
    page.its.receives("unload");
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
    assert_eq!(page.its.hears("reload_page")["of"], "html");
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
    page.its.receives("unload");
    let said = page.its.hears("look");
    assert_eq!(said["html"], false);
    let trouble = said["trouble"].as_str().expect("why");
    assert!(trouble.contains("went to another address"), "{trouble}");

    page.its.looks(json!({"step": 1, "again": true}));
    page.its.receives("load");
}
