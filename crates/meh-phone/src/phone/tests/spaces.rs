use super::*;
use meh_client::{files::LARGEST_WORDS, link::stub_gateway::Says};
use meh_link::{
    api::{
        ErrorCode, Index,
        spaces::{SpaceEntry, SpaceFiles, SpaceIconOverride},
    },
    client::ClientError,
    shared::ProjectIconOverride,
};

const BRIEF: &str = "space/brief";
const MEMORY: &str = "space/memory";
const FILES: &str = "space/files";
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nhi";

struct Visit {
    bench: Bench,
    done: UnboundedReceiver<Done>,
    mock: Mock,
    index: Index,
    heard: Vec<Value>,
}

fn visit() -> Visit {
    let mut bench = bench();
    let mock = Mock::new(Scenario::Spaces, Pacing::Instant);
    let link = mock.link(bench.actor.runtime.clone());
    let index = bench.actor.runtime.block_on(link.index());
    let index = index.expect("an index");
    bench.actor.news = Some(link.follow());
    bench.actor.board.connects(link);
    let (done, finished) = unbounded_channel();
    bench.actor.done = done;
    let mut its = Visit {
        bench,
        done: finished,
        mock,
        index: index.clone(),
        heard: vec![],
    };
    its.told(index);
    its.bench.is_ready();
    its.ask(json!({"ask": "in_front"}));
    its
}

impl Visit {
    fn told(&mut self, index: Index) {
        let index = Box::new(index);
        self.bench.actor.told(Told::News(News::All { index }));
        self.draws();
    }

    fn marks_spaces_deleting(&mut self, deleting: bool) {
        let mut index = (*self.bench.actor.board.index).clone();
        for space in index.spaces.values_mut() {
            space.deleting = deleting;
        }
        self.told(index);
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

    fn until(&mut self, is_it: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let Some(at) = self.heard.iter().position(&is_it) {
                return self.heard.drain(..=at).next_back().expect("it's there");
            }
            let actor = &mut self.bench.actor;
            let (happened, done) = (&mut self.bench.happened, &mut self.done);
            let (news, large) = (actor.news.as_mut(), comes(actor.large.as_mut()));
            let next = async {
                tokio::select! {
                    it = happened.recv() => (it, None, None, None),
                    it = done.recv() => (None, it, None, None),
                    it = super::super::next(news) => (None, None, it, None),
                    it = large => (None, None, None, Some(it)),
                }
            };
            let next = self.bench._runtime.block_on(meh_testing::soon(next));
            let (happened, done, told, large) = next;
            let actor = &mut self.bench.actor;
            happened.into_iter().for_each(|it| actor.happened(it));
            done.into_iter().for_each(|it| actor.finished(it));
            told.into_iter().for_each(|it| actor.told(it));
            large
                .into_iter()
                .for_each(|it| actor.came_for_the_panel(it));
            self.draws();
        }
    }

    fn view(&mut self) -> Value {
        self.bench.actor.dirty = true;
        self.draws();
        let views = self.heard.iter().rev();
        let mut views = views.filter(|said| said["heard"] == "view");
        views.next().expect("a view").clone()
    }

    fn space(&self, name: &str) -> ThreadId {
        let mut all = self.index.spaces.values();
        all.find(|its| its.name == name).expect("a space").thread_id
    }

    fn row(&mut self, name: &str) -> Value {
        let view = self.view();
        let of_spaces = &view["sections"][0];
        assert_eq!(of_spaces["group"], "spaces");
        let mut rows = of_spaces["rows"].as_array().expect("rows").iter();
        let row = rows.find(|row| row["title"] == name);
        row.expect("a row").clone()
    }

    fn opens(&mut self, name: &str) -> ThreadId {
        let thread = self.space(name);
        self.ask(json!({"ask": "open", "thread": thread}));
        thread
    }

    fn overview(&mut self, name: &str) -> Value {
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "list", "thread": thread}));
        let said =
            self.until(|said| said["heard"] == "overview" && said["thread"] == json!(thread));
        self.ask(json!({"ask": "list_away"}));
        said
    }

    fn looks(&mut self, name: &str, panel: &str, at: Option<&str>) -> Value {
        let at = at.map_or_else(String::new, |path| json!(path).to_string());
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "look", "thread": thread, "panel": panel, "at": at}));
        self.until(|said| {
            let is_it = said["heard"] == "look" && said["panel"] == panel && said["at"] == at;
            let is_now = said["waits"] == false && !said["view"].is_null();
            is_it && (is_now || !said["trouble"].is_null())
        })
    }

    fn files_are(
        &mut self,
        answers: impl Fn(&str) -> Result<SpaceFiles, ClientError> + Send + 'static,
    ) {
        let says = Says::with(move |name, body| match name {
            "GetSpaceFiles" => {
                answers(body["path"].as_str().unwrap_or_default()).map(|it| json!(it))
            }
            _ => Ok(Value::Null),
        });
        let runtime = self.bench.actor.runtime.clone();
        let within = runtime.enter();
        self.bench.actor.news = None;
        self.bench.actor.board.connects(says.link());
        drop(within);
        self.told(self.index.clone());
    }

    fn found(&mut self, typed: &str) -> Vec<Value> {
        self.heard.clear();
        self.ask(json!({"ask": "jump", "typed": typed}));
        let said = self.until(|said| said["heard"] == "found");
        let groups = said["groups"].as_array().expect("groups").iter();
        let rows = groups.flat_map(|group| group["found"].as_array().expect("rows"));
        rows.cloned().collect()
    }
}

fn names(all: &Value) -> Vec<&str> {
    let all = all.as_array().expect("rows").iter();
    all.map(|it| it["name"].as_str().expect("a name")).collect()
}

#[test]
fn deleting_spaces_hide_everything_of_a_space() {
    let mut its = visit();
    let (home, launch) = (its.space("Home"), its.space("Launch"));
    let view = its.view();
    assert_eq!(view["sections"][0]["group"], "spaces");
    assert!(!view["threads"][home.to_string()].is_null());
    let is_home = |row: &Value| row["title"] == "Home";
    assert!(its.found("home").iter().any(is_home));

    its.opens("Home");
    its.heard.clear();
    its.marks_spaces_deleting(true);
    let left = json!({"heard": "left", "project": null});
    assert!(its.heard.contains(&left), "an open Space closes");
    assert_eq!(its.bench.actor.page.thread(), None);

    let view = its.view();
    let sections = view["sections"].as_array().expect("sections");
    assert!(sections.iter().all(|section| section["group"] != "spaces"));
    let rows = sections
        .iter()
        .flat_map(|its| its["rows"].as_array().expect("rows"));
    assert!(
        rows.clone()
            .all(|row| row["project_icon"]["kind"] != "space")
    );
    let threads = view["threads"].as_object().expect("threads");
    for thread in its.index.spaces.values().map(|its| its.thread_id) {
        assert!(!threads.contains_key(&thread.to_string()));
    }
    assert!(threads.values().all(|thread| thread["space"].is_null()));
    assert!(
        threads
            .values()
            .all(|thread| thread["parent"] != json!(launch))
    );
    assert!(!its.found("home").iter().any(is_home));

    its.marks_spaces_deleting(false);
    assert_eq!(its.view()["sections"][0]["group"], "spaces");
}

#[test]
fn a_space_you_left_open_isnt_opened_again_while_theyre_hidden() {
    let mut its = visit();
    let home = its.opens("Home");
    its.ask(json!({"ask": "in_back"}));
    assert_eq!(its.view()["last"]["thread"], json!(home));
    its.marks_spaces_deleting(true);
    assert_eq!(its.view()["last"]["thread"], Value::Null);
}

#[test]
fn a_space_row_has_a_round_icon_and_what_happens_below_it() {
    let mut its = visit();
    let home = its.row("Home");
    let icon = &home["project_icon"];
    assert_eq!(
        (&icon["kind"], &icon["glyph"]),
        (&json!("space"), &json!("house"))
    );
    assert!(
        home["aloud"]
            .as_str()
            .expect("words")
            .starts_with("Home, space")
    );
    let monogram = its.row("Research")["project_icon"].clone();
    assert_eq!(
        (&monogram["label"], &monogram["glyph"]),
        (&json!("R"), &Value::Null)
    );
    assert_eq!(its.row("Launch")["state"], json!("working"));
    let old = its.row("Old laptop");
    assert_eq!(old["detail"], "unavailable");
    assert!(
        old["aloud"]
            .as_str()
            .expect("words")
            .ends_with(", space, unavailable")
    );

    let mut index = its.index.clone();
    let mut children = index.threads.values_mut();
    let launch = its.space("Launch");
    let child = children.find(|listed| listed.summary.parent == Some(launch));
    child.expect("a subthread").changes(|summary| {
        summary.question = Some(QuestionId::made_at(1));
        summary.said = Some("Which photo?".into());
    });
    its.told(index);
    let launch = its.row("Launch");
    assert_eq!(
        (&launch["state"], &launch["for_you"]),
        (&json!("needs_you"), &json!(true))
    );
    assert_eq!(launch["asks"], "Which photo?");
}

#[test]
fn a_space_icon_is_an_image_a_known_glyph_or_a_monogram_in_one_of_six_tints() {
    let mut its = visit();
    let home = its.space("Home");
    let mut is = |glyph: Option<&str>, image: Option<&str>| {
        let image = image.map(|sum| meh_link::icons::Icon {
            sum: sum.into(),
            fades_on_dark: true,
            fades_on_light: false,
        });
        let base = ProjectIconOverride {
            image,
            ..ProjectIconOverride::default()
        };
        let icon = SpaceIconOverride {
            glyph: glyph.map(str::to_owned),
            base,
        };
        let mut index = its.index.clone();
        let mut all = index.spaces.values_mut();
        all.find(|its| its.thread_id == home).expect("home").icon = Some(icon);
        its.told(index);
        its.row("Home")["project_icon"].clone()
    };
    for glyph in meh_link::api::spaces::GLYPHS {
        let icon = is(Some(glyph), None);
        assert_eq!(icon["glyph"], glyph);
        assert!(icon["tint"].as_u64().expect("a tint") < 6);
    }
    let odd = is(Some("skull"), None);
    assert_eq!((&odd["glyph"], &odd["label"]), (&Value::Null, &json!("H")));
    let image = is(None, Some("abc"));
    assert_eq!(
        (
            &image["image_sum"],
            &image["fades_on_dark"],
            &image["fades_on_light"]
        ),
        (&json!("abc"), &json!(true), &json!(false))
    );
}

#[test]
fn a_space_says_where_it_is_and_a_child_leads_back_to_it() {
    let mut its = visit();
    let launch = its.space("Launch");
    let view = its.view();
    let info = &view["threads"][launch.to_string()];
    assert_eq!(info["space"]["where"], "studio · acme-api, acme-web");
    assert_eq!(
        (&info["project"], &info["project_name"]),
        (&json!(""), &json!("Space"))
    );
    assert_eq!(info["project_tile"]["glyph"], "rocket");
    assert_eq!(info["space"]["has_begun"], true);
    assert_eq!(info["space"]["picks_its_model"], false);
    let mut threads = view["threads"].as_object().expect("threads").values();
    let child = threads.find(|its| its["parent"] == json!(launch));
    let child = child.expect("a subthread");
    assert_eq!(
        (&child["parent_title"], &child["space"]),
        (&json!("Launch"), &Value::Null)
    );
    assert_eq!(child["top"], json!(launch));
}

#[test]
fn an_empty_space_picks_its_profile_and_model_and_begins_with_a_message() {
    let mut its = visit();
    let research = its.opens("Research");
    its.until(|said| said["heard"] == "waiting" && said["waiting"] == "no");
    let info = its.view()["threads"][research.to_string()].clone();
    assert_eq!(info["prompt"], "What should we work on?");
    assert_eq!(
        (
            &info["space"]["has_begun"],
            &info["space"]["picks_its_model"]
        ),
        (&json!(false), &json!(true))
    );
    let menu = |its: &mut Visit| {
        its.bench.actor.models = Default::default();
        its.bench.actor.dirty = true;
        its.heard.clear();
        its.draws();
        let said = its.until(|said| said["heard"] == "models");
        let at = said["threads"][research.to_string()]
            .as_u64()
            .expect("a menu");
        said["menus"][at as usize].clone()
    };
    let before = menu(&mut its);
    let profiles = before["lists"][0].clone();
    assert_eq!(profiles["name"], "Profile");
    let mut rows = profiles["rows"].as_array().expect("profiles").iter();
    let other = rows.find(|row| row["is_chosen"] == false && !row["pick"].is_null());
    let other = other.expect("another profile")["pick"].clone();
    its.ask(json!({"ask": "pick", "thread": research, "pick": other}));
    let after = menu(&mut its);
    let mut rows = after["lists"][0]["rows"]
        .as_array()
        .expect("profiles")
        .iter();
    let chosen = rows
        .find(|row| row["is_chosen"] == true)
        .expect("one is chosen");
    assert_eq!(chosen["pick"], other);
    let model = after["rows"].as_array().expect("models").iter();
    let model = model
        .map(|row| &row["pick"])
        .next_back()
        .expect("a model")
        .clone();
    its.ask(json!({"ask": "pick", "thread": research, "pick": model}));
    let (_, start) = its
        .bench
        .actor
        .board
        .space_start(research)
        .expect("a start");
    assert_eq!(json!(start.profile), other["profile"]);

    its.bench.say(research, "Find a mattress");
    let begun = |said: &Value| {
        said["heard"] == "view"
            && said["threads"][research.to_string()]["space"]["has_begun"] == true
    };
    let view = its.until(begun);
    let info = &view["threads"][research.to_string()];
    assert_eq!(info["space"]["picks_its_model"], false);
    assert!(its.mock.threads().contains(&research), "the gateway has it");
    let index = its.bench.actor.runtime.block_on(async {
        let link = its.bench.actor.board.link.clone().expect("a link");
        link.index().await.expect("an index")
    });
    let summary = &index.threads[&research].summary;
    assert_eq!(json!(summary.profile), other["profile"]);
    assert_eq!(json!(summary.choice), model["choice"]);
}

#[test]
fn an_empty_space_without_a_profile_keeps_what_you_typed_and_says_why() {
    let mut its = visit();
    let mut index = its.index.clone();
    index.state.profiles.clear();
    its.told(index);
    let research = its.opens("Research");
    let info = its.view()["threads"][research.to_string()].clone();
    let notice = info["space"]["notice"]
        .as_str()
        .expect("a notice")
        .to_owned();
    its.heard.clear();
    its.bench.say(research, "Find a mattress");
    its.draws();
    let mut replies = its.heard.iter().filter(|said| said["heard"] == "reply");
    let refused = replies
        .find(|said| !said["error"].is_null())
        .expect("a refusal");
    assert_eq!(refused["error"], notice);
    assert_eq!(
        its.bench.typed(&research.to_string()),
        Some("Find a mattress")
    );
    assert!(its.bench.actor.board.space_start(research).is_some());
}

#[test]
fn an_unavailable_space_says_so_and_takes_no_message() {
    let mut its = visit();
    let old = its.opens("Old laptop");
    let info = its.view()["threads"][old.to_string()].clone();
    let why = info["space"]["unavailable"].as_str().expect("why");
    assert!(why.contains("atlas") || why.contains("folder"), "{why}");
    assert_eq!(info["space"]["picks_its_model"], false);
    its.heard.clear();
    its.bench.say(old, "Anyone there?");
    its.draws();
    let refused = |said: &Value| said["heard"] == "reply" && !said["error"].is_null();
    assert!(its.heard.iter().any(refused), "{:?}", its.heard);
}

#[test]
fn the_brief_is_read_from_the_gateway_even_while_its_device_is_away() {
    let mut its = visit();
    let brief = its.looks("Old laptop", BRIEF, None);
    assert_eq!(brief["title"], "Brief");
    assert_eq!(brief["view"]["view"], "markdown");
    assert_eq!(brief["view"]["text"], "What's still on the old laptop.");
    assert_eq!(
        brief["view"]["blocks"],
        json!([{"kind": "paragraph", "runs": [{"text": "What's still on the old laptop."}]}])
    );
    let none = its.looks("Pantry", BRIEF, None);
    assert_eq!(none["view"]["view"], "nothing");
    assert!(
        none["view"]
            .to_string()
            .contains("Manage this Space on your computer.")
    );
}

#[test]
fn memory_is_live_or_says_how_old_it_is_and_never_looks_empty_when_its_unknown() {
    let mut its = visit();
    let live = its.looks("Home", MEMORY, None);
    assert_eq!(live["view"]["view"], "markdown");
    assert!(
        live["view"]["text"]
            .as_str()
            .expect("words")
            .starts_with("# House")
    );
    assert_eq!(live["view"]["blocks"][0]["kind"], "heading");
    assert_eq!(live["view"]["blocks"][0]["level"], 1);
    assert_eq!(live["view"]["blocks"][0]["runs"][0]["text"], "House");
    assert_eq!(live["view"]["blocks"][1]["kind"], "list");
    assert_eq!(live["view"]["blocks"][1]["ordered"], false);

    let snapshot = its.looks("Old laptop", MEMORY, None);
    let parts = snapshot["view"]["children"].as_array().expect("parts");
    assert_eq!(parts[0]["view"], "quiet");
    let note = parts[0]["text"].as_str().expect("a note");
    assert!(note.contains("As of 12 minutes ago"), "{note}");
    assert!(
        parts[1]["text"]
            .as_str()
            .expect("words")
            .contains("backup drive")
    );

    let unknown = its.looks("Pantry", MEMORY, None);
    let view = unknown["view"].to_string();
    assert!(!view.contains("Nothing in MEMORY.md yet"), "{view}");
    assert!(view.contains("offline") || view.contains("away"), "{view}");
}

fn entry(name: &str, is_folder: bool) -> SpaceEntry {
    SpaceEntry {
        name: name.into(),
        is_folder,
        bytes: 412,
        changed_ms: now_ms(),
    }
}

fn file(bytes: &[u8]) -> SpaceFiles {
    SpaceFiles::File {
        bytes: meh_link::pairing::Bytes(bytes.to_vec()),
        content_hash: "a".into(),
        mime: String::new(),
    }
}

#[test]
fn an_empty_space_has_files_you_can_look_through_but_not_change() {
    let mut its = visit();
    let list = its.overview("Research");
    assert_eq!(names(&list["panels"]), ["Brief", "Memory", "Files"]);
    its.files_are(|path| match path {
        "" => Ok(SpaceFiles::Folder {
            entries: vec![entry("a.md", false), entry("pictures", true)],
        }),
        "pictures" => Ok(SpaceFiles::Folder {
            entries: vec![entry("bed.png", false)],
        }),
        "pictures/bed.png" => Ok(file(PICTURE)),
        "a.md" => Ok(file(b"# Beds")),
        "empty" => Ok(SpaceFiles::Folder { entries: vec![] }),
        "blob" => Ok(file(b"\0\0\0")),
        "log" => Ok(file(&vec![b'a'; LARGEST_WORDS as usize + 1])),
        _ => Err(ClientError::Refused {
            code: ErrorCode::Refused,
            message: "there's no such file".into(),
        }),
    });
    let root = its.looks("Research", FILES, None);
    assert_eq!(root["title"], "Files");
    assert_eq!(root["saves"], Value::Null);
    let rows = &root["view"]["rows"];
    assert_eq!(
        (&rows[0]["title"], &rows[1]["title"]),
        (&json!("pictures"), &json!("a.md"))
    );
    assert_eq!(rows[0]["open"], "\"pictures\"");
    assert!(
        rows[1]["detail"]
            .as_str()
            .expect("a detail")
            .starts_with("412 bytes")
    );

    let inside = its.looks("Research", FILES, Some("pictures"));
    assert_eq!(inside["view"]["rows"][0]["open"], "\"pictures/bed.png\"");
    let picture = its.looks("Research", FILES, Some("pictures/bed.png"));
    assert_eq!(
        (&picture["title"], &picture["subtitle"]),
        (&json!("bed.png"), &json!("pictures/bed.png"))
    );
    assert_eq!(picture["view"]["view"], "picture");
    let research = its.space("Research");
    let panel = &its.bench.actor.panel;
    let bytes = panel.picture_in_space(research, "pictures/bed.png");
    assert_eq!(bytes.as_deref(), Some(PICTURE));
    assert_eq!(panel.picture_in_space(research, "a.md"), None);

    let text = its.looks("Research", FILES, Some("a.md"));
    assert_eq!(
        (&text["view"]["view"], &text["saves"]),
        (&json!("code"), &Value::Null)
    );
    for (path, title) in [
        ("empty", "Nothing is in it yet"),
        ("blob", "It can't be shown here"),
        ("log", "It can't be shown here"),
    ] {
        let said = its.looks("Research", FILES, Some(path));
        assert!(said["view"].to_string().contains(title), "{path}: {said}");
    }
    let gone = its.looks("Research", FILES, Some("gone"));
    assert_eq!(gone["trouble"], "There's no such file.");
}

#[test]
fn files_on_a_device_thats_offline_name_that_device() {
    let mut its = visit();
    let pantry = its.space("Pantry");
    let owner = its.index.threads[&pantry].worker;
    let device = its.index.state.device_name(owner);
    let away = its.looks("Pantry", FILES, None);
    let why = format!("{device} is offline. Its files show once it's back.");
    assert_eq!(away["trouble"], meh_client::formatting::sentence(&why));

    its.heard.clear();
    its.bench
        .actor
        .told(Told::Offline("The gateway is offline.".to_owned()));
    its.draws();
    let cut_off = its
        .heard
        .iter()
        .find(|said| said["heard"] == "look" && said["panel"] == FILES)
        .expect("updated panel trouble once gateway is offline");
    assert_ne!(
        cut_off["trouble"],
        meh_client::formatting::sentence(&why),
        "{cut_off}"
    );
    let _ = pantry;
}

#[test]
fn a_space_overview_follows_live_screens_only_once_the_thread_exists() {
    let mut its = visit();
    let research = its.opens("Research");
    its.ask(json!({"ask": "list", "thread": research}));
    assert_eq!(its.bench.actor.screens.of(), None);

    let home = its.opens("Home");
    its.ask(json!({"ask": "list", "thread": home}));
    assert_eq!(its.bench.actor.screens.of(), Some(home));
}

#[test]
fn the_details_say_what_its_linked_to_and_where_to_manage_it() {
    let mut its = visit();
    let list = its.overview("Launch");
    let facts = json!([
        {"name": "Projects", "says": "acme-api, acme-web"},
        {"name": "Computer", "says": "studio"},
    ]);
    assert_eq!(list["space"]["facts"], facts);
    assert_eq!(list["space"]["note"], "Manage this Space on your computer.");
    assert_eq!(names(&list["panels"])[..2], ["Brief", "Memory"]);
    assert!(!list["subthreads"].is_null());
    assert_eq!(names(&its.overview("Home")["space"]["facts"]), ["Computer"]);

    let index = &its.bench.actor.board.index;
    let mut others = index.threads.iter();
    let other = others.find(|(_, its)| its.target.space().is_none());
    let (&other, _) = other.expect("a thread of a project");
    its.ask(json!({"ask": "list", "thread": other}));
    let said = its.until(|said| said["heard"] == "overview" && said["thread"] == json!(other));
    assert_eq!(said["space"], Value::Null);
}

#[test]
fn a_space_is_archived_and_restored_like_a_thread() {
    let mut its = visit();
    let home = its.opens("Home");
    let does = |what: &str| json!({"ask": "tell", "thread": home, "command": {"do": what}});
    let titles = |its: &mut Visit| {
        let view = its.view();
        let rows = view["sections"][0]["rows"].as_array().expect("rows").iter();
        let titles = rows.map(|row| row["title"].as_str().expect("a title").to_owned());
        titles.collect::<Vec<_>>()
    };
    its.heard.clear();
    its.ask(does("archive"));
    assert!(its.heard.iter().any(|said| said["heard"] == "left"));
    assert!(!titles(&mut its).contains(&"Home".to_owned()));
    let info = its.view()["threads"][home.to_string()].clone();
    assert_eq!(info["archived"], true);
    assert_eq!(info["space"]["has_begun"], true);
    its.ask(does("restore"));
    assert_eq!(titles(&mut its)[0], "Home");
}
