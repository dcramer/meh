use super::*;
use meh_link::api::threads::ThingPage;
use meh_proto::{
    content::{Data, Looks},
    event::Event,
    thing::Thing,
    ui::Glance,
};

const PANELS: &str = "GetPanels";
const THINGS: &str = "ListThings";
const SCREENS: &str = "ListScreens";
const EVENTS: &str = "ListEvents";

fn listing() -> Shown {
    let its = shown();
    for name in [PANELS, THINGS, SCREENS, EVENTS] {
        its.says.holds(name);
    }
    its
}

fn drawn_at(seq: u64) -> Event {
    let block = Block::Resource {
        uri: format!("meh://shown/{seq}"),
        mime: "text/html".to_owned(),
        data: Data::Text(format!("<p>{seq}</p>")),
        looks: Looks::default(),
    };
    event(seq, block)
}

fn link_at(seq: u64, url: &str) -> Event {
    let uri = url.to_owned();
    let block = Block::ResourceLink {
        uri,
        name: String::new(),
        mime: None,
        bytes: None,
    };
    event(seq, block)
}

fn event(seq: u64, block: Block) -> Event {
    let kind = json!({"kind": "shown", "content": [block], "by": "show"});
    let mut event = json!({"seq": seq, "at_ms": 1});
    let its = event.as_object_mut().expect("an event");
    its.extend(kind.as_object().expect("a kind").clone());
    serde_json::from_value(event).expect("an event")
}

fn page_of(events: &[Event]) -> ThingPage {
    let items: Vec<_> = events.iter().rev().flat_map(Thing::all_in).collect();
    ThingPage {
        total: items.len(),
        items,
        next: None,
    }
}

fn screen(title: &str) -> OnScreen {
    OnScreen {
        by: "browser".to_owned(),
        id: title.to_owned(),
        title: title.to_owned(),
        about: "localhost:5173".to_owned(),
        ..OnScreen::default()
    }
}

fn names(rows: &Value) -> Vec<&str> {
    let rows = rows.as_array().expect("rows").iter();
    rows.map(|row| row["name"].as_str().expect("a name"))
        .collect()
}

impl Shown {
    fn lists(&mut self, more: Value) {
        let mut list = json!({"ask": "list", "thread": self.thread});
        let more = more.as_object().expect("more").clone();
        list.as_object_mut().expect("a list").extend(more);
        self.ask(list);
    }

    fn on_screen(&mut self, all: &[OnScreen]) {
        self.bench.actor.has_open(self.thread, all.to_vec());
        self.draws();
    }

    fn has_things(&self, events: &[Event]) {
        let page = json!(page_of(events));
        self.says.will_say_to(THINGS, Ok(page));
    }

    fn list_with(&mut self, is_it: impl Fn(&Value) -> bool) -> Value {
        self.until(|said| said["heard"] == "overview" && is_it(said))
    }

    fn opens_thing(&mut self, thing: &str) {
        let open = json!({"ask": "open_thing", "thread": self.thread, "thing": thing});
        self.ask(open);
    }

    fn news(&mut self, on: bool) {
        self.until(|said| said["heard"] == "something_new" && said["on"] == on);
    }

    fn is_shown_in_the_conversation(&mut self, event: Event) {
        let thread = self.thread;
        let index = &self.bench.actor.board.index;
        let mut summary = index.threads[&thread].summary.clone();
        summary.last_shown = Some(event.seq);
        let mut copy = meh_client::copies::Copy::starting(summary);
        copy.events.push(event);
        self.bench.actor.page.close();
        self.bench.actor.copies.keep(thread, copy);
        let actor = &mut self.bench.actor;
        actor.page.open(&actor.board, thread, None);
        self.draws();
    }
}

#[test]
fn the_panels_a_phone_can_show_are_there_at_once_and_say_more_later() {
    let mut its = listing();
    let graph = Place {
        name: "Graph".to_owned(),
        draws: vec!["graph".to_owned()],
        ..place("own:graph", &[])
    };
    its.has(Some(vec![place(TOY, &[CHANGE]), graph]));
    for name in [PANELS, THINGS, SCREENS] {
        assert_eq!(its.asked(name), [] as [Value; 0], "{name}, while it's shut");
    }
    its.lists(json!({}));
    let said = its.hears("overview");
    assert_eq!(names(&said["panels"]), ["Toy"]);
    assert_eq!(said["panels"][0]["about"], "");
    assert_eq!((&said["says"], &said["live"]), (&Value::Null, &json!([])));

    let glance = Glance {
        more: "4 files".to_owned(),
        counts: Some((64, 21)),
        ..Glance::default()
    };
    let tab = json!({"id": TOY, "name": "Toy", "glance": glance});
    its.says
        .will_say_to(PANELS, Ok(json!({"tabs": [tab], "as_of": "1"})));
    let said = its.list_with(|said| said["panels"][0]["about"] == "4 files");
    assert_eq!(said["panels"][0]["counts"], json!([64, 21]));
    let waited = its.waits_for_a_wait();
    assert_eq!(waited["views"].as_array().expect("views").len(), 1);

    its.has(Some(vec![]));
    assert_eq!(its.hears("overview")["panels"], json!([]), "it went");
    its.ask(json!({"ask": "list_away"}));
    its.has(Some(vec![place(TOY, &[])]));
    its.hears_no_more("overview");
}

#[test]
fn what_it_showed_waits_for_whats_live_so_nothing_is_pushed_down() {
    let mut its = listing();
    its.lists(json!({}));
    let mut events: Vec<_> = (2..=24).map(drawn_at).collect();
    events.push(link_at(25, "http://localhost:5173/"));
    its.has_things(&events);
    its.on_screen(&[screen("Sign in")]);
    let said = its.list_with(|said| !said["things"].as_array().expect("rows").is_empty());
    assert_eq!(said["from"], "From The agent");
    assert_eq!(names(&said["live"]), ["Sign in"]);
    let live = &said["live"][0];
    assert_eq!(
        (&live["when"], &live["about"], &live["icon"]),
        (
            &json!("Live"),
            &json!("localhost:5173"),
            &json!("app-window")
        )
    );
    assert_eq!(names(&said["things"]), ["24", "23", "22", "21", "20"]);
    assert_eq!(said["things"][0]["opens"], json!({"thing": "24.0"}));
    assert_eq!(said["things"][0]["about"], "Drawing");
    assert_eq!(
        said["all"], "All 23",
        "a page on localhost isn't for a phone"
    );
}

#[test]
fn back_at_the_list_everything_is_there_at_once() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    its.on_screen(&[screen("Sign in")]);
    let had = its.list_with(|said| said["things"] != json!([]));
    its.ask(json!({"ask": "list_away"}));
    its.heard.clear();
    its.lists(json!({}));
    assert_eq!(its.hears("overview"), had);
}

#[test]
fn without_word_of_whats_live_the_list_comes_after_a_moment() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    let said = its.list_with(|said| !said["things"].as_array().expect("rows").is_empty());
    assert_eq!(names(&said["things"]), ["2"]);
}

#[test]
fn everything_it_showed_can_be_searched_and_comes_a_page_at_a_time() {
    let mut its = listing();
    let events: Vec<_> = (2..=40).map(drawn_at).collect();
    let page = page_of(&events);
    let next = Some(page.items[29].at);
    let first = ThingPage {
        items: page.items[..30].to_vec(),
        next,
        ..page.clone()
    };
    its.lists(json!({"words": ""}));
    its.says.will_say_to(THINGS, Ok(json!(first)));
    its.says.will_say_to(THINGS, Ok(json!(first)));
    its.on_screen(&[screen("Sign in"), screen("Docs")]);
    let has_more = |said: &Value| said["heard"] == "things" && !said["at_least"].is_null();
    let said = its.until(has_more);
    assert_eq!(said["search"], "Search 39");
    assert_eq!(names(&said["rows"])[..3], ["Sign in", "Docs", "40"]);
    assert_eq!(
        (&said["at_least"], &said["asks_from"]),
        (&json!(31), &json!(12))
    );

    its.asked(THINGS);
    its.lists(json!({"words": "", "at_least": said["at_least"]}));
    let rest = ThingPage {
        items: page.items[30..].to_vec(),
        ..page
    };
    its.says.will_say_to(THINGS, Ok(json!(rest)));
    let is_whole = |said: &Value| {
        said["heard"] == "things" && said["rows"].as_array().is_some_and(|its| its.len() == 41)
    };
    assert_eq!(its.until(is_whole)["at_least"], Value::Null);
    let asked = its.asked(THINGS);
    assert_eq!(asked.last().expect("one")["before"], json!(next));

    its.lists(json!({"words": " SIGN "}));
    its.has_things(&[]);
    let is_found = |said: &Value| said["heard"] == "things" && said["words"] == "SIGN";
    let said = its.until(|said| is_found(said) && said["rows"] != json!([]));
    assert_eq!(names(&said["rows"]), ["Sign in"]);
    its.lists(json!({"words": "zebra"}));
    its.has_things(&[]);
    let said = its.until(|said| said["heard"] == "things" && !said["says"].is_null());
    assert_eq!(
        (&said["words"], &said["rows"]),
        (&json!("zebra"), &json!([]))
    );
    let says = said["says"].as_str().expect("words");
    assert!(says.starts_with("No matches."), "{says}");
}

#[test]
fn the_list_is_as_it_was_once_the_app_is_back() {
    let mut its = listing();
    its.lists(json!({"words": ""}));
    its.has_things(&[drawn_at(2), drawn_at(3)]);
    its.has_things(&[drawn_at(2), drawn_at(3)]);
    its.on_screen(&[]);
    let is_whole = |said: &Value| said["rows"].as_array().is_some_and(|rows| rows.len() == 2);
    its.until(|said| said["heard"] == "things" && is_whole(said));
    its.heard.clear();
    its.ask(json!({"ask": "in_back"}));
    its.hears_no_more("things");
    its.ask(json!({"ask": "in_front"}));
    let mut told = its.heard.iter().filter(|said| said["heard"] == "things");
    assert!(told.all(is_whole), "{:?}", its.heard);
}

#[test]
fn whats_new_has_a_dot_until_you_open_it_also_from_another_thread() {
    let mut its = listing();
    its.news(false);
    its.is_shown_in_the_conversation(drawn_at(2));
    its.news(true);
    its.on_screen(&[screen("Sign in")]);
    for name in [PANELS, THINGS, SCREENS] {
        assert_eq!(its.asked(name), [] as [Value; 0], "{name}, while it's shut");
    }

    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    its.on_screen(&[screen("Sign in")]);
    let is_new = |said: &Value, kind: &str| said[kind][0]["is_new"] == true;
    its.list_with(|said| is_new(said, "live") && is_new(said, "things"));
    its.opens_thing("2.0");
    its.list_with(|said| is_new(said, "live") && !is_new(said, "things"));

    let (thread, other) = (its.thread, its.bench.thread(None));
    its.ask(json!({"ask": "list_away"}));
    its.ask(json!({"ask": "open", "thread": other}));
    its.news(false);
    its.ask(json!({"ask": "open", "thread": thread}));
    its.news(true);
    its.on_screen(&[]);
    its.news(false);
}

#[test]
fn a_new_thing_that_only_the_whole_list_has_puts_the_dot_there() {
    let mut its = listing();
    its.is_shown_in_the_conversation(drawn_at(2));
    its.lists(json!({}));
    let events: Vec<_> = (2..=12).map(drawn_at).collect();
    its.has_things(&events);
    its.on_screen(&[]);
    let said = its.list_with(|said| !said["all"].is_null());
    assert_eq!(said["all_has_news"], true);
}

#[test]
fn a_drawing_thats_not_in_the_loaded_conversation_opens_as_a_page_of_its_own() {
    let mut its = listing();
    let whole = json!({"items": [drawn_at(7)], "next": null});
    its.says.will_say_to(EVENTS, Ok(whole));
    its.opens_thing("7.0");
    let ready = json!({"ask": "page_said", "of": "7.0", "said": {"call": "ready"}});
    its.ask(ready);
    let is_drawn = |said: &Value| {
        let js = said["js"].as_str().unwrap_or_default();
        said["of"] == "7.0" && js.contains("\"tell\":\"only\"")
    };
    let said = its.until(|said| said["heard"] == "thing" && said["saves"] == true);
    assert_eq!(
        (&said["thing"], &said["trouble"]),
        (&json!("7.0"), &Value::Null)
    );
    let asked = &its.asked(EVENTS)[0];
    assert_eq!(
        (&asked["after"], &asked["whole"]),
        (&json!(6), &json!(true))
    );
    its.ask(json!({"ask": "page_said", "of": "7.0", "said": {"call": "ready"}}));
    its.until(is_drawn);

    let thread = its.thread;
    let frame = |of: Value| json!({"ask": "frame", "path": format!("{thread}/7/0"), "of": of});
    its.ask(frame(json!("7.0")));
    let page = its.hears("reply")["ok"].clone();
    assert!(!page["policy"].as_str().expect("a policy").is_empty());
    its.ask(frame(json!("8.0")));
    assert_eq!(its.hears("reply")["error"], ISNT_THERE);
    its.ask(json!({"ask": "close_thing"}));
    its.heard.clear();
    its.ask(frame(json!("7.0")));
    assert_eq!(its.hears("reply")["error"], ISNT_THERE);
}

#[test]
fn a_thing_that_went_or_cant_be_brought_says_so() {
    for (answer, says) in [
        (
            Ok(json!({"items": [], "next": null})),
            "It isn't there anymore.",
        ),
        (Err(ClientError::Lost), ""),
    ] {
        let mut its = listing();
        its.says.will_say_to(EVENTS, answer);
        its.opens_thing("7.0");
        let said = its.until(|said| said["heard"] == "thing" && !said["trouble"].is_null());
        let trouble = said["trouble"].as_str().expect("words");
        assert!(trouble.contains(says) && !trouble.is_empty(), "{trouble}");
        assert_eq!(said["saves"], false);
    }
}

#[test]
fn an_empty_thread_and_an_older_gateway_say_so() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[]);
    its.on_screen(&[]);
    let said = its.list_with(|said| !said["says"].is_null());
    assert_eq!(said["says"], "Nothing to look at yet.");

    its.has(None);
    let why = sentence(&needs_a_newer_mehd("atlas"));
    let said = its.list_with(|said| said["says"] == json!(why));
    assert_eq!(said["panels"], json!([]));
}

#[test]
fn away_from_the_gateway_the_list_shows_what_it_kept() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    its.on_screen(&[]);
    let has_some = |said: &Value| said["things"] != json!([]);
    its.list_with(has_some);
    its.ask(json!({"ask": "list_away"}));
    its.bench
        .actor
        .told(Told::Offline("nobody answers".to_owned()));
    its.heard.clear();
    its.lists(json!({}));
    let said = its.list_with(has_some);
    assert_eq!(names(&said["panels"]), ["Toy"]);

    its.lists(json!({"words": "login"}));
    let why = |said: &Value| said["heard"] == "things" && !said["says"].is_null();
    assert_eq!(
        its.until(why)["says"],
        "Can't reach atlas. They'll show once it's back."
    );
}

#[test]
fn a_gateway_that_removed_this_phone_leaves_no_list_and_nothing_open() {
    let mut its = listing();
    its.lists(json!({}));
    its.opens_thing("7.0");
    its.bench
        .actor
        .told(Told::Refused("it was removed".to_owned()));
    its.draws();
    its.heard.clear();
    its.has(Some(vec![place(TOY, &[])]));
    its.hears_no_more("overview");
    assert!(its.bench.actor.large.is_none());
}
