mod html_page;
mod overview;
mod page;

use super::*;
use meh_client::link::stub_gateway::Says;
use meh_link::api::views::{Inside, Looked, Place, Saw};
use meh_proto::ui::{Around, Button, Icon, Row, Search, View};

const LOOK: &str = "LookAtPanel";
const CLICK: &str = "ClickInPanel";
const WAIT: &str = "WaitForViews";
const TOY: &str = "own:toy";

struct Shown {
    bench: Bench,
    says: Arc<Says>,
    done: UnboundedReceiver<Done>,
    thread: ThreadId,
    heard: Vec<Value>,
}

fn place(extension: &str, opens: &[&str]) -> Place {
    Place {
        extension: extension.to_owned(),
        page: None,
        inside: Inside::Thread,
        name: "Toy".to_owned(),
        icon: "box".to_owned(),
        picture: None,
        from: "a".to_owned(),
        opens: opens.iter().map(|&what| what.to_owned()).collect(),
    }
}

fn looked(view: View) -> Looked {
    Looked {
        as_of: json!(view).to_string(),
        is: Saw::View(Box::new(view)),
        around: Around::default(),
        from: "a".to_owned(),
        page: None,
    }
}

fn text(says: &str) -> Looked {
    let text = says.to_owned();
    looked(View::Text { text })
}

fn changes(paths: &[&str]) -> Looked {
    let row = |path: &&str| Row {
        title: (*path).to_owned(),
        counts: Some((1, 1)),
        open: Some(json!({"at": path})),
        ..Row::default()
    };
    looked(View::rows(paths.iter().map(row).collect()))
}

fn shown() -> Shown {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let (done, finished) = unbounded_channel();
    bench.actor.done = done;
    let says = Arc::<Says>::default();
    for name in [LOOK, CLICK, WAIT] {
        says.holds(name);
    }
    let runtime = bench.actor.runtime.clone();
    let within = runtime.enter();
    bench.actor.board.connects(says.link());
    drop(within);
    let mut its = Shown {
        bench,
        says,
        done: finished,
        thread,
        heard: vec![],
    };
    its.has(Some(vec![place(TOY, &[CHANGE])]));
    its.ask(json!({"ask": "in_front"}));
    its
}

impl Shown {
    fn has(&mut self, places: Option<Vec<Place>>) {
        let mut index = Box::new((*self.bench.actor.board.index).clone());
        index.views = places;
        self.bench.actor.told(Told::News(News::All { index }));
        self.draws();
    }

    fn draws(&mut self) {
        self.bench.actor.settle();
        self.bench.actor.flush();
        self.heard.extend(self.bench.heard());
    }

    fn ask(&mut self, ask: Value) {
        self.bench.ask(ask);
        self.draws();
    }

    fn looks(&mut self, more: Value) {
        let mut look = json!({"ask": "look", "thread": self.thread, "panel": TOY});
        let more = more.as_object().expect("more").clone();
        look.as_object_mut().expect("a look").extend(more);
        self.ask(look);
    }

    fn answers(&self, looked: &Looked) {
        self.says.will_say_to(LOOK, Ok(json!(looked)));
    }

    fn until(&mut self, is_it: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let Some(at) = self.heard.iter().position(&is_it) {
                return self.heard.drain(..=at).next_back().expect("it's there");
            }
            let (happened, done) = (&mut self.bench.happened, &mut self.done);
            let large = comes(self.bench.actor.large.as_mut());
            let next = async {
                tokio::select! {
                    it = happened.recv() => (it, None, None),
                    it = done.recv() => (None, it, None),
                    it = large => (None, None, Some(it)),
                }
            };
            let next = self.bench._runtime.block_on(meh_testing::soon(next));
            let (happened, done, came) = next;
            came.into_iter()
                .for_each(|it| self.bench.actor.came_for_the_panel(it));
            happened
                .into_iter()
                .for_each(|it| self.bench.actor.happened(it));
            done.into_iter()
                .for_each(|it| self.bench.actor.finished(it));
            self.draws();
        }
    }

    fn hears(&mut self, kind: &str) -> Value {
        self.until(|said| said["heard"] == kind)
    }

    fn tells(&mut self, kind: &str) -> Value {
        let told = |said: &Value| {
            let js = said["js"].as_str()?;
            let told = js.strip_prefix("meh.hear(")?.strip_suffix(')')?;
            let told: Value = serde_json::from_str(told).ok()?;
            (told["tell"] == kind).then_some(told)
        };
        told(&self.until(|said| told(said).is_some())).expect("it's told")
    }

    fn sees(&mut self, says: &str) -> Value {
        self.until(|said| said["heard"] == "look" && said["view"]["text"] == says)
    }

    fn hears_no_more(&mut self, kind: &str) {
        self.draws();
        let its = self.heard.iter().find(|said| said["heard"] == kind);
        assert_eq!(its, None);
    }

    fn asked(&self, name: &str) -> Vec<Value> {
        let all = self.says.asked_for().into_iter();
        let its = all.filter(|(asked, _)| *asked == name);
        its.map(|(_, body)| body).collect()
    }

    fn clicked(&self) -> Vec<Value> {
        meh_testing::blocks_until(|| self.asked(CLICK), |clicks| !clicks.is_empty())
    }

    fn asks(&mut self, name: &str, count: usize) -> Vec<Value> {
        let mut asked = self.asked(name);
        while asked.len() < count {
            let happens = meh_testing::soon(self.bench.happened.recv());
            let it = self.bench._runtime.block_on(happens).expect("it runs");
            self.bench.actor.happened(it);
            self.draws();
            asked.extend(self.asked(name));
        }
        asked
    }

    fn waits_for_a_wait(&mut self) -> Value {
        self.asks(WAIT, 1).pop().expect("a wait")
    }

    fn click(&mut self) {
        let click = json!({
            "ask": "click", "thread": self.thread, "panel": TOY, "from": "a", "action": "\"go\"",
        });
        self.ask(click);
    }
}

#[test]
fn whats_on_the_screen_is_renewed_and_nothing_else_is_waited_for() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("One"));
    let said = its.sees("One");
    assert_eq!(
        (&said["title"], &said["from"]),
        (&json!("Toy"), &json!("a"))
    );
    let waited = its.waits_for_a_wait();
    assert_eq!(waited["views"].as_array().expect("views").len(), 1);
    assert_eq!(waited["views"][0]["panel"], TOY);

    its.says.will_say_to(WAIT, Ok(json!([0])));
    its.answers(&text("Two"));
    its.sees("Two");

    its.waits_for_a_wait();
    its.looks(json!({"at": "{\"page\":2}"}));
    assert_eq!(
        its.asked(WAIT),
        [] as [Value; 0],
        "the one beneath isn't seen"
    );
    its.answers(&text("Three"));
    let said = its.sees("Three");
    assert_eq!(said["at"], "{\"page\":2}");
    let waited = its.waits_for_a_wait();
    assert_eq!(waited["views"][0]["at"], json!({"page": 2}));

    for (leaves, returns) in [("in_back", Some("in_front")), ("look_away", None)] {
        its.ask(json!({"ask": leaves}));
        its.has(Some(vec![place(TOY, &[])]));
        assert_eq!(its.asked(WAIT), [] as [Value; 0], "{leaves}");
        if let Some(returns) = returns {
            its.ask(json!({"ask": returns}));
            its.answers(&text("Four"));
            its.sees("Four");
            its.waits_for_a_wait();
        }
    }
}

#[test]
fn whats_unfolded_is_asked_for_with_its_page() {
    let mut its = shown();
    let (one, other) = ("{\"at\":\"a.rs\"}", "{\"at\":\"b.rs\"}");
    its.answers(&changes(&["a.rs", "b.rs"]));
    its.looks(json!({}));
    let said = its.until(|said| !said["view"].is_null() && said["heard"] == "look");
    let rows = &said["view"]["children"][0];
    assert_eq!(
        (&rows["view"], &rows["rows"][0]["open"]),
        (&json!("unfolds"), &json!(one))
    );
    assert_eq!(said["sum"], json!({"says": "2 files", "counts": [2, 2]}));
    its.asks(LOOK, 1);

    its.looks(json!({"unfolded": [one, other]}));
    let asked: BTreeSet<_> = its
        .asks(LOOK, 2)
        .iter()
        .map(|it| it["at"].to_string())
        .collect();
    let both = [one, other].map(str::to_owned);
    assert!(asked.is_superset(&BTreeSet::from(both)), "{asked:?}");
}

fn searched(typed: &str, found: &[&str]) -> Looked {
    let row = |path: &&str| Row {
        title: (*path).to_owned(),
        icon: Some(Icon::File),
        counts: Some((1, 1)),
        open: Some(json!({"file": path})),
        ..Row::default()
    };
    let around = Around {
        search: Some(Search {
            label: "Find a file".to_owned(),
            typed: typed.to_owned(),
            open: Some(json!({"file": "src"})),
        }),
        ..Around::default()
    };
    Looked {
        around,
        ..looked(View::rows(found.iter().map(row).collect()))
    }
}

#[test]
fn what_you_type_is_found_in_its_page_and_what_was_there_stays_until_then() {
    let mut its = shown();
    let at = "{\"file\":\"src\"}";
    let shows = |said: &Value, typed: &str| said["search"]["typed"] == typed;
    its.answers(&searched("", &["src/b.rs"]));
    its.looks(json!({"at": at}));
    let said = its.until(|said| shows(said, "") && !said["view"].is_null());
    assert_eq!(said["search"]["label"], "Find a file");
    let changed = "a folder where all has changed isn't what changed";
    assert_eq!(said["view"]["view"], "rows", "{changed}");
    assert_eq!((&said["first"], &said["sum"]), (&Value::Null, &Value::Null));

    its.asked(LOOK);
    its.looks(json!({"at": at, "typed": "a"}));
    its.looks(json!({"at": at, "typed": " ab "}));
    its.hears_no_more("look");
    let asked = its.asks(LOOK, 1);
    let words = json!({"file": "src", "typed": "ab"});
    assert_eq!(asked.last().expect("a look")["at"], words);
    its.answers(&searched("ab", &["c/ab.rs", "ab/c.rs"]));
    let said = its.until(|said| shows(said, " ab "));
    assert_eq!((&said["at"], &said["trouble"]), (&json!(at), &Value::Null));
    assert_eq!(said["first"], "{\"file\":\"c/ab.rs\"}");
    assert_eq!(said["view"]["rows"][1]["title"], "ab/c.rs");

    its.looks(json!({"at": at, "typed": ""}));
    let said = its.until(|said| shows(said, ""));
    assert_eq!(said["view"]["rows"][0]["title"], "src/b.rs");
}

#[test]
fn a_file_fills_the_page_without_a_search() {
    let mut its = shown();
    let code = View::Code {
        path: "a.rs".to_owned(),
        text: "fn a() {}".to_owned(),
        line: None,
        saves: false,
    };
    its.answers(&Looked {
        is: Saw::View(Box::new(code)),
        ..searched("", &[])
    });
    its.looks(json!({"at": "{\"file\":\"a.rs\"}"}));
    let said = its.until(|said| said["view"]["view"] == "code");
    assert_eq!(said["search"], Value::Null);
}

#[test]
fn a_change_that_has_no_place_in_the_list_is_a_page_of_its_own() {
    let asked = "{\"change\":\"a.rs\"}";
    for (start, goes_on_to) in [
        (text("A summary"), json!(asked)),
        (changes(&["b.rs"]), Value::Null),
        (looked(View::nothing("No changes yet")), Value::Null),
    ] {
        let mut its = shown();
        its.answers(&start);
        its.looks(json!({"asked": asked}));
        let said = its.until(|said| !said["view"].is_null() && said["heard"] == "look");
        assert_eq!(said["goes_on_to"], goes_on_to, "{said}");
    }
}

#[test]
fn away_from_the_gateway_a_phone_shows_what_it_kept_and_says_what_it_cant() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("Kept"));
    its.sees("Kept");
    its.ask(json!({"ask": "look_away"}));
    its.bench
        .actor
        .told(Told::Offline("nobody answers".to_owned()));
    its.heard.clear();

    its.looks(json!({}));
    assert_eq!(its.hears("look")["view"]["text"], "Kept");
    its.looks(json!({"at": "{\"page\":2}"}));
    let said = its.hears("look");
    assert_eq!(
        said["trouble"],
        "Can't reach atlas. They'll show once it's back."
    );
    assert_eq!(said["view"], Value::Null);
}

#[test]
fn what_an_extension_couldnt_do_is_said_and_can_be_tried_again() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&Looked {
        is: Saw::Failed("studio is away".to_owned()),
        ..text("")
    });
    let is_failed = |said: &Value| said["heard"] == "look" && !said["trouble"].is_null();
    assert_eq!(its.until(is_failed)["trouble"], "Studio is away.");
    its.answers(&text("Back"));
    its.looks(json!({"again": true}));
    assert_eq!(its.sees("Back")["trouble"], Value::Null);
}

#[test]
fn an_extension_that_changed_or_went_leaves_nothing_on_the_screen() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("Old"));
    its.sees("Old");

    let newer = Place {
        from: "b".to_owned(),
        ..place(TOY, &[])
    };
    its.has(Some(vec![newer]));
    let thread = its.thread;
    let old = |is_gone: bool| json!({"heard": "looks_are_old", "thread": thread, "panel": TOY, "is_gone": is_gone});
    assert_eq!(its.hears("looks_are_old"), old(false));
    let said = its.hears("look");
    assert_eq!(
        said["view"],
        Value::Null,
        "nothing of the older one: {said}"
    );
    its.answers(&Looked {
        from: "b".to_owned(),
        ..text("New")
    });
    its.sees("New");

    its.has(Some(vec![]));
    assert_eq!(its.hears("looks_are_old"), old(true));
    its.hears_no_more("look");
    its.has(Some(vec![]));
    its.hears_no_more("looks_are_old");
}

#[test]
fn an_older_gateway_is_said_to_need_an_update() {
    let mut its = shown();
    its.heard.clear();
    its.has(None);
    let why = sentence(&needs_a_newer_mehd("atlas"));
    its.looks(json!({}));
    assert_eq!(its.hears("look")["trouble"], json!(why));
    let thread = its.thread;
    let link = json!({"call": "openPanel", "name": "changes", "detail": "a.rs"});
    says(&mut its.bench, thread, link);
    its.draws();
    let says = |said: &Value| {
        let last = said["toasts"].as_array().and_then(|all| all.last())?;
        let what = last["what"].as_str()?;
        Some(match last["more"].as_str() {
            Some(more) => format!("{what}: {more}"),
            None => what.to_owned(),
        })
    };
    assert_eq!(
        says(&its.hears("toasts")).as_deref(),
        Some(why.trim_end_matches('.'))
    );
}

#[test]
fn a_link_opens_the_panel_that_says_it_opens_that() {
    let mut its = shown();
    its.has(Some(vec![place("own:other", &[]), place(TOY, &[CHANGE])]));
    let thread = its.thread;
    let changes = |path: &str| json!({"call": "openPanel", "name": "changes", "detail": path});
    for (path, asked) in [("", Value::Null), ("a.rs", json!("{\"change\":\"a.rs\"}"))] {
        says(&mut its.bench, thread, changes(path));
        its.draws();
        let opens = json!({
            "heard": "open_panel", "thread": thread, "panel": TOY, "at": null, "asked": asked,
        });
        assert_eq!(its.hears("open_panel"), opens);
    }
    let opened = Opened::Text {
        path: "a.rs".to_owned(),
        line: Some(4),
    };
    its.bench.actor.finished(Done::Opened(
        its.bench.actor.operation_generation,
        thread,
        Ok(opened.clone()),
    ));
    its.draws();
    assert_eq!(its.hears("toasts")["toasts"][0]["what"], ON_YOUR_COMPUTER);
    its.has(Some(vec![place("own:other", &[FILE])]));
    its.bench.actor.finished(Done::Opened(
        its.bench.actor.operation_generation,
        thread,
        Ok(opened),
    ));
    its.draws();
    let said = its.hears("open_panel");
    assert_eq!(said["panel"], "own:other");
    assert_eq!(said["at"], "{\"file\":\"a.rs\",\"line\":4}");
}

#[test]
fn a_click_whose_answer_was_lost_goes_again_and_a_second_tap_doesnt() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("Before"));
    its.sees("Before");
    its.click();
    let is_busy = |on: bool| move |said: &Value| said["heard"] == "clicking" && said["on"] == on;
    its.until(is_busy(true));
    its.click();
    let first = its.clicked();
    assert_eq!(first.len(), 1, "the second tap does nothing");
    assert_eq!(first[0]["action"], "go");
    assert_eq!(first[0]["from"], "a");

    its.says.will_say_to(CLICK, Err(ClientError::Lost));
    let now = text("After");
    let done = json!({"did": "done", "now": now});
    its.says.will_say_to(CLICK, Ok(done));
    its.until(is_busy(false));
    its.sees("After");
    let again = its.asked(CLICK);
    assert_eq!(again, first, "it's the same click");
    its.hears_no_more("toasts");
}

#[test]
fn each_outcome_of_a_click_is_told() {
    let other = ThreadId::made_at(9);
    let didnt = "Couldn't do that: ";
    let changed = format!("{didnt}It changed meanwhile. Look at it again.");
    let refused = format!("{didnt}No pull request.");
    let unsure = "That may have worked: meh tried to do that, but it took too long.";
    for (did, kind, says) in [
        (json!({"did": "done", "thread": other}), "go", json!(other)),
        (
            json!({"did": "done", "but": "one stayed"}),
            "toasts",
            json!("Not all of that worked: One stayed."),
        ),
        (
            json!({"did": "refused", "why": "no pull request"}),
            "toasts",
            json!(refused),
        ),
        (json!({"did": "changed"}), "toasts", json!(changed)),
        (
            json!({"did": "may_have_worked", "why": "it took too long"}),
            "toasts",
            json!(unsure),
        ),
    ] {
        let mut its = shown();
        its.looks(json!({}));
        its.answers(&text("Before"));
        its.sees("Before");
        its.says.will_say_to(CLICK, Ok(did));
        its.click();
        let said = its.hears(kind);
        let told = if kind == "go" {
            said["thread"].clone()
        } else {
            let last = &said["toasts"][0];
            let what = last["what"].as_str().expect("what");
            match last["more"].as_str() {
                Some(more) => json!(format!("{what}: {more}")),
                None => json!(what),
            }
        };
        assert_eq!(told, says);
        its.answers(&text("After"));
        its.sees("After");
    }
}

#[test]
fn a_click_that_did_nothing_changes_nothing_on_the_screen() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("Before"));
    its.sees("Before");
    let now = text("Before");
    let nothing = json!({"did": "done", "nothing": true, "now": now});
    its.says.will_say_to(CLICK, Ok(nothing));
    its.click();
    its.until(|said| said["heard"] == "clicking" && said["on"] == false);
    for kind in ["look", "looks_are_old", "go", "toasts"] {
        its.hears_no_more(kind);
    }
}

#[test]
fn a_thread_that_was_started_opens_only_for_who_still_waits_for_it() {
    let mut its = shown();
    let other = its.bench.thread(None);
    let done = json!({"did": "done", "thread": ThreadId::made_at(9)});
    let done = serde_json::from_value::<Clicked>(done).expect("an answer");
    let elsewhere = Done::Clicked(other, Some(Ok(Arc::new(done))));
    its.bench.actor.finished(elsewhere);
    its.hears_no_more("go");
}

#[test]
fn what_a_button_asks_for_goes_with_it() {
    let mut its = shown();
    let button = Button::new("Rename", json!({"does": "rename", "about": 7}));
    let buttons = vec![button];
    its.looks(json!({}));
    its.answers(&looked(View::Buttons { buttons }));
    let said = its.until(|said| said["view"]["view"] == "buttons");
    let action = said["view"]["buttons"][0]["action"].clone();
    let click = |typed: &str| {
        json!({
            "ask": "click", "thread": said["thread"], "panel": TOY, "from": said["from"],
            "action": action, "typed": typed,
        })
    };
    its.ask(click(" "));
    assert_eq!(its.hears("reply")["error"], "Type 1 to 80 characters");
    its.ask(click(" New name "));
    its.until(|said| said["heard"] == "clicking" && said["on"] == true);
    let about = json!({"text": "New name", "about": 7});
    assert_eq!(
        its.clicked()[0]["action"],
        json!({"does": "rename", "about": about})
    );
}

#[test]
fn a_click_goes_with_what_was_seen_also_once_the_panel_is_renewed() {
    let mut its = shown();
    let thread = its.thread;
    let shows = |from: &str, does: &str| {
        let buttons = vec![Button::new("Do it", json!(does))];
        Looked {
            from: from.to_owned(),
            ..looked(View::Buttons { buttons })
        }
    };
    let does = |action: &str| {
        let action = json!(action).to_string();
        move |said: &Value| said["view"]["buttons"][0]["action"] == action
    };
    its.looks(json!({}));
    its.answers(&shows("a", "archive"));
    let seen = its.until(does("archive"));
    let click = json!({
        "ask": "click", "thread": thread, "panel": TOY, "at": seen["at"], "from": seen["from"],
        "action": seen["view"]["buttons"][0]["action"],
    });

    let newer = Place {
        from: "b".to_owned(),
        ..place(TOY, &[])
    };
    its.answers(&shows("b", "delete"));
    its.has(Some(vec![newer]));
    its.until(does("delete"));
    its.ask(click);
    let sent = &its.clicked()[0];
    assert_eq!(
        (&sent["from"], &sent["action"]),
        (&json!("a"), &json!("archive"))
    );
}

#[test]
fn a_picture_that_failed_is_loaded_again_when_asked_and_once_the_gateway_is_back() {
    let mut its = shown();
    let thread = its.thread;
    let places = Some(vec![place(TOY, &[CHANGE])]);
    let children = ["a.png", "b.png"].map(|path| View::File {
        path: path.to_owned(),
    });
    let both = looked(View::Column {
        children: children.into(),
    });
    let marks = |said: &Value| [0, 1].map(|at| said["view"]["children"][at]["mark"].clone());
    let is_shown = |said: &Value| said["view"]["view"] == "column";
    its.looks(json!({}));
    its.answers(&both);
    let first = marks(&its.until(is_shown));
    its.has(places.clone());
    its.hears_no_more("look");

    its.bench
        .actor
        .finished(Done::PictureFailed(thread, "a.png".to_owned()));
    its.answers(&both);
    its.looks(json!({"again": true}));
    let second = marks(&its.until(|said| is_shown(said) && marks(said) != first));
    assert_ne!(second[0], first[0]);
    assert_eq!(second[1], first[1], "the one that came stays");

    its.bench
        .actor
        .finished(Done::PictureFailed(thread, "a.png".to_owned()));
    its.has(places);
    let third = marks(&its.until(|said| is_shown(said) && marks(said) != second));
    assert_ne!(third[0], second[0]);
    assert_eq!(third[1], first[1]);
}

#[test]
fn a_phone_that_leaves_its_gateway_leaves_no_panel_behind() {
    let mut its = shown();
    its.looks(json!({}));
    its.answers(&text("Theirs"));
    its.sees("Theirs");
    its.bench.actor.forget_gateway();
    its.draws();
    its.heard.clear();
    its.has(Some(vec![place(TOY, &[])]));
    its.hears_no_more("look");
}
