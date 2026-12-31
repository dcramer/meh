use super::*;
use meh_link::api::{There, threads::ThingPage};
use meh_proto::{
    content::{Data, Looks},
    event::{Archived, ContextUsed, Event, EventKind},
    shown_item::ShownItem,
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
        card: None,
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
        resource: None,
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
    let items: Vec<_> = events.iter().rev().flat_map(ShownItem::all_in).collect();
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

    fn is_told(&mut self, change: impl FnOnce(&mut There)) {
        let index = &self.bench.actor.board.index;
        let listed = index.threads[&self.thread].clone();
        let mut there = listed.there.clone();
        change(&mut there);
        let listed = Box::new(listed.with(there, false));
        let thread = self.thread;
        let news = News::Thread { thread, listed };
        self.bench.actor.told(Told::News(news));
        self.draws();
    }

    fn device_is(&mut self, online: bool) {
        let thread = self.thread;
        self.bench.actor.board.index.beneath(|index| {
            let worker = index.threads[&thread].worker;
            index.workers.entry(worker).or_default().online = online;
        });
        self.bench.actor.dirty = true;
        self.draws();
    }

    fn shows(&mut self, events: &[Event]) {
        let newest = page_of(events).items;
        self.is_told(|there| there.newest = newest);
    }

    fn on_screen(&mut self, all: &[OnScreen]) {
        self.is_told(|there| there.screens = all.iter().map(OnScreen::which).collect());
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
        self.shows(std::slice::from_ref(&event));
        let thread = self.thread;
        let index = &self.bench.actor.board.index;
        let mut summary = index.threads[&thread].summary.clone();
        summary.last_shown = Some(event.seq);
        let mut copy = meh_client::thread_cache::Copy::starting(summary);
        copy.events.push(event);
        self.bench.actor.page.close();
        self.bench.actor.copies.open(thread).1.closes(Some(copy));
        let actor = &mut self.bench.actor;
        actor.page.open(&actor.board, thread, None);
    }
}

#[test]
fn the_panels_are_there_at_once_and_say_more_later() {
    let mut its = listing();
    its.has(Some(vec![place(TOY, &[CHANGE])]));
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
    its.list_with(|said| said["panels"] == json!([]));
    its.ask(json!({"ask": "list_away"}));
    its.has(Some(vec![place(TOY, &[])]));
    its.hears_no_more("overview");
}

#[test]
fn how_much_context_is_used_comes_first_once_its_known() {
    let mut its = listing();
    its.lists(json!({}));
    assert_eq!(its.hears("overview")["context"], Value::Null);
    let index = &its.bench.actor.board.index;
    let mut listed = index.threads[&its.thread].clone();
    listed.summary.context = Some(ContextUsed {
        tokens: 500_000,
        window: Some(1_000_000),
        model: None,
    });
    let thread = its.thread;
    let listed = Box::new(listed);
    its.bench
        .actor
        .told(Told::News(News::Thread { thread, listed }));
    its.draws();
    let said = its.list_with(|said| !said["context"].is_null());
    let context = json!({"says": "500k of 1M", "share": 0.5, "is_high": true});
    assert_eq!(said["context"], context);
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
fn nothing_is_listed_until_both_are_known_or_one_failed() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    let said = its.list_with(|said| said["is_loading"] == true);
    assert_eq!((&said["things"], &said["says"]), (&json!([]), &Value::Null));
    its.hears_no_more("overview");
    its.on_screen(&[]);
    let said = its.list_with(|said| said["things"] != json!([]));
    assert_eq!(
        (names(&said["things"]), &said["is_loading"]),
        (vec!["2"], &json!(false))
    );
}

#[test]
fn whats_live_shows_although_the_rest_failed_and_the_other_way_round() {
    let mut its = listing();
    its.lists(json!({}));
    its.on_screen(&[screen("Sign in")]);
    its.says
        .will_say_to(THINGS, Err(ClientError::GaveUp("the disk is full".into())));
    let said = its.list_with(|said| !said["says"].is_null());
    assert_eq!(names(&said["live"]), ["Sign in"]);
    assert_eq!(
        (&said["says"], &said["is_loading"]),
        (&json!("The disk is full."), &json!(false))
    );

    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    let error = ClientError::GaveUp("the disk is full".into());
    its.bench.actor.screens.failed(&error);
    its.bench.actor.dirty = true;
    let said = its.list_with(|said| said["things"] != json!([]));
    assert_eq!(
        (names(&said["things"]), &said["says"]),
        (vec!["2"], &json!("The disk is full."))
    );
}

#[test]
fn the_panels_are_asked_once_the_gateway_says_there_are_some() {
    let mut its = listing();
    its.has(None);
    its.lists(json!({}));
    assert_eq!(its.asked(PANELS), [] as [Value; 0]);
    its.has(Some(vec![place(TOY, &[CHANGE])]));
    assert_eq!(its.asks(PANELS, 1).len(), 1);
}

#[test]
fn a_thread_that_went_empties_no_list() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[drawn_at(2)]);
    its.on_screen(&[]);
    its.list_with(|said| said["things"] != json!([]));
    its.heard.clear();
    let thread = its.thread;
    let gone = News::ThreadGone { thread };
    its.bench.actor.told(Told::News(gone));
    its.hears_no_more("overview");
}

#[test]
fn a_thread_thats_starting_isnt_said_to_have_nothing() {
    let mut its = listing();
    let mut index = Box::new((*its.bench.actor.board.index).clone());
    let listed = index.threads.get_mut(&its.thread);
    listed.expect("it's listed").summary.seq = 0;
    its.bench.actor.told(Told::News(News::All { index }));
    its.lists(json!({}));
    let said = its.list_with(|said| said["is_loading"] == true);
    assert_eq!((&said["things"], &said["says"]), (&json!([]), &Value::Null));
    assert_eq!(its.asked(THINGS), [] as [Value; 0]);
}

#[test]
fn how_old_things_are_moves_on_while_the_list_is_open() {
    let mut its = listing();
    let tells_the_time = |its: &mut Shown| {
        its.bench.actor.dirty = false;
        its.bench.actor.a_minute_passes();
        its.bench.actor.dirty
    };
    assert!(!tells_the_time(&mut its));
    its.lists(json!({}));
    assert!(tells_the_time(&mut its));
}

#[test]
fn whats_live_is_asked_for_only_while_its_seen() {
    let mut its = listing();
    let follows = |its: &Shown| its.bench.actor.screens.of() == Some(its.thread);
    its.lists(json!({}));
    assert!(follows(&its));
    its.ask(json!({"ask": "list_away"}));
    assert!(!follows(&its), "the list closed");

    let watch = json!({
        "ask": "watch", "watching": 7, "thread": its.thread,
        "screen": {"by": "browser", "id": "Sign in"}, "takes_video": false,
    });
    its.ask(watch.clone());
    assert!(follows(&its));
    its.on_screen(&[screen("Sign in")]);
    its.news(false);
    its.ask(json!({"ask": "in_back"}));
    assert!(!follows(&its));
    its.ask(json!({"ask": "in_front"}));
    its.ask(watch);
    assert!(follows(&its), "it's still on the screen");
    its.ask(json!({"ask": "unwatch", "watching": 7}));
    assert!(!follows(&its));
}

#[test]
fn a_drawing_behind_many_local_pages_is_still_found() {
    for list in [json!({}), json!({"words": ""})] {
        let mut its = listing();
        let mut events = vec![drawn_at(2)];
        let local = |seq| link_at(seq, &format!("http://localhost:{}/", 5000 + seq));
        events.extend((3..=40).map(local));
        let page = page_of(&events);
        its.lists(list.clone());
        its.on_screen(&[]);
        for (from, to) in [(0, 20), (0, 20), (20, 39)] {
            let some = ThingPage {
                items: page.items[from..to].to_vec(),
                next: (to < 39).then(|| page.items[to - 1].at),
                ..page.clone()
            };
            its.says.will_say_to(THINGS, Ok(json!(some)));
        }
        let rows =
            |said: &Value| [&said["things"], &said["rows"]].map(|its| its[0]["name"].clone());
        let said = its.until(|said| {
            let kind = said["heard"].as_str().unwrap_or_default();
            assert_ne!(said["says"], "Nothing to look at yet.", "{said}");
            ["overview", "things"].contains(&kind) && rows(said).contains(&json!("2"))
        });
        assert_eq!(said["all"], Value::Null);
    }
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
    its.on_screen(&[screen("Sign in"), screen("Docs")]);
    let has_more = |said: &Value| said["heard"] == "things" && !said["at_least"].is_null();
    let said = its.until(has_more);
    assert_eq!(said["search"], "Search 39");
    assert_eq!(names(&said["rows"])[..3], ["Sign in", "Docs", "40"]);
    assert_eq!(
        (&said["at_least"], &said["asks_from"]),
        (&json!(31), &json!(12))
    );

    assert_eq!(its.asked(THINGS).len(), 1);
    its.lists(json!({"words": "", "at_least": said["at_least"]}));
    its.says.will_say_to(THINGS, Ok(json!(first)));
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
fn what_you_open_from_the_conversation_is_a_page_of_the_panel_and_no_news() {
    let mut its = listing();
    its.is_shown_in_the_conversation(drawn_at(2));
    its.news(true);
    let thread = its.thread;
    let open = json!({"call": "openPanel", "name": "attachment", "detail": "2/0"});
    says(&mut its.bench, thread, open);
    its.draws();
    let opened = json!({
        "heard": "open_panel", "thread": thread, "thing": "2.0", "title": "2", "about": "Drawing",
    });
    assert_eq!(its.hears("open_panel"), opened);
    its.opens_thing("2.0");
    its.news(false);

    let mut its = listing();
    its.is_shown_in_the_conversation(link_at(2, "https://acme.dev"));
    its.news(true);
    let thread = its.thread;
    let link = json!({"call": "openLink", "url": "https://acme.dev/"});
    says(&mut its.bench, thread, link);
    its.draws();
    assert_eq!(its.hears("open_link")["url"], "https://acme.dev/");
    its.news(false);

    let subthread = ThreadId::made_at(42);
    let delivery = json!({
        "call": "openSubthreadThing",
        "subthread": subthread,
        "at": {"seq": 9, "index": 0},
        "title": "Critic report",
        "kind": "text",
    });
    says(&mut its.bench, thread, delivery);
    its.draws();
    assert_eq!(
        its.hears("open_panel"),
        json!({
            "heard": "open_panel",
            "thread": subthread,
            "thing": "9.0",
            "title": "Critic report",
            "about": "Text",
        })
    );
}

#[test]
fn a_screen_is_no_news_while_you_look_at_it() {
    let mut its = listing();
    let watch = json!({
        "ask": "watch", "watching": 7, "thread": its.thread,
        "screen": {"by": "browser", "id": "Sign in"}, "takes_video": false,
    });
    its.ask(watch.clone());
    its.on_screen(&[screen("Sign in")]);
    let new = |its: &Shown| {
        let listed = &its.bench.actor.board.index.threads[&its.thread];
        let new = listed.whats_new.as_ref().expect("it's told");
        let all = new.screens().iter().map(|its| its.id.clone());
        all.collect::<Vec<_>>()
    };
    assert_eq!(new(&its), [""; 0], "it came while you looked");
    its.ask(json!({"ask": "in_back"}));
    its.on_screen(&[]);
    its.on_screen(&[screen("Sign in"), screen("Docs")]);
    assert_eq!(new(&its), ["Sign in", "Docs"]);
    its.ask(json!({"ask": "in_front"}));
    its.ask(watch);
    assert_eq!(new(&its), ["Docs"]);
}

#[test]
fn the_dot_is_there_before_the_panel_loads_and_not_for_what_a_phone_cant_open() {
    let mut its = listing();
    its.news(false);
    its.shows(&[link_at(2, "http://localhost:5173/")]);
    let index = &its.bench.actor.board.index;
    let mut listed = Box::new(index.threads[&its.thread].clone());
    let kind = EventKind::Trying {
        folder: Some("own".to_owned()),
        agreed: None,
    };
    listed.happens(vec![kind], 1);
    assert!(listed.new_trial().is_some());
    let thread = its.thread;
    let news = News::Thread { thread, listed };
    its.bench.actor.told(Told::News(news));
    its.hears_no_more("something_new");
    its.shows(&[drawn_at(3)]);
    its.news(true);
    for name in [PANELS, THINGS, SCREENS, EVENTS] {
        assert_eq!(its.asked(name), [] as [Value; 0], "{name}");
    }

    for (url, is_local) in [
        ("https://localhost:5173/", true),
        ("http://LOCALHOST:5173/", true),
        ("HTTP://localhost", true),
        ("https://127.0.0.1/", true),
        ("http://0.0.0.0:80/", true),
        ("https://[::1]:8443/a", true),
        ("https://localhost.evil.dev/", false),
        ("https://acme.dev/?to=localhost", false),
        ("localhost", false),
    ] {
        let page = &page_of(&[link_at(1, url)]).items[0];
        assert_eq!(is_only_for_a_computer(page), is_local, "{url}");
    }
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
    let token = its.tells("start")["token"].clone();
    its.until(is_drawn);

    let address = |its: &mut Shown| {
        let of = json!({"is": "card", "at": {"seq": 7, "index": 0}});
        let said = json!({"call": "frame", "id": 1, "of": of, "token": token});
        its.ask(json!({"ask": "page_said", "of": "7.0", "said": said}));
        let address = its.tells("frame")["address"].clone();
        let path = address
            .as_str()
            .and_then(|it| it.strip_prefix("meh-app://frame"));
        path.expect("an address").to_owned()
    };
    let frame = |path: &str, of: &str| json!({"ask": "frame", "path": path, "of": of});
    let path = address(&mut its);
    its.ask(frame(&path, "8.0"));
    assert_eq!(its.hears("reply")["error"], ISNT_THERE);
    its.ask(frame(&path, "7.0"));
    let page = its.hears("reply")["ok"].clone();
    assert!(!page["policy"].as_str().expect("a policy").is_empty());
    let html = STANDARD.decode(page["bytes"].as_str().expect("a page"));
    let html = String::from_utf8(html.unwrap()).unwrap();
    assert!(html.ends_with("<p>7</p>"), "{html}");
    let path = address(&mut its);
    its.ask(json!({"ask": "close_thing"}));
    its.heard.clear();
    its.ask(frame(&path, "7.0"));
    assert_eq!(its.hears("reply")["error"], ISNT_THERE);
}

#[test]
fn a_page_thats_ready_at_once_knows_where_it_is_before_it_draws() {
    let mut its = listing();
    its.is_shown_in_the_conversation(drawn_at(8));
    its.heard.clear();
    let opens = json!({"ask": "open_thing", "thread": its.thread, "thing": "8.0"});
    its.bench.ask(opens);
    let ready = json!({"ask": "page_said", "of": "8.0", "said": {"call": "ready"}});
    its.bench.ask(ready);
    let heard = its.bench.heard();
    let tells = |tell: &str| {
        let tell = format!("\"tell\":\"{tell}\"");
        let is_it = |said: &Value| said["js"].as_str().is_some_and(|js| js.contains(&tell));
        heard.iter().position(is_it).expect("it's told")
    };
    assert!(tells("start") < tells("only"), "it knows where it is first");
}

#[test]
fn a_page_of_its_own_that_keeps_crashing_says_so() {
    let mut its = listing();
    its.is_shown_in_the_conversation(drawn_at(8));
    its.opens_thing("8.0");
    let ready = json!({"ask": "page_said", "of": "8.0", "said": {"call": "ready"}});
    for _ in 0..2 {
        its.ask(ready.clone());
        its.ask(json!({"ask": "page_crashed", "of": "8.0"}));
        let again = its.hears("reload_page");
        assert_eq!(again["of"], "8.0");
    }
    its.ask(ready);
    its.ask(json!({"ask": "page_crashed", "of": "8.0"}));
    let said = its.until(|said| said["heard"] == "thing" && !said["trouble"].is_null());
    assert_eq!(said["trouble"], "It keeps crashing.");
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
    let is_early = |said: &Value| !said["says"].is_null();
    let said = its.list_with(|said| said["is_loading"] == false);
    assert!(!is_early(&said), "the panels may say something yet");
    its.says
        .will_say_to(PANELS, Ok(json!({"tabs": [], "as_of": "1"})));
    let said = its.list_with(is_early);
    assert_eq!(said["says"], "Nothing to look at yet.");

    its.has(None);
    let why = sentence(&needs_a_newer_mehd("atlas"));
    let said = its.list_with(|said| said["says"] == json!(why));
    assert_eq!(said["panels"], json!([]));
}

#[test]
fn overview_and_all_subthreads_list_direct_children_and_search() {
    let mut its = listing();
    let parent = its.thread;
    let ask = its.bench.thread(None);
    let work = its.bench.thread(None);
    let done = its.bench.thread(None);
    its.bench.actor.board.index.beneath(|index| {
        let project = index.threads[&parent].target.project().unwrap();
        for (id, title) in [
            (ask, "Check offsets"),
            (work, "Parse units"),
            (done, "Old review"),
        ] {
            let listed = index.threads.get_mut(&id).unwrap();
            listed.target = project.into();
            listed.changes(|s| {
                s.parent = Some(parent);
                s.title = title.to_owned();
                s.last_active_ms = 1_000;
            });
        }
        index.threads.get_mut(&ask).unwrap().changes(|s| {
            s.question = Some(meh_proto::id::QuestionId::made_at(1));
            s.said = Some("Should -0 C print as 0 C?".to_owned());
        });
        index
            .threads
            .get_mut(&work)
            .unwrap()
            .changes(|s| s.patch("running", true));
    });
    its.lists(json!({}));
    its.has_things(&[]);
    its.on_screen(&[]);
    let said = its.list_with(|said| !said["subthreads"].is_null());
    assert_eq!(said["subthreads"]["total"], 3);
    assert_eq!(said["subthreads"]["all"], Value::Null, "all are in view");
    assert_eq!(said["subthreads"]["rows"].as_array().map(Vec::len), Some(3));
    assert_eq!(said["subthreads"]["rows"][0]["title"], "Check offsets");
    assert_eq!(
        said["subthreads"]["rows"][0]["asks"],
        "Should -0 C print as 0 C?"
    );
    assert_eq!(said["subthreads"]["rows"][1]["title"], "Parse units");
    assert_eq!(said["subthreads"]["rows"][2]["title"], "Old review");

    its.heard.clear();
    its.lists(json!({"words": "", "subthreads": true}));
    let all = its.until(|said| said["heard"] == "subthreads");
    assert_eq!(all["search"], "Search 3 subthreads");
    assert_eq!(all["groups"].as_array().map(Vec::len), Some(3));
    assert_eq!(all["groups"][0]["name"], "Needs you");
    assert_eq!(all["groups"][1]["name"], "Working");
    assert_eq!(all["groups"][2]["name"], "Done");

    its.heard.clear();
    its.lists(json!({"words": "review", "subthreads": true}));
    let found = its.until(|said| said["heard"] == "subthreads" && said["words"] == "review");
    assert_eq!(found["groups"].as_array().map(Vec::len), Some(1));
    assert_eq!(found["groups"][0]["rows"][0]["title"], "Old review");

    its.bench
        .actor
        .told(Told::Offline("nobody answers".to_owned()));
    its.heard.clear();
    its.lists(json!({"words": "", "subthreads": true}));
    let offline = its.until(|said| said["heard"] == "subthreads");
    assert_eq!(offline["groups"][1]["rows"][0]["working"], false);
}

#[test]
fn a_failed_subthread_shows_beside_newer_finished_ones_and_archived_ones_alone_dont() {
    let mut its = listing();
    let parent = its.thread;
    let failed = its.bench.thread(None);
    let done: Vec<_> = (0..6).map(|_| its.bench.thread(None)).collect();
    let children: Vec<_> = std::iter::once(failed).chain(done).collect();
    its.bench.actor.board.index.beneath(|index| {
        for (at, id) in (1..).zip(&children) {
            let listed = index.threads.get_mut(id).unwrap();
            listed.changes(|s| {
                s.parent = Some(parent);
                s.title = format!("Child {at}");
                s.last_active_ms = at * 1_000;
            });
        }
        index
            .threads
            .get_mut(&failed)
            .unwrap()
            .changes(|s| s.patch("failed", true));
    });
    its.lists(json!({}));
    its.on_screen(&[]);
    let said = its.list_with(|said| !said["subthreads"].is_null());
    let rows = said["subthreads"]["rows"].as_array().expect("rows");
    assert_eq!(rows[0]["title"], "Child 1");
    assert_eq!(rows[0]["state"], "failed");
    assert_eq!(rows[1]["title"], "Child 7", "then what finished last");
    assert!(rows.len() < 7);
    assert_eq!(said["subthreads"]["all"], "All 7");

    its.bench.actor.board.index.beneath(|index| {
        for id in &children {
            let listed = index.threads.get_mut(id).unwrap();
            listed.changes(|s| s.archived = Some(Archived::ByHand));
        }
    });
    its.bench.actor.dirty = true;
    its.draws();
    its.list_with(|said| said["subthreads"].is_null());
}

#[test]
fn what_cant_be_reached_isnt_live() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[]);
    its.on_screen(&[screen("Sign in")]);
    let when = |now: &'static str| move |said: &Value| said["live"][0]["when"] == now;
    its.list_with(when("Live"));
    its.device_is(false);
    its.list_with(when("Offline"));
    its.device_is(true);
    its.list_with(when("Live"));
    its.bench
        .actor
        .told(Told::Offline("nobody answers".to_owned()));
    its.draws();
    its.list_with(when("Offline"));
}

#[test]
fn a_linked_file_opens_and_a_link_that_names_none_is_left_out() {
    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[
        link_at(2, "file:///srv/site/report.md"),
        link_at(3, "file:///srv/site/after.png"),
        link_at(4, "file://"),
    ]);
    its.on_screen(&[]);
    let said = its.list_with(|said| said["things"] != json!([]));
    assert_eq!(names(&said["things"]), ["after.png", "report.md"]);
    let path = "/srv/site/report.md";
    assert_eq!(said["things"][1]["opens"], json!({"file": path}));

    let picture = "/srv/site/after.png";
    its.ask(json!({"ask": "open_file", "thread": its.thread, "path": picture}));
    let opened = its.hears("open_panel");
    assert_eq!(opened["thing"], format!("file:{picture}"));
}

#[test]
fn a_list_with_anything_in_it_isnt_called_empty() {
    let has_nothing = |its: &mut Shown| {
        its.lists(json!({}));
        its.has_things(&[]);
        its.on_screen(&[]);
        its.says
            .will_say_to(PANELS, Ok(json!({"tabs": [], "as_of": "1"})));
    };
    let is_empty = |said: &Value| said["says"] == "Nothing to look at yet.";
    let mut its = listing();
    has_nothing(&mut its);
    its.list_with(is_empty);
    let thread = its.thread;
    its.bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).unwrap();
        listed.changes(|s| s.patch("running", true));
    });
    its.bench.actor.dirty = true;
    its.draws();
    its.list_with(|said| !is_empty(said));

    let mut its = listing();
    let used = ContextUsed {
        tokens: 500_000,
        window: Some(1_000_000),
        model: None,
    };
    let thread = its.thread;
    its.bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).unwrap();
        listed.changes(|s| s.context = Some(used));
    });
    has_nothing(&mut its);
    let said = its.list_with(|said| said["panels"] == json!([]) && said["is_loading"] == false);
    assert!(!said["context"].is_null() && !is_empty(&said), "{said}");

    let mut its = listing();
    its.lists(json!({}));
    its.has_things(&[]);
    its.on_screen(&[]);
    let tab = json!({"id": TOY, "name": "Toy"});
    its.says
        .will_say_to(PANELS, Ok(json!({"tabs": [tab], "as_of": "1"})));
    its.waits_for_a_wait();
    its.draws();
    assert!(!its.heard.iter().any(is_empty), "a tool is there");
}

#[test]
fn all_subthreads_follow_no_screens() {
    let mut its = listing();
    its.lists(json!({}));
    assert_eq!(its.bench.actor.screens.of(), Some(its.thread));
    its.lists(json!({"words": "", "subthreads": true}));
    assert_eq!(its.bench.actor.screens.of(), None);
    its.lists(json!({}));
    assert_eq!(its.bench.actor.screens.of(), Some(its.thread));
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
fn a_phone_that_leaves_its_gateway_leaves_no_list_and_nothing_open() {
    let mut its = listing();
    its.lists(json!({}));
    its.opens_thing("7.0");
    its.bench.actor.forget_gateway();
    its.draws();
    its.heard.clear();
    its.has(Some(vec![place(TOY, &[])]));
    its.hears_no_more("overview");
    assert!(its.bench.actor.large.is_none());
}

#[test]
fn a_gateway_that_shut_this_phone_out_hides_views_until_back() {
    for shuts_out in [Told::Refused("it was removed".to_owned()), Told::Suspended] {
        let mut its = listing();
        its.is_shown_in_the_conversation(drawn_at(2));
        its.news(true);
        its.bench.actor.told(shuts_out);
        its.heard.clear();
        its.draws();
        let on = |said: &Value| said["heard"] == "something_new" && said["on"] == true;
        assert!(!its.heard.iter().any(on), "{:?}", its.heard);
        assert!(!its.heard.iter().any(|said| said["heard"] == "view"));
    }
}
