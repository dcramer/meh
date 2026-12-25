use super::*;
use crate::look::Theme as Choice;
use std::{cell::RefCell, sync::OnceLock};

const BEFORE: &str = "<style></style><script>guards()</script>";

#[derive(Default)]
struct Seen(RefCell<Vec<Value>>);

impl View for Seen {
    fn run(&self, script: &str) {
        let its = script.strip_prefix("meh.hear(").unwrap();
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

fn page(extension: &str, on: On) -> Page {
    let files = PageFiles {
        html: "<main></main>".into(),
        code: "draws()".into(),
    };
    Page {
        key: Key {
            gateway: device(1),
            extension: extension.to_owned(),
            from: "one".to_owned(),
            on,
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
    page(extension, On::Thread(thread(1)))
}

struct Room {
    html: Html<Seen>,
    ids: u64,
}

impl Room {
    fn new() -> Self {
        let mut html = Html::new(Seen::default(), "meh-app://frame/".into(), BEFORE);
        html.looks(&Look::of(Choice::System, true));
        html.heard(&json!({"call": "ready"}));
        Self { html, ids: 0 }
    }

    fn with(page: Page) -> Self {
        let mut room = Self::new();
        room.html.shows(page);
        room.begins();
        room
    }

    fn told(&self) -> Vec<Value> {
        self.html.view().0.take()
    }

    fn passed(&self) -> Vec<Value> {
        let passed = self.told().into_iter();
        let passed = passed.filter_map(|its| {
            let said = its["said"].as_str()?;
            serde_json::from_str(said).ok()
        });
        passed.collect()
    }

    fn number(&self) -> u64 {
        self.html.shown.as_ref().unwrap().number
    }

    fn hears(&mut self, mut message: Value) -> Option<Wants> {
        message["token"] = json!(self.html.token);
        self.html.heard(&message)
    }

    fn begins(&mut self) -> Vec<Value> {
        let number = self.number();
        self.told();
        self.hears(json!({"call": "began", "number": number}));
        self.passed()
    }

    fn says(&mut self, says: &Value) -> Option<Wants> {
        let said = says.to_string();
        let number = self.number();
        self.hears(json!({"call": "said", "number": number, "said": said}))
    }

    fn calls(&mut self, mut says: Value) -> Option<Wants> {
        self.ids += 1;
        says["id"] = json!(self.ids);
        self.says(&says)
    }

    fn opens(&mut self, leads: &Value) -> Option<Wants> {
        self.calls(json!({"call": "open", "leads": leads}))
    }

    fn address(&self) -> Option<String> {
        let told = self.told().into_iter().rev();
        let mut at = told.filter_map(|its| Some(its["at"].as_str()?.to_owned()));
        at.next()
    }
}

#[test]
fn a_page_is_loaded_once_and_then_only_gets_what_is_new() {
    let mut room = Room::new();
    room.told();
    room.html.shows(in_a_panel("once"));
    let at = room.address().unwrap();
    let path = at.strip_prefix("meh-app://frame").unwrap();
    let framed = room.html.serves().frame(path);
    assert!(String::from_utf8(framed.html).unwrap().contains("draws()"));
    let again = room.html.serves().frame(path);
    assert_eq!(again.html, LEFT.as_bytes(), "its address works once");
    let told = room.begins();
    assert_eq!(told[0]["tell"], "looks");
    assert_eq!(told[1]["data"], json!({"only": "all"}));

    room.html.shows(in_a_panel("once"));
    assert_eq!(room.told(), Vec::<Value>::new(), "nothing is new");
    room.html.shows(Page {
        at: Some(json!({"step": 2})),
        data: json!({"only": "running"}),
        ..in_a_panel("once")
    });
    let passed = room.passed();
    assert_eq!(passed.len(), 1);
    assert_eq!(passed[0]["at"], json!({"step": 2}));
    assert_eq!(passed[0]["data"], json!({"only": "running"}));
}

#[test]
fn another_place_account_or_file_is_another_page_with_nothing_kept() {
    let first = in_a_panel("kept");
    let with = |change: fn(&mut Key)| {
        let mut page = first.clone();
        change(&mut page.key);
        page
    };
    let others = [
        with(|key| key.gateway = device(2)),
        with(|key| key.extension = "another".to_owned()),
        with(|key| key.from = "two".to_owned()),
        with(|key| key.on = On::Thread(thread(2))),
        with(|key| key.hash = "changed".to_owned()),
    ];
    let mut room = Room::with(first.clone());
    room.says(&json!({"call": "keep", "value": {"zoom": 2}}));
    let kept = |room: &Room| {
        let at = room.address().expect("it's loaded");
        let path = at.strip_prefix("meh-app://frame").unwrap();
        let framed = room.html.serves().frame(path);
        String::from_utf8(framed.html)
            .unwrap()
            .contains("{&quot;zoom&quot;:2}")
    };
    for other in others {
        room.told();
        room.html.shows(other.clone());
        assert!(!kept(&room), "{:?}", other.key);
        room.html.shows(first.clone());
        assert!(kept(&room), "it's there again when it's shown again");
    }
    room.begins();
    room.says(&json!({"call": "keep"}));
    room.html.leaves();
    assert_eq!(room.told(), [json!({"tell": "leaves"})]);
    room.html.shows(first);
    assert!(!kept(&room));
}

#[test]
fn only_the_page_thats_there_is_heard_and_only_with_the_hosts_token() {
    let mut room = Room::with(in_a_panel("heard"));
    let pressed = json!({"call": "pressed"}).to_string();
    let said = json!({"call": "said", "number": room.number(), "said": pressed});
    assert_eq!(room.html.heard(&said), None, "it has no token");
    assert_eq!(room.hears(said.clone()), Some(Wants::Pressed));
    room.html.shows(in_a_panel("another"));
    assert_eq!(room.hears(said), None, "it's from the page before");
    for odd in [
        json!({"call": "app", "id": 1}),
        json!({"call": "openLink", "url": "https://a.dev"}),
        json!({"call": "said", "number": room.number()}),
        json!({"call": "said", "number": room.number(), "said": "{"}),
        json!({"call": "said", "number": room.number(), "said": "a".repeat(100_000)}),
        json!([]),
    ] {
        assert_eq!(room.html.heard(&odd), None);
        if odd.is_object() {
            assert_eq!(room.hears(odd), None);
        }
    }
}

#[test]
fn what_a_page_opens_is_what_a_row_could() {
    let mut room = Room::with(in_a_panel("opens"));
    let its = json!({"to": "thread", "thread": thread(9).to_string()});
    assert_eq!(room.opens(&its), Some(Wants::Thread(thread(9))));
    for link in ["https://acme.dev/1", "mailto:a@acme.dev"] {
        let its = json!({"to": "link", "link": link});
        assert_eq!(room.opens(&its), Some(Wants::Link(link.to_owned())));
    }
    assert_eq!(room.passed().len(), 3, "each is answered");
    for refused in [
        json!({"to": "thread", "thread": "../1"}),
        json!({"to": "link", "link": "javascript:alert(1)"}),
        json!({"to": "link", "link": "file:///etc/passwd"}),
        json!({"to": "link", "link": "meh://page/"}),
        json!({"to": "panel", "panel": "files"}),
    ] {
        assert_eq!(room.opens(&refused), None, "{refused}");
        let passed = room.passed();
        assert_eq!(passed[0]["tell"], "fails", "{refused}");
    }
}

#[test]
fn the_newest_step_wins_and_the_older_one_ends_without_an_error() {
    let mut room = Room::with(in_a_panel("steps"));
    let at = |step: u64| json!({"to": "at", "at": step});
    let first = room.opens(&at(1));
    let one = Wants::Open {
        at: json!(1),
        replace: false,
    };
    assert_eq!(first, Some(one));
    assert_eq!(room.passed(), Vec::<Value>::new());
    room.opens(&at(2));
    assert_eq!(room.passed(), [json!({"tell": "answers", "id": 1})]);
    let drawn = |step: u64| Page {
        at: Some(json!(step)),
        ..in_a_panel("steps")
    };
    room.html.shows(drawn(2));
    let passed = room.passed();
    assert_eq!(passed[0]["tell"], "draws");
    assert_eq!(passed[1], json!({"tell": "answers", "id": 2}));
    assert_eq!(room.opens(&at(2)), None, "it's there already");
    assert_eq!(room.passed(), [json!({"tell": "answers", "id": 3})]);
    room.opens(&at(3));
    assert!(room.html.couldnt_open(Some(&json!(3)), "It answered 503"));
    assert!(!room.html.couldnt_open(Some(&json!(3)), "It answered 503"));
    let failed = json!({"tell": "fails", "id": 4, "why": "It answered 503"});
    assert_eq!(room.passed(), [failed]);
}

#[test]
fn an_action_answers_with_what_the_gateway_said_of_it() {
    let mut room = Room::with(in_a_panel("acts"));
    let mut acts = |confirm: &str| {
        let says =
            json!({"call": "act", "does": "asks", "about": {"text": "a"}, "confirm": confirm});
        match room.calls(says).unwrap() {
            Wants::Act {
                call,
                action,
                confirm,
                ..
            } => (call, action, confirm),
            other => panic!("{other:?}"),
        }
    };
    let (first, action, confirm) = acts("Ask?");
    assert_eq!(action, json!({"does": "asks", "about": {"text": "a"}}));
    assert_eq!(confirm.as_deref(), Some("Ask?"));
    let (second, _, confirm) = acts(" ");
    assert_eq!(confirm, None);
    let why = "No".to_owned();
    let told = |did: Did| {
        let told = OnceLock::new();
        told.set(did).unwrap();
        Arc::new(told)
    };
    assert!(room.html.did(first, &told(Did::Refused { why }), None));
    room.html.wasnt_confirmed(second);
    let passed = room.passed();
    let refused = json!({"did": "refused", "why": "No"});
    assert_eq!(
        passed[0],
        json!({"tell": "answers", "id": 1, "result": refused})
    );
    assert_eq!(passed[1]["tell"], "fails");
    assert!(
        !room.html.did(first, &told(Did::DONE), None),
        "it's answered"
    );
}

#[test]
fn an_answer_for_a_page_thats_gone_is_nobodys() {
    let mut room = Room::with(in_a_panel("gone"));
    let Some(Wants::Act { call, .. }) = room.calls(json!({"call": "act", "does": "asks"})) else {
        panic!("it acts");
    };
    room.html.leaves();
    assert!(!room.html.did(call, &Told::default(), None));
    room.html.shows(in_a_panel("gone"));
    room.begins();
    assert!(!room.html.answers(call, Ok(json!(1))));
    assert_eq!(room.passed(), Vec::<Value>::new());
}

#[test]
fn only_a_panel_has_actions_and_only_a_thread_it_was_given_has_details() {
    let its = |at: u64| json!({"call": "details", "thread": thread(at).to_string()});
    let mut room = Room::with(in_a_panel("details"));
    let Some(Wants::Details { asks, .. }) = room.calls(its(1)) else {
        panic!("it was given that one");
    };
    assert_eq!((asks.thread, &*asks.from), (thread(1), "one"));
    assert_eq!(room.calls(its(2)), None);
    assert_eq!(room.passed()[0]["why"], NOT_OURS);
    let project = page("details", On::Project(ProjectId::made_at(1)));
    let account = page("details", On::Account);
    for (page, has_threads) in [(project, true), (account, false)] {
        room.html.shows(page);
        room.begins();
        assert_eq!(room.calls(json!({"call": "act", "does": "asks"})), None);
        assert_eq!(room.passed()[0]["why"], NO_ACTIONS);
        assert_eq!(room.calls(its(1)).is_some(), has_threads);
    }
}

#[test]
fn it_waits_for_only_so_much_at_once() {
    let mut room = Room::with(in_a_panel("many"));
    let details = json!({"call": "details", "thread": thread(1).to_string()});
    let all = (0..=MOST_CALLS).filter_map(|_| room.calls(details.clone()));
    assert_eq!(all.count(), MOST_CALLS);
    assert_eq!(room.passed()[0]["why"], TOO_MANY);
}

#[test]
fn a_page_that_leaves_comes_back_once() {
    let mut room = Room::with(in_a_panel("leaves"));
    let left = |room: &mut Room| {
        let number = room.number();
        room.hears(json!({"call": "left", "number": number}));
        room.told()
    };
    assert_eq!(left(&mut room)[0]["tell"], "shows");
    assert_eq!(left(&mut room), [json!({"tell": "leaves"})]);
}

#[test]
fn other_colours_dont_load_it_again() {
    let mut room = Room::with(in_a_panel("looks"));
    room.html.looks(&Look::of(Choice::System, false));
    let told = room.told();
    assert_eq!(told[0]["tell"], "looks");
    assert_eq!(told.len(), 2, "the host and the page: {told:?}");
}
