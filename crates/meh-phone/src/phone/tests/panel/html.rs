use super::*;
use meh_link::api::views::{InHtml, PageFiles};

const DETAILS: &str = "LookAtThread";

fn drawn(only: &str) -> Looked {
    let files = PageFiles {
        html: "<main></main>".into(),
        code: "draws()".into(),
    };
    let words = "Update meh to see this.".to_owned();
    let page = InHtml {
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
    let mut its = drawn("all");
    let items: Vec<_> = threads.iter().map(|its| json!({"thread": its})).collect();
    if let Some(page) = &mut its.page {
        page.threads = Some(json!({"items": items, "omitted": 0}));
    }
    its
}

struct InPage {
    its: Shown,
    token: String,
    number: Value,
}

impl InPage {
    fn shows(looked: &Looked) -> Self {
        let mut its = shown();
        its.says.holds(DETAILS);
        its.looks(json!({"step": 1}));
        its.answers(looked);
        let said = its.until(|said| said["heard"] == "look" && said["html"] == true);
        assert_eq!(said["view"], Value::Null, "nothing beside the page");
        assert_eq!(said["title"], "Toy");
        its.ask(json!({"ask": "page_said", "of": "html", "said": {"call": "ready"}}));
        let token = its.tells("start")["token"].as_str().expect("one").into();
        let number = its.tells("shows")["number"].clone();
        let mut page = Self { its, token, number };
        page.says(json!({"call": "began"}));
        page
    }

    fn says(&mut self, mut said: Value) {
        said["token"] = json!(self.token);
        said["number"] = self.number.clone();
        self.its
            .ask(json!({"ask": "page_said", "of": "html", "said": said}));
    }

    fn calls(&mut self, call: &Value) {
        self.says(json!({"call": "said", "said": call.to_string()}));
    }

    fn hears(&mut self, kind: &str) -> Value {
        loop {
            let passed = self.its.tells("passes");
            let said = passed["said"].as_str().expect("words");
            let said: Value = serde_json::from_str(said).expect("a message");
            if said["tell"] == kind {
                return said;
            }
        }
    }

    fn passes_nothing_more(&mut self) {
        self.its.draws();
        let passed = self.its.heard.iter().find(|said| {
            let js = said["js"].as_str().unwrap_or_default();
            js.contains("\"passes\"") || js.contains("\"shows\"")
        });
        assert_eq!(passed, None);
    }

    fn looks(&mut self, step: u32, at: &str) {
        self.its.looks(json!({"step": step, "at": at}));
    }
}

#[test]
fn a_page_that_opens_a_step_stays_until_that_is_there_and_isnt_loaded_again() {
    let mut page = InPage::shows(&drawn("all"));
    assert_eq!(page.hears("draws")["data"], json!({"only": "all"}));

    let at = json!({"only": "working"});
    page.calls(&json!({"call": "open", "id": 1, "leads": {"to": "at", "at": at, "replace": true}}));
    page.its.hears_no_more("opens_in_html");
    page.its.hears_no_more("look");
    page.its.answers(&drawn("working"));
    let opens = page.its.hears("opens_in_html");
    assert_eq!(
        (&opens["step"], &opens["replace"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(opens["at"], at.to_string());
    page.passes_nothing_more();

    page.looks(2, &at.to_string());
    assert_eq!(page.its.hears("look")["html"], true, "without a wait");
    let draws = page.hears("draws");
    assert_eq!((&draws["at"], &draws["data"]), (&at, &at));
    assert_eq!(page.hears("answers")["id"], 1);

    page.looks(1, "");
    let back = page.hears("draws");
    assert_eq!(back["at"], Value::Null);
    assert_eq!(back["data"], json!({"only": "all"}), "back where it was");
    page.passes_nothing_more();
}

#[test]
fn a_step_that_fails_is_only_told_to_the_page() {
    let mut page = InPage::shows(&drawn("all"));
    page.hears("draws");
    page.calls(
        &json!({"call": "open", "id": 4, "leads": {"to": "at", "at": "nowhere", "replace": false}}),
    );
    let failed = Looked {
        is: Saw::Failed("there's no such step".to_owned()),
        ..text("")
    };
    page.its.answers(&failed);
    let fails = page.hears("fails");
    assert_eq!(fails["id"], 4);
    assert_eq!(fails["why"], "There's no such step.");
    page.its.hears_no_more("opens_in_html");
    page.its.hears_no_more("look");
}

#[test]
fn an_action_that_asks_first_goes_only_once_its_confirmed() {
    let mut page = InPage::shows(&drawn("all"));
    let act =
        |id: u64| json!({"call": "act", "id": id, "does": "asks", "about": 7, "confirm": "Sure?"});
    page.calls(&act(1));
    let asks = page.its.hears("html_asks");
    assert_eq!(
        (&asks["words"], &asks["button"]),
        (&json!("Sure?"), &json!("Continue"))
    );
    page.its
        .ask(json!({"ask": "confirm_in_html", "number": asks["number"], "yes": false}));
    assert_eq!(page.hears("fails")["id"], 1);
    assert_eq!(page.its.asked(CLICK), Vec::<Value>::new());

    page.calls(&act(2));
    let number = page.its.hears("html_asks")["number"].clone();
    let done = json!({"did": "done", "nothing": true, "now": null});
    page.its.says.will_say_to(CLICK, Ok(done));
    let yes = json!({"ask": "confirm_in_html", "number": number, "yes": true});
    page.its.ask(yes.clone());
    let answers = page.hears("answers");
    assert_eq!(
        (&answers["id"], &answers["result"]["did"]),
        (&json!(2), &json!("done"))
    );
    page.its.ask(yes);
    let clicked = page.its.clicked();
    assert_eq!(clicked.len(), 1, "one yes is one click");
    assert_eq!(clicked[0]["action"], json!({"does": "asks", "about": 7}));
    page.its.hears_no_more("trouble");
}

#[test]
fn a_page_leads_to_a_thread_and_gets_details_only_of_its_own() {
    let (own, other) = (ThreadId::made_at(3), ThreadId::made_at(4));
    let mut page = InPage::shows(&with_threads(&[own]));
    page.calls(&json!({"call": "open", "id": 1, "leads": {"to": "thread", "thread": own}}));
    assert_eq!(page.its.hears("goes_from_html")["thread"], json!(own));

    page.calls(&json!({"call": "details", "id": 2, "thread": other}));
    assert_eq!(page.hears("fails")["id"], 2);
    page.its.says.will_say_to(DETAILS, Ok(json!({"parts": []})));
    page.calls(&json!({"call": "details", "id": 3, "thread": own}));
    let details = loop {
        let answers = page.hears("answers");
        if answers["id"] == 3 {
            break answers;
        }
    };
    assert_eq!(details["result"], json!({"parts": []}));
    let asked = page.its.asked(DETAILS);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["thread"], json!(own));
}

#[test]
fn a_page_goes_with_its_question_as_soon_as_its_extension_does() {
    let mut page = InPage::shows(&drawn("all"));
    page.calls(&json!({"call": "act", "id": 1, "does": "asks", "confirm": "Sure?"}));
    let number = page.its.hears("html_asks")["number"].clone();
    page.its.has(Some(vec![]));
    page.its.tells("leaves");
    page.its
        .until(|said| said["heard"] == "html_asks" && said["words"].is_null());
    page.its
        .ask(json!({"ask": "confirm_in_html", "number": number, "yes": true}));
    assert_eq!(page.its.asked(CLICK), Vec::<Value>::new());
}

#[test]
fn a_page_leaves_once_its_closed_but_not_while_the_app_is_in_the_back() {
    let mut page = InPage::shows(&drawn("all"));
    page.hears("draws");
    for ask in ["in_back", "in_front"] {
        page.its.ask(json!({"ask": ask}));
    }
    page.its.answers(&drawn("all"));
    page.passes_nothing_more();
    page.its.ask(json!({"ask": "look_away"}));
    page.its.tells("leaves");
}
