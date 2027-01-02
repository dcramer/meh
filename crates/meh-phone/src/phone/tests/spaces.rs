use super::*;
use meh_client::{
    files::LARGEST_WORDS,
    link::stub_gateway::Says,
    sidebar::{Direction, item_of},
};
use meh_link::{
    api::{
        ErrorCode, Index,
        spaces::{SpaceEntry, SpaceFiles},
    },
    client::ClientError,
    icons::IconOverride,
};

const BRIEF: &str = "space/brief";
const MEMORY: &str = "space/memory";
const FILES: &str = "space/files";
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nhi";

pub(super) struct Visit {
    bench: Bench,
    done: UnboundedReceiver<Done>,
    mock: Mock,
    index: Index,
    heard: Vec<Value>,
}

pub(super) fn visit() -> Visit {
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

    pub(super) fn ask(&mut self, ask: Value) {
        self.bench.ask(ask);
        self.draws();
    }

    pub(super) fn page_finds(&mut self) -> (u64, Value) {
        loop {
            let finds = super::search::page_finds(&std::mem::take(&mut self.heard));
            if let Some(found) = finds.into_iter().next() {
                return found;
            }
            self.bench.page_comes();
            self.draws();
        }
    }

    pub(super) fn until(&mut self, is_it: impl Fn(&Value) -> bool) -> Value {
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

    fn rows(&mut self, group: &str) -> Vec<Value> {
        let view = self.view();
        let mut sections = view["sections"].as_array().expect("sections").iter();
        let section = sections.find(|section| section["id"] == group);
        let rows = section.and_then(|section| section["rows"].as_array().cloned());
        rows.unwrap_or_default()
    }

    fn threads(&mut self, group: &str) -> Vec<Value> {
        let rows = self.rows(group).into_iter();
        rows.map(|row| row["thread"].clone()).collect()
    }

    fn pins(&mut self, thread: &Value, pinned: bool) {
        let command = json!({"do": "pin", "pinned": pinned});
        self.ask(json!({"ask": "tell", "thread": thread, "command": command}));
    }

    fn moves(&mut self, thread: &Value, direction: &str) {
        self.ask(json!({"ask": "move_in_sidebar", "thread": thread, "direction": direction}));
    }

    fn drops(&mut self, thread: &Value, section: &str, before: &Value) {
        let drop = json!({"ask": "drop_in_sidebar", "thread": thread, "section": section, "before": before});
        self.ask(drop);
    }

    fn offers_no_moves(&mut self) -> bool {
        let groups = ["spaces", "pinned", "recent", "other"];
        let rows: Vec<_> = groups.iter().flat_map(|group| self.rows(group)).collect();
        assert!(rows.len() > 3, "too few rows: {rows:?}");
        rows.iter().all(|row| row["moves"] == json!([]))
    }

    fn space(&self, name: &str) -> ThreadId {
        let mut all = self.index.spaces.values();
        all.find(|its| its.name == name).expect("a space").thread_id
    }

    fn row(&mut self, name: &str) -> Value {
        let view = self.view();
        let of_spaces = &view["sections"][0];
        assert_eq!(of_spaces["id"], "spaces");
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

    fn overview_until(&mut self, name: &str, is_ready: impl Fn(&Value) -> bool) -> Value {
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "list", "thread": thread}));
        let said = self.until(|said| {
            said["heard"] == "overview" && said["thread"] == json!(thread) && is_ready(said)
        });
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
    assert_eq!(view["sections"][0]["id"], "spaces");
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
    assert!(sections.iter().all(|section| section["id"] != "spaces"));
    let rows = sections
        .iter()
        .flat_map(|its| its["rows"].as_array().expect("rows"));
    let spaces = its.index.spaces.values().map(|its| json!(its.thread_id));
    let spaces: Vec<_> = spaces.collect();
    assert!(rows.clone().all(|row| !spaces.contains(&row["thread"])));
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
    assert_eq!(its.view()["sections"][0]["id"], "spaces");
}

#[test]
fn a_folded_section_hides_its_rows_and_says_what_waits_in_them() {
    let mut its = visit();
    let launch = its.space("Launch");
    let mut index = its.index.clone();
    let listed = index.threads.get_mut(&launch).expect("a thread");
    listed.changes(|its| its.question = Some(QuestionId::made_at(1)));
    its.told(index);

    let section = its.view()["sections"][0].clone();
    assert_eq!(section["name"], "Spaces");
    assert_eq!(section["is_folded"], false);
    assert_eq!(section["hides"], Value::Null);

    its.ask(json!({"ask": "folded_sections", "sections": ["spaces", "unknown"]}));
    let section = its.view()["sections"][0].clone();
    assert_eq!(section["is_folded"], true);
    assert_eq!(section["rows"], json!([]));
    assert_eq!(section["hides"]["state"], "needs_you");

    its.ask(json!({"ask": "folded_sections", "sections": []}));
    assert_ne!(its.view()["sections"][0]["rows"], json!([]));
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
        (&icon["type"], &icon["glyph"]),
        (&json!("tile"), &json!("house"))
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
        (&launch["state"], &launch["is_for_you"]),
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
        let icon = IconOverride {
            glyph: glyph.map(str::to_owned),
            image,
            ..IconOverride::default()
        };
        let mut index = its.index.clone();
        let mut all = index.spaces.values_mut();
        all.find(|its| its.thread_id == home).expect("home").icon = Some(icon);
        its.told(index);
        its.row("Home")["project_icon"].clone()
    };
    for glyph in meh_link::icons::GLYPHS.iter().copied() {
        let icon = is(Some(glyph), None);
        assert_eq!(icon["glyph"], glyph);
        assert!(icon["tint"].as_u64().expect("a tint") < 6);
    }
    let odd = is(Some("skull"), None);
    assert_eq!((&odd["glyph"], &odd["label"]), (&Value::Null, &json!("H")));
    let image = is(None, Some("abc"));
    assert_eq!(
        (
            &image["image"]["sum"],
            &image["image"]["fades_on_dark"],
            &image["image"]["fades_on_light"]
        ),
        (&json!("abc"), &json!(true), &json!(false))
    );
}

#[test]
fn a_space_says_where_it_is_and_a_child_leads_back_to_it() {
    let mut its = visit();
    let launch = its.space("Launch");
    let pantry = its.space("Pantry");
    let view = its.view();
    let info = &view["threads"][launch.to_string()];
    assert_eq!(info["space"]["device_name"], "studio");
    assert!(!info["space"]["device_icon"].as_str().unwrap().is_empty());
    assert_eq!(info["space"]["device_state"], "Online");
    assert_eq!(info["space"]["is_online"], true);
    assert!(!info["profile_name"].as_str().unwrap().is_empty());
    assert!(!info["profile_icon"].as_str().unwrap().is_empty());
    assert_eq!(info["project_name"], "Space");
    assert_eq!(info["project_tile"]["glyph"], "rocket");
    assert_eq!(info["space"]["has_begun"], true);
    assert_eq!(info["space"]["picks_its_model"], false);

    let away = &view["threads"][pantry.to_string()];
    assert_eq!(away["space"]["is_online"], false);
    assert_eq!(away["space"]["device_state"], "Offline");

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
    assert_eq!(names(&list["panels"]), ["Files"]);
    assert_eq!(names(&list["space"]["documents"]), ["Brief", "Memory"]);
    its.files_are(|path| match path {
        "" => Ok(SpaceFiles::Folder {
            entries: vec![
                entry("a.md", false),
                entry("notes.txt", false),
                entry("pictures", true),
            ],
        }),
        "pictures" => Ok(SpaceFiles::Folder {
            entries: vec![entry("bed.png", false)],
        }),
        "pictures/bed.png" => Ok(file(PICTURE)),
        "a.md" => Ok(file(b"# Beds\n\n- King size\n")),
        "notes.txt" => Ok(file(b"plain text")),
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
        (&rows[0]["title"], &rows[1]["title"], &rows[2]["title"]),
        (&json!("pictures"), &json!("a.md"), &json!("notes.txt"))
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

    let markdown = its.looks("Research", FILES, Some("a.md"));
    assert_eq!(
        (&markdown["view"]["view"], &markdown["saves"]),
        (&json!("markdown"), &Value::Null)
    );
    assert_eq!(markdown["view"]["blocks"][0]["kind"], "heading");
    assert_eq!(markdown["view"]["blocks"][0]["runs"][0]["text"], "Beds");
    assert_eq!(markdown["view"]["blocks"][1]["kind"], "list");

    let plain = its.looks("Research", FILES, Some("notes.txt"));
    assert_eq!(
        (&plain["view"]["view"], &plain["saves"]),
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
    let projects = list["space"]["projects"].as_array().expect("projects");
    assert_eq!(names(&list["space"]["projects"]), ["acme-api", "acme-web"]);
    assert_eq!(projects[0]["project_icon"]["type"], "tile");
    assert!(!projects[0]["id"].as_str().unwrap().is_empty());
    let launch_profile = its
        .index
        .state
        .profiles
        .get(&its.index.threads[&its.space("Launch")].summary.profile)
        .expect("profile")
        .name
        .clone();
    let facts = json!([
        {"name": "Computer", "says": "studio"},
        {"name": "Profile", "says": launch_profile},
    ]);
    assert_eq!(list["space"]["facts"], facts);
    assert_eq!(list["space"]["note"], "Manage this Space on your computer.");
    assert_eq!(names(&list["space"]["documents"]), ["Brief", "Memory"]);
    assert_eq!(names(&list["panels"])[..1], ["Files"]);
    assert!(!list["subthreads"].is_null());

    let home = its.overview("Home");
    assert_eq!(home["space"]["projects"], json!([]));
    assert_eq!(names(&home["space"]["facts"]), ["Computer", "Profile"]);

    let pantry = its.overview("Pantry");
    let pantry_owner = its
        .index
        .state
        .device_name(its.index.threads[&its.space("Pantry")].worker);
    assert_eq!(
        pantry["space"]["facts"][0],
        json!({"name": "Computer", "says": format!("{pantry_owner}, offline")})
    );

    let index = &its.bench.actor.board.index;
    let mut others = index.threads.iter();
    let other = others.find(|(_, its)| its.target.space().is_none());
    let (&other, _) = other.expect("a thread of a project");
    its.ask(json!({"ask": "list", "thread": other}));
    let said = its.until(|said| said["heard"] == "overview" && said["thread"] == json!(other));
    assert_eq!(said["space"], Value::Null);
}

#[test]
fn only_the_main_thread_of_a_space_shows_whats_of_the_space() {
    let mut its = visit();
    let main = its.space("Launch");
    let (space, _) = meh_client::spaces::of_thread(&its.index, main).expect("a space");
    let is_child = |listed: &meh_link::api::Listed| listed.summary.parent == Some(main);
    let mut index = its.index.clone();
    let mut threads = index.threads.iter_mut();
    let (&child, listed) = threads.find(|(_, its)| is_child(its)).expect("a child");
    listed.target = meh_proto::thread::ThreadTarget::Space(space);
    its.told(index);
    its.ask(json!({"ask": "list", "thread": child}));
    let said = its.until(|said| said["heard"] == "overview" && said["thread"] == json!(child));
    assert_eq!(said["space"], Value::Null);
    let panels = said["panels"].as_array().expect("panels");
    let is_of_space = |row: &Value| row["panel"].as_str().unwrap().starts_with("space/");
    assert!(!panels.iter().any(is_of_space), "{panels:?}");
}

#[test]
fn a_new_thread_names_the_project_if_theres_just_one() {
    let mut its = visit();
    let label = |its: &mut Visit, name| its.overview(name)["space"]["new_thread"].clone();
    assert_eq!(label(&mut its, "Launch"), "New thread in…");
    assert_eq!(label(&mut its, "Home"), Value::Null);
    let mut index = its.index.clone();
    let mut spaces = index.spaces.values_mut();
    let launch = spaces.find(|its| its.name == "Launch").expect("a space");
    launch.linked_projects.pop_last();
    its.told(index);
    let said = its.overview("Launch");
    let project = said["space"]["projects"][0]["name"].as_str().unwrap();
    assert_eq!(
        said["space"]["new_thread"],
        format!("New thread in {project}")
    );
}

#[test]
fn space_overview_includes_brief_and_memory_previews() {
    let mut its = visit();
    let home = its.overview_until("Home", |said| {
        let docs = &said["space"]["documents"];
        docs[0]["blocks"].is_array() && docs[1]["blocks"].is_array()
    });
    let docs = home["space"]["documents"].as_array().expect("documents");
    assert_eq!(docs.len(), 2);
    assert_eq!(
        (&docs[0]["panel"], &docs[0]["name"], &docs[0]["truncated"]),
        (&json!(BRIEF), &json!("Brief"), &json!(false))
    );
    assert_eq!(docs[0]["message"], Value::Null);
    assert!(!docs[0]["blocks"].as_array().unwrap().is_empty());
    assert_eq!(
        (&docs[1]["panel"], &docs[1]["name"], &docs[1]["truncated"]),
        (&json!(MEMORY), &json!("Memory"), &json!(false))
    );
    assert_eq!(docs[1]["blocks"][0]["kind"], "heading");
    assert_eq!(docs[1]["blocks"][0]["runs"][0]["text"], "House");

    let old = its.overview_until("Old laptop", |said| {
        let docs = &said["space"]["documents"];
        docs[0]["blocks"].is_array() && docs[1]["blocks"].is_array()
    });
    let old_docs = old["space"]["documents"].as_array().expect("documents");
    assert_eq!(
        old_docs[0]["blocks"][0]["runs"][0]["text"],
        "What's still on the old laptop."
    );
    assert!(old_docs[1]["blocks"].to_string().contains("backup drive"));

    let pantry = its.overview_until("Pantry", |said| {
        let docs = &said["space"]["documents"];
        let is_loaded = docs[1]["message"]
            .as_str()
            .is_some_and(|it| it != "Loading…");
        docs[0]["message"] == "No brief yet." && is_loaded
    });
    let pantry_docs = pantry["space"]["documents"].as_array().expect("documents");
    assert_eq!(pantry_docs[0]["blocks"], Value::Null);
    assert_eq!(pantry_docs[0]["message"], "No brief yet.");
    assert_eq!(pantry_docs[1]["blocks"], Value::Null);
    let why = pantry_docs[1]["message"].as_str().expect("offline note");
    assert!(why.contains("offline") || why.contains("away"), "{why}");

    let research = its.overview_until("Research", |said| {
        said["space"]["documents"][0]["message"] == "No brief yet."
    });
    assert_eq!(names(&research["space"]["projects"]), ["acme-web"]);
    assert_eq!(names(&research["space"]["facts"]), ["Computer"]);
}

#[test]
fn space_overview_shows_thread_extensions_without_duplicate_files_or_changes() {
    use meh_link::shared::{ProjectScope, SignedIn};
    use meh_proto::extension::{ExtensionId, InstalledExtension, Package};

    let mut its = visit();
    let launch_thread = its.space("Launch");
    let launch_space = its
        .index
        .threads
        .get(&launch_thread)
        .unwrap()
        .target
        .space()
        .unwrap();
    let linked_project = *its.index.spaces[&launch_space]
        .linked_projects
        .iter()
        .next()
        .expect("linked project");

    let mut index = its.index.clone();
    index
        .state
        .projects
        .get_mut(&linked_project)
        .unwrap()
        .remote = Some("github.com/acme/api".into());
    let account = json!({
        "authorize": "https://dibs.example/a",
        "token": "https://dibs.example/t",
        "client": "meh",
        "hosts": {"dibs.example": "Bearer"}
    });
    let dibs_manifest = json!({
        "name": "dibs",
        "extensions": {
            "tools.meh": {
                "api": 21,
                "name": "dibs",
                "opt_in": true,
                "panel": {"name": "dibs", "icon": "armchair"},
                "resources": {"board": "dibs://board/{repository}"},
                "account": account
            }
        }
    });
    let changes_manifest = json!({
        "name": "changes",
        "extensions": {
            "tools.meh": {
                "api": 11,
                "scopes": {"changes": true},
                "panel": {"name": "Changes", "icon": "diff", "opens": "change"}
            }
        }
    });
    let files_manifest = json!({
        "name": "files",
        "extensions": {
            "tools.meh": {
                "api": 11,
                "scopes": {"read": true, "changes": true},
                "panel": {"name": "Files", "icon": "folder", "opens": "file"}
            }
        }
    });
    let graph_manifest = json!({
        "name": "graph",
        "extensions": {
            "tools.meh": {
                "api": 17,
                "panel": {"name": "Graph", "icon": "network"}
            }
        }
    });
    for (id, manifest) in [
        ("dibs", dibs_manifest),
        ("changes", changes_manifest),
        ("files", files_manifest),
        ("graph", graph_manifest),
    ] {
        index.state.extensions.insert(
            id.to_owned(),
            InstalledExtension::without_files(&Package::new(manifest.to_string(), "")),
        );
    }
    let dibs_id: ExtensionId = "dibs".parse().unwrap();
    index.state.accounts.insert(
        dibs_id,
        SignedIn {
            installation: None,
            since_ms: 1,
            is_over: false,
        },
    );
    let only_linked: ProjectScope =
        serde_json::from_value(json!({"project": linked_project})).unwrap();
    index
        .state
        .extensions_used_in
        .insert("dibs".to_owned(), only_linked);
    index.state.extension_facts = None;
    index.views = Some(index.state.views(&std::collections::BTreeMap::new()));
    index.state.only_facts();
    its.told(index.clone());

    let list = its.overview_until("Launch", |said| names(&said["panels"]).contains(&"dibs"));
    let panel_names = names(&list["panels"]);
    assert_eq!(
        panel_names.iter().filter(|&&name| name == "Files").count(),
        1,
        "Space Files should not be duplicated with the files extension: {panel_names:?}"
    );
    assert!(
        !panel_names.contains(&"Changes"),
        "Changes-only panel should not appear on a Space: {panel_names:?}"
    );
    assert!(
        panel_names.contains(&"dibs"),
        "dibs should appear on a Space linked to an enabled GitHub project: {panel_names:?}"
    );
    assert!(
        panel_names.contains(&"Graph"),
        "plain thread extensions should appear on a Space: {panel_names:?}"
    );

    its.ask(json!({"ask": "look", "thread": launch_thread, "panel": "dibs", "step": 0}));
    its.draws();
    its.heard.clear();

    index
        .spaces
        .get_mut(&launch_space)
        .unwrap()
        .linked_projects
        .clear();
    index.state.spaces = meh_link::api::spaces::refs(&index.spaces);
    its.told(index);

    let closed = its.until(|said| {
        said["heard"] == "looks_are_old"
            && said["panel"] == "dibs"
            && said["is_gone"] == json!(true)
    });
    assert_eq!(closed["is_gone"], json!(true));
    let list_after = its.overview_until("Launch", |said| !names(&said["panels"]).contains(&"dibs"));
    assert!(!names(&list_after["panels"]).contains(&"dibs"));
    assert!(names(&list_after["panels"]).contains(&"Graph"));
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
    let restore =
        json!({"name": "Restore", "icon": "archive-restore", "action": {"type": "restore"}});
    let away = info["menu"].as_array().unwrap().last();
    assert_eq!(away, Some(&json!([restore])));
    assert_eq!(info["space"]["has_begun"], true);
    its.ask(does("restore"));
    assert_eq!(titles(&mut its)[0], "Home");
}

fn can_go(row: &Value) -> [bool; 2] {
    let moves = row["moves"].as_array().expect("moves");
    let offers = [("up", "Move up"), ("down", "Move down")]
        .map(|(direction, words)| json!({"direction": direction, "words": words}));
    assert!(moves.iter().all(|one| offers.contains(one)), "{moves:?}");
    offers.map(|offer| moves.contains(&offer))
}

#[test]
fn pinned_threads_and_spaces_move_by_one_until_the_end_of_their_section() {
    let mut its = visit();
    for thread in &its.threads("recent")[..3] {
        its.pins(thread, true);
    }
    for group in ["pinned", "spaces"] {
        let rows = its.rows(group);
        let [first, second, .., last] = &rows[..] else {
            panic!("too few in {group}: {rows:?}");
        };
        assert_eq!(can_go(first), [false, true]);
        assert_eq!(can_go(second), [true, true]);
        assert_eq!(can_go(last), [true, false]);

        let before = its.threads(group);
        its.moves(&before[0], "down");
        let after = its.threads(group);
        assert_eq!(after[..2], [before[1].clone(), before[0].clone()]);
        assert_eq!(after[2..], before[2..]);
        its.moves(&before[0], "up");
        assert_eq!(its.threads(group), before);
        its.moves(&before[0], "up");
        assert_eq!(its.threads(group), before, "it's first already");
    }
    assert!(
        its.rows("recent")
            .iter()
            .all(|row| row["moves"] == json!([]))
    );
}

#[test]
fn a_row_offers_the_moves_that_the_command_makes() {
    let mut its = visit();
    for thread in &its.threads("recent")[..2] {
        its.pins(thread, true);
    }
    for group in ["spaces", "pinned", "recent"] {
        for row in its.rows(group) {
            let thread = serde_json::from_value(row["thread"].clone()).expect("a thread");
            let actor = &its.bench.actor;
            let item = item_of(&actor.board.index, thread);
            let made = [Direction::Up, Direction::Down].map(|direction| {
                let moved = actor.board.move_by_one(&actor.showing(), item, direction);
                moved.is_some()
            });
            assert_eq!(can_go(&row), made);
        }
    }
}

#[test]
fn a_dropped_row_lands_above_the_one_below_it() {
    let mut its = visit();
    for thread in &its.threads("recent")[..3] {
        its.pins(thread, true);
    }
    for group in ["pinned", "spaces"] {
        let before = its.threads(group);
        let [first, second, third, ..] = &before[..] else {
            panic!("too few in {group}: {before:?}");
        };
        its.drops(first, group, third);
        let after = its.threads(group);
        assert_eq!(after[..2], [before[1].clone(), before[0].clone()]);
        its.drops(first, group, &Value::Null);
        assert_eq!(its.threads(group).last(), before.first());
        its.drops(first, group, second);
        assert_eq!(its.threads(group), before);
    }
}

#[test]
fn a_thread_dropped_on_a_space_moves_there_once_it_can_no_longer_be_undone() {
    let mut its = visit();
    let row = its.rows("recent").remove(0);
    let (thread, space) = (row["thread"].clone(), row["adopters"][0].clone());
    assert!(its.threads("spaces").contains(&space), "{row}");
    assert!(
        its.rows("spaces")
            .iter()
            .all(|row| row["adopters"] == json!([]))
    );
    let is_listed = |its: &mut Visit| its.threads("recent").contains(&thread);
    let drops = |its: &mut Visit| {
        its.ask(json!({"ask": "drop_on_space", "thread": thread, "space": space}));
        assert!(!is_listed(its), "it shows at once");
        let (toast, change) = its.bench.actor.toasts.held_change().expect("an Undo");
        assert!(its.bench.actor.board.is_held(change));
        (toast, change)
    };

    let (toast, change) = drops(&mut its);
    its.ask(json!({"ask": "toast_action", "id": toast}));
    assert!(is_listed(&mut its));
    assert!(!its.bench.actor.board.is_held(change));

    for ends in ["close_toast", "in_back"] {
        let (toast, change) = drops(&mut its);
        its.ask(json!({"ask": ends, "toast": toast}));
        assert_eq!(its.bench.actor.toasts.held_change(), None, "{ends}");
        assert!(!its.bench.actor.board.is_held(change), "{ends}");
        assert!(!is_listed(&mut its), "it was sent, not taken back: {ends}");
        its.ask(json!({"ask": "in_front"}));
        let back = json!({"ask": "tell", "thread": thread, "command": {"do": "detach"}});
        its.ask(back);
        assert!(is_listed(&mut its), "{ends}");
    }

    its.ask(json!({"ask": "drop_on_space", "thread": thread, "space": thread}));
    assert!(is_listed(&mut its), "only a space takes threads");
}

#[test]
fn a_drop_never_pins_or_unpins() {
    let mut its = visit();
    let recent = its.rows("recent");
    for row in &recent[..2] {
        its.pins(&row["thread"], true);
    }
    let all = ["spaces", "pinned", "recent", "other"];
    let shown = |its: &mut Visit| all.map(|group| its.threads(group));
    let before = shown(&mut its);
    let pinned = its.rows("pinned");
    let space = its.rows("spaces").remove(0);
    let from_recent = its.rows("recent").remove(0);
    for section in all.into_iter().chain(["from_a_newer_app"]) {
        its.drops(&from_recent["thread"], section, &Value::Null);
        its.drops(&from_recent["thread"], section, &pinned[0]["thread"]);
        if section != "pinned" {
            its.drops(&pinned[0]["thread"], section, &Value::Null);
        }
        if section != "spaces" {
            its.drops(&space["thread"], section, &Value::Null);
        }
        assert_eq!(shown(&mut its), before, "dropped on {section}");
    }

    its.pins(&pinned[0]["thread"], false);
    let left = shown(&mut its);
    let (thread, before) = (&pinned[0]["thread"], &pinned[1]["thread"]);
    let drop =
        json!({"ask": "drop_in_sidebar", "thread": thread, "section": "pinned", "before": before});
    its.bench.ask(drop);
    assert!(
        its.bench.actor.dirty,
        "the app waits for a view, also if nothing moved"
    );
    its.draws();
    assert_eq!(
        shown(&mut its),
        left,
        "it was unpinned while it was dragged"
    );
}

#[test]
fn moving_what_was_unpinned_meanwhile_never_pins_it_again() {
    let mut its = visit();
    let recent = its.threads("recent");
    for thread in &recent[..2] {
        its.pins(thread, true);
    }
    let gone = its.rows("pinned").remove(0);
    its.pins(&gone["thread"], false);
    let left = its.threads("pinned");
    assert!(!left.contains(&gone["thread"]));
    for direction in ["up", "down"] {
        its.moves(&gone["thread"], direction);
        assert_eq!(its.threads("pinned"), left);
    }
}

#[test]
fn nothing_offers_to_move_a_row_that_cant() {
    let mut its = visit();
    let thread = its.threads("recent").remove(0);
    its.pins(&thread, true);
    assert!(!its.offers_no_moves());

    its.index = (*its.bench.actor.board.index).clone();
    let mut older = its.index.clone();
    older.sidebar_order = None;
    its.told(older);
    assert!(its.offers_no_moves(), "an older gateway can't reorder");
    its.told(its.index.clone());
    assert!(!its.offers_no_moves());

    let own = its.bench.actor.own().expect("own device");
    let mut index = its.index.clone();
    let phone = index.state.devices.get_mut(&own).expect("the phone");
    phone.kind = meh_link::pairing::DeviceKind::Phone;
    phone.may = Some(["read".to_owned()].into());
    its.told(index);
    assert!(its.offers_no_moves(), "this phone may only read");

    its.told(its.index.clone());
    its.opens("Home");
    its.ask(json!({"ask": "folded_sections", "sections": ["spaces"]}));
    let open = its.rows("spaces");
    assert_eq!(open.len(), 1, "a folded section keeps the open row");
    assert_eq!(open[0]["moves"], json!([]));
}

impl Visit {
    fn last_space_form(&self) -> Value {
        self.heard
            .iter()
            .rev()
            .find(|said| said["heard"] == "space_form")
            .expect("a space_form event")["form"]
            .clone()
    }

    fn first_promotable_thread(&self) -> (ThreadId, ProjectId, String) {
        let (&id, listed) = self
            .bench
            .actor
            .board
            .index
            .threads
            .iter()
            .find(|(_, l)| {
                l.summary.archived.is_none()
                    && !l.summary.has_expired()
                    && l.summary.parent.is_none()
                    && l.target.project().is_some()
            })
            .expect("an open top-level project thread");
        (
            id,
            listed.target.project().unwrap(),
            listed.summary.title.clone(),
        )
    }
}

#[test]
fn view_exposes_can_create_space_can_promote_and_new_space_in_jump() {
    let mut its = visit();
    let view = its.view();
    assert_eq!(view["can_create_space"], true);

    let (promotable, _, _) = its.first_promotable_thread();
    let home = its.space("Home");
    let subthread = *its
        .index
        .threads
        .iter()
        .find(|(_, l)| l.summary.parent.is_some())
        .expect("a subthread")
        .0;
    let can_promote = |view: &Value, thread: ThreadId| {
        let menu = view["threads"][thread.to_string()]["menu"].as_array();
        let groups = menu.unwrap().iter().filter_map(Value::as_array);
        groups
            .flatten()
            .any(|item| item["action"]["type"] == "promote_to_space")
    };
    assert!(can_promote(&view, promotable));
    assert!(!can_promote(&view, home));
    assert!(!can_promote(&view, subthread));

    let jump = its.found("new space");
    let new_space = jump
        .iter()
        .find(|row| row["place"]["type"] == "new_space")
        .expect("New space in Jump to anything");
    assert_eq!(new_space["title"], "New space");
    assert_eq!(new_space["mark"]["name"], "layers");

    let mut index = (*its.bench.actor.board.index).clone();
    for worker in index.workers.values_mut() {
        worker.spaces.is_supported = false;
    }
    its.told(index);
    let view = its.view();
    assert_eq!(view["can_create_space"], false);
    assert!(!can_promote(&view, promotable));
    assert!(
        its.found("new space")
            .iter()
            .all(|row| row["place"]["type"] != "new_space")
    );
}

#[test]
fn create_space_form_live_updates_and_submits() {
    let mut its = visit();
    its.heard.clear();
    its.ask(json!({"ask": "open_space_form"}));
    let form = its.last_space_form();
    assert_eq!(form["mode"], "create");
    assert_eq!(form["title"], "New space");
    assert!(form.get("show_brief").is_none());
    assert!(form.get("brief").is_none());
    assert!(form.get("brief_placeholder").is_none());
    assert_eq!(form["promote_note"], Value::Null);
    assert_eq!(form["can_submit"], false);
    assert_eq!(form["error"], Value::Null);
    assert!(!form["runs_directly_on"].as_str().unwrap().is_empty());

    let projects = form["linked_projects"].as_array().unwrap().clone();
    assert!(!projects.is_empty());
    assert_eq!(projects[0]["project_icon"]["type"], "tile");
    let first_project = projects[0]["id"].as_str().unwrap().to_owned();

    its.ask(json!({
        "ask": "update_space_form",
        "name": "Garden",
        "toggle_project": first_project,
    }));
    let form = its.last_space_form();
    assert_eq!(form["name"], "Garden");
    assert_eq!(form["can_submit"], true);
    assert!(
        form["linked_projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == first_project && p["selected"] == true)
    );

    its.ask(json!({
        "ask": "update_space_form",
        "name": "a".repeat(85),
    }));
    let invalid = its.last_space_form();
    assert_eq!(invalid["can_submit"], false);
    assert!(!invalid["error"].is_null());

    its.ask(json!({"ask": "update_space_form", "name": "Garden"}));
    let ready = its.last_space_form();
    assert_eq!(ready["can_submit"], true);
    assert_eq!(ready["error"], Value::Null);

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let mut events = vec![];
    let went = loop {
        events.append(&mut its.heard);
        if let Some(go) = events.iter().find(|said| said["heard"] == "go") {
            break go.clone();
        }
        events.push(its.until(|_| true));
    };
    let thread_id: ThreadId = serde_json::from_value(went["thread"].clone()).unwrap();
    assert!(
        events
            .iter()
            .any(|said| said["heard"] == "space_form" && said["form"].is_null()),
        "form closes on success"
    );
    if !its
        .bench
        .actor
        .board
        .index
        .spaces
        .values()
        .any(|space| space.thread_id == thread_id)
    {
        its.until(|said| {
            said["heard"] == "view" && !said["threads"][thread_id.to_string()].is_null()
        });
    }
    let created = its
        .bench
        .actor
        .board
        .index
        .spaces
        .values()
        .find(|space| space.thread_id == thread_id)
        .expect("new space in index");
    assert_eq!(created.name, "Garden");
    assert!(!created.has_begun);
    assert!(
        its.bench
            .actor
            .board
            .drafts()
            .text(&meh_client::drafts::Of::Thread(thread_id))
            .is_empty(),
        "normal create does not seed a draft"
    );
}

#[test]
fn promote_to_space_prefills_seeds_editable_draft_and_never_auto_sends() {
    let mut its = visit();
    let (source_thread, project_id, source_title) = its.first_promotable_thread();
    its.heard.clear();
    its.ask(json!({"ask": "open_space_form", "promote": source_thread}));
    let form = its.last_space_form();
    assert_eq!(form["mode"], "promote");
    assert_eq!(form["title"], "Promote to Space");
    assert!(form.get("show_brief").is_none());
    assert_eq!(
        form["name"],
        meh_client::spaces::promoted_space_name(&source_title)
    );
    assert!(
        form["promote_note"]
            .as_str()
            .unwrap()
            .contains("prefills a prompt to adopt")
    );
    assert!(
        form["linked_projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == json!(project_id) && p["selected"] == true)
    );
    assert_eq!(form["can_submit"], true);

    its.ask(json!({
        "ask": "tell",
        "thread": source_thread,
        "command": {"do": "rename", "title": "Renamed live title"}
    }));
    let updated_form = its.until(|said| {
        said["heard"] == "space_form"
            && said["form"]["promote_note"]
                .as_str()
                .is_some_and(|note| note.contains("Renamed live title"))
    });
    assert!(
        updated_form["form"]["promote_note"]
            .as_str()
            .unwrap()
            .contains("Renamed live title")
    );

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let went = its.until(|said| said["heard"] == "go");
    let new_thread: ThreadId = serde_json::from_value(went["thread"].clone()).unwrap();
    let expected_draft =
        meh_client::spaces::promote_draft(source_thread, "Renamed live title", true);

    assert_eq!(
        its.bench
            .actor
            .board
            .drafts()
            .text(&meh_client::drafts::Of::Thread(new_thread)),
        expected_draft
    );
    if !its
        .bench
        .actor
        .board
        .index
        .spaces
        .values()
        .any(|s| s.thread_id == new_thread)
    {
        its.until(|said| {
            said["heard"] == "view" && !said["threads"][new_thread.to_string()].is_null()
        });
    }
    let space = its
        .bench
        .actor
        .board
        .index
        .spaces
        .values()
        .find(|s| s.thread_id == new_thread)
        .expect("promoted space");
    assert!(!space.has_begun, "must never auto-send");

    let mut its2 = visit();
    let (src2, _, title2) = its2.first_promotable_thread();
    its2.ask(json!({"ask": "open_space_form", "promote": src2}));
    its2.heard.clear();
    its2.ask(json!({"ask": "create_space"}));
    let mut events = vec![];
    loop {
        events.append(&mut its2.heard);
        if events.iter().any(|e| e["heard"] == "go") {
            break;
        }
        let next = its2.until(|_| true);
        events.push(next);
    }
    let close_pos = events
        .iter()
        .position(|e| e["heard"] == "space_form" && e["form"].is_null())
        .expect("space_form closed");
    let draft_pos = events
        .iter()
        .position(|e| e["heard"] == "replace_draft" && e["focus"] == true)
        .expect("replace_draft with focus: true");
    let go_pos = events
        .iter()
        .position(|e| e["heard"] == "go")
        .expect("go event");
    assert!(close_pos < draft_pos);
    assert!(draft_pos < go_pos);
    let draft_text = events[draft_pos]["text"].as_str().unwrap();
    assert_eq!(
        draft_text,
        meh_client::spaces::promote_draft(src2, &title2, true)
    );
}

#[test]
fn promote_to_space_deep_subthreads_falls_back_to_read_only_prompt() {
    let mut its = visit();
    let initial = its.bench._runtime.block_on(meh_testing::soon(
        its.bench.actor.news.as_mut().unwrap().news.recv(),
    ));
    if let Some(told) = initial {
        its.bench.actor.told(told);
        its.draws();
    }
    let (root, project_id, title) = its.first_promotable_thread();
    let worker = its.bench.actor.board.index.threads[&root].worker;
    let profile = its.bench.actor.board.index.threads[&root].summary.profile;
    let child = ThreadId::made_at(99_001);
    let grandchild = ThreadId::made_at(99_002);

    let mut index = (*its.bench.actor.board.index).clone();
    let mut child_summary = meh_testing::thread_summary("Child", profile, 1);
    child_summary.parent = Some(root);
    let mut grandchild_summary = meh_testing::thread_summary("Grandchild", profile, 1);
    grandchild_summary.parent = Some(child);
    index.threads.insert(
        child,
        meh_link::api::Listed::new(worker, project_id, child_summary),
    );
    index.threads.insert(
        grandchild,
        meh_link::api::Listed::new(worker, project_id, grandchild_summary),
    );
    its.told(index);

    its.heard.clear();
    its.ask(json!({"ask": "open_space_form", "promote": root}));
    let form = its.last_space_form();
    assert!(
        form["promote_note"]
            .as_str()
            .unwrap()
            .contains("too deep to adopt directly")
    );

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let went = its.until(|said| said["heard"] == "go");
    let new_thread: ThreadId = serde_json::from_value(went["thread"].clone()).unwrap();
    let draft = its
        .bench
        .actor
        .board
        .drafts()
        .text(&meh_client::drafts::Of::Thread(new_thread));
    assert_eq!(
        draft,
        meh_client::spaces::promote_draft(root, &title, false)
    );
    assert!(!draft.contains("thread_adopt"));
    assert!(draft.contains("thread_read"));
}

#[test]
fn promote_to_space_group_mismatch_skips_draft_seeding() {
    let mut its = visit();
    let (source_thread, _, _) = its.first_promotable_thread();
    let mut index = (*its.bench.actor.board.index).clone();
    let other_project = ProjectId::made_at(88_001);
    index.state.projects.insert(
        other_project,
        meh_link::shared::Project {
            name: "side-quest".into(),
            group: Some("Personal".into()),
            ..meh_link::shared::Project::default()
        },
    );
    for device in index.state.devices.values_mut() {
        device.group = None;
    }
    its.told(index);

    its.heard.clear();
    its.ask(json!({"ask": "open_space_form", "promote": source_thread}));
    let form = its.last_space_form();
    assert_eq!(form["show_group"], true);
    assert_eq!(form["group_locked"], false);

    let target_group = if form["group"] == json!("Personal") {
        Value::Null
    } else {
        json!("Personal")
    };
    its.ask(json!({"ask": "update_space_form", "group": target_group}));
    let form = its.last_space_form();
    assert!(
        form["promote_note"]
            .as_str()
            .unwrap()
            .contains("different group")
    );
    assert!(
        form["linked_projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["selected"] == false),
        "incompatible linked projects are cleared when group changes"
    );

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let went = its.until(|said| said["heard"] == "go");
    let new_thread: ThreadId = serde_json::from_value(went["thread"].clone()).unwrap();
    assert!(
        its.bench
            .actor
            .board
            .drafts()
            .text(&meh_client::drafts::Of::Thread(new_thread))
            .is_empty(),
        "no draft seeded when space group differs from promoted thread group"
    );
}

#[test]
fn create_space_error_keeps_form_open_and_regenerates_id_when_not_arrived() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let mut its = visit();
    let created_thread = ThreadId::made_at(77_001);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen_ids = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let calls_ref = calls.clone();
    let seen_ref = seen_ids.clone();
    let says = Says::with(move |name, body| match name {
        "CreateSpace" => {
            seen_ref
                .lock()
                .unwrap()
                .push(body["id"].as_str().unwrap_or_default().to_owned());
            let attempt = calls_ref.fetch_add(1, Ordering::SeqCst);
            match attempt {
                0 => Err(ClientError::Refused {
                    code: ErrorCode::Refused,
                    message: "this device isn't allowed to do that".into(),
                }),
                _ => Ok(json!(meh_link::api::SpaceSummary {
                    thread_id: created_thread,
                    owner_device_id: serde_json::from_value(body["owner_device_id"].clone())
                        .unwrap(),
                    name: body["name"].as_str().unwrap().to_owned(),
                    group: serde_json::from_value(body["group"].clone()).unwrap(),
                    icon: None,
                    linked_projects: serde_json::from_value(body["linked_projects"].clone())
                        .unwrap(),
                    inputs_rev: 1,
                    has_begun: false,
                    unavailable: false,
                    deleting: false,
                    memory_hash: None,
                    files_rev: 0,
                })),
            }
        }
        _ => Ok(Value::Null),
    });
    let runtime = its.bench.actor.runtime.clone();
    let within = runtime.enter();
    its.bench.actor.news = None;
    let stub_link = says.link();
    let stub_device = stub_link.paired().device;
    its.bench.actor.board.connects(stub_link);
    drop(within);
    let mut stub_index = its.index.clone();
    stub_index.state.devices.insert(
        stub_device,
        meh_link::shared::Device::new(
            "iPhone".into(),
            meh_link::pairing::DeviceKind::Phone,
            meh_link::keys::DeviceKey::generate().public(),
        ),
    );
    its.told(stub_index);

    its.ask(json!({"ask": "open_space_form"}));
    its.ask(json!({"ask": "update_space_form", "name": "Workshop"}));
    let first_id = its
        .bench
        .actor
        .space_form
        .current_space_id()
        .expect("space id");

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let errored = its.until(|said| {
        said["heard"] == "space_form"
            && !said["form"].is_null()
            && said["form"]["submitting"] == false
            && !said["form"]["error"].is_null()
    });
    assert!(
        errored["form"]["error"]
            .as_str()
            .unwrap()
            .contains("isn't allowed")
    );
    assert_eq!(errored["form"]["can_submit"], true);
    let second_id = its
        .bench
        .actor
        .space_form
        .current_space_id()
        .expect("regenerated space id");
    assert_ne!(
        first_id, second_id,
        "SpaceId must regenerate when !may_have_arrived"
    );

    its.heard.clear();
    its.ask(json!({"ask": "create_space"}));
    let mut events = vec![];
    let went = loop {
        events.append(&mut its.heard);
        if let Some(go) = events.iter().find(|said| said["heard"] == "go") {
            break go.clone();
        }
        events.push(its.until(|_| true));
    };
    assert_eq!(went["thread"], json!(created_thread));
    assert!(
        events
            .iter()
            .any(|said| said["heard"] == "space_form" && said["form"].is_null())
    );
    let recorded = seen_ids.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_ne!(recorded[0], recorded[1]);
}

#[test]
fn blank_and_comment_only_markdown_files_render_empty_file_state() {
    let mut its = visit();
    its.files_are(|path| match path {
        "whitespace.md" => Ok(file(b"   \n\t\n  ")),
        "comment.md" => Ok(file(b"<!-- internal note only -->\n")),
        "real.md" => Ok(file(b"# Heading\n")),
        _ => Err(ClientError::Refused {
            code: ErrorCode::Refused,
            message: "there's no such file".into(),
        }),
    });
    for path in ["whitespace.md", "comment.md"] {
        let said = its.looks("Research", FILES, Some(path));
        assert_eq!(said["view"]["view"], "nothing", "{path}: {said}");
        assert!(
            said["view"].to_string().contains("There's nothing in it"),
            "{path}: {said}"
        );
    }
    let real = its.looks("Research", FILES, Some("real.md"));
    assert_eq!(real["view"]["view"], "markdown");
}

#[test]
fn read_only_device_hides_space_model_picker() {
    let mut its = visit();
    let research = its.opens("Research");
    assert_eq!(
        its.view()["threads"][research.to_string()]["space"]["picks_its_model"],
        true
    );

    let own = its.bench.actor.own().unwrap();
    let mut restricted = (*its.bench.actor.board.index).clone();
    let device = restricted.state.devices.get_mut(&own).unwrap();
    device.kind = meh_link::pairing::DeviceKind::Phone;
    device.may = Some(["read".to_owned()].into());
    its.told(restricted);

    assert_eq!(
        its.view()["threads"][research.to_string()]["space"]["picks_its_model"],
        false
    );
}

#[test]
fn space_form_commands_are_refused_while_locked_except_close() {
    let mut its = visit();
    its.ask(json!({"ask": "open_space_form"}));
    assert!(!its.last_space_form().is_null());

    its.ask(json!({"ask": "choose_lock", "on": true}));
    its.ask(json!({"ask": "lock"}));
    for ask in [
        json!({"request_id": 1, "ask": "open_space_form"}),
        json!({"request_id": 2, "ask": "update_space_form", "name": "Home"}),
        json!({"request_id": 4, "ask": "create_space"}),
    ] {
        its.heard.clear();
        its.ask(ask);
        let reply = its
            .heard
            .iter()
            .find(|said| said["heard"] == "reply")
            .expect("refusal reply");
        assert_eq!(reply["error"], "meh is locked");
    }

    its.heard.clear();
    its.ask(json!({"request_id": 3, "ask": "close_space_form"}));
    assert!(
        its.heard
            .iter()
            .all(|said| !(said["heard"] == "reply" && !said["error"].is_null())),
        "close_space_form must not be refused while locked: {:?}",
        its.heard
    );
    assert_eq!(its.last_space_form(), Value::Null);
    assert!(Ask::CloseSpaceForm.works_without_a_gateway());
    assert!(Ask::CloseSpaceForm.works_while_shut_out());
}

#[test]
fn space_form_surfaces_offline_device_errors_for_none_sole_and_multi_devices() {
    let mut its = visit();
    let mut offline_all = (*its.bench.actor.board.index).clone();
    offline_all.states = None;
    for worker in offline_all.workers.values_mut() {
        worker.online = false;
    }
    its.told(offline_all);
    its.heard.clear();
    its.ask(json!({"ask": "open_space_form"}));
    let form = its.last_space_form();
    assert_eq!(form["device"], Value::Null);
    assert_eq!(form["can_pick_device"], false);
    assert_eq!(form["can_submit"], false);
    assert_eq!(form["error"], meh_client::spaces::NO_DEVICE);
    assert!(
        !form["runs_directly_on"]
            .as_str()
            .unwrap()
            .contains("runs directly on ")
    );

    let mut its = visit();
    let mut single = (*its.bench.actor.board.index).clone();
    single.states = None;
    let sole_id = *single
        .workers
        .iter()
        .find(|(_, info)| info.online && info.spaces.is_supported)
        .expect("an online space-capable worker")
        .0;
    for (&id, info) in single.workers.iter_mut() {
        info.online = id == sole_id;
    }
    let sole_name = single.state.device_name(sole_id);
    its.told(single.clone());
    its.heard.clear();
    its.ask(json!({"ask": "open_space_form"}));
    let open = its.last_space_form();
    assert_eq!(open["device"], json!(sole_id));
    assert_eq!(open["error"], Value::Null);

    single.workers.get_mut(&sole_id).unwrap().online = false;
    its.told(single);
    let offline = its.last_space_form();
    assert_eq!(offline["can_pick_device"], false);
    assert_eq!(offline["can_submit"], false);
    let err = offline["error"].as_str().expect("offline device error");
    assert!(
        err.to_lowercase().contains(&sole_name.to_lowercase()),
        "{err}"
    );
    assert!(!err.contains("Pick another device"), "{err}");
    assert!(!err.contains("Give it a name"), "{err}");
    assert!(
        !offline["runs_directly_on"]
            .as_str()
            .unwrap()
            .contains(&sole_name),
        "{}",
        offline["runs_directly_on"]
    );

    let mut its = visit();
    let mut multi = (*its.bench.actor.board.index).clone();
    multi.states = None;
    let online_ids: Vec<DeviceId> = multi
        .workers
        .iter()
        .filter(|(_, info)| info.online && info.spaces.is_supported)
        .map(|(&id, _)| id)
        .collect();
    if online_ids.len() < 2 {
        let other = DeviceId::made_at(42_001);
        let template = multi.workers[&online_ids[0]].clone();
        multi.state.devices.insert(
            other,
            meh_link::shared::Device::new(
                "backup-mac".into(),
                meh_link::pairing::DeviceKind::Computer,
                meh_link::keys::DeviceKey::generate().public(),
            ),
        );
        multi.workers.insert(
            other,
            meh_link::api::WorkerInfo {
                online: true,
                ..template
            },
        );
    }
    its.told(multi.clone());
    its.heard.clear();
    its.ask(json!({"ask": "open_space_form"}));
    let picked: DeviceId = serde_json::from_value(its.last_space_form()["device"].clone()).unwrap();
    multi.workers.get_mut(&picked).unwrap().online = false;
    its.told(multi);
    let switched = its.last_space_form();
    assert_eq!(switched["can_pick_device"], true);
    assert_eq!(switched["can_submit"], false);
    let err = switched["error"]
        .as_str()
        .expect("pick another device error");
    assert!(err.contains("Pick another device"), "{err}");
    assert!(
        switched["runs_directly_on"]
            .as_str()
            .unwrap()
            .contains("Pick an online device"),
        "{}",
        switched["runs_directly_on"]
    );
}

#[test]
fn space_form_closes_on_suspend_and_reflects_operate_scope_and_device_group_changes() {
    let mut its = visit();
    its.ask(json!({"ask": "open_space_form"}));
    its.ask(json!({"ask": "update_space_form", "name": "Studio"}));
    let picked_device: DeviceId =
        serde_json::from_value(its.last_space_form()["device"].clone()).unwrap();

    let mut index = (*its.bench.actor.board.index).clone();
    index.state.devices.get_mut(&picked_device).unwrap().group = Some("Lab".into());
    its.told(index);
    let form = its.last_space_form();
    assert_eq!(form["group"], "Lab");
    assert_eq!(form["group_locked"], true);

    let own = its.bench.actor.own().unwrap();
    let mut restricted = (*its.bench.actor.board.index).clone();
    let device = restricted.state.devices.get_mut(&own).unwrap();
    device.kind = meh_link::pairing::DeviceKind::Phone;
    device.may = Some(["read".to_owned()].into());
    its.told(restricted);
    let form = its.last_space_form();
    assert_eq!(form["can_submit"], false);
    assert!(
        form["error"]
            .as_str()
            .unwrap()
            .contains("isn't allowed for this device")
    );
    assert!(
        its.found("new space")
            .iter()
            .all(|row| row["place"]["type"] != "new_space")
    );

    its.heard.clear();
    its.bench.actor.told(Told::Suspended);
    its.draws();
    assert_eq!(its.last_space_form(), Value::Null);
}

#[test]
fn space_form_linked_projects_discloses_search_past_eight_and_tracks_label() {
    let mut its = visit();
    its.ask(json!({"ask": "open_space_form"}));
    let few = its.last_space_form();
    let initial_count = few["linked_projects"].as_array().unwrap().len();
    assert!(initial_count <= 8);
    assert_eq!(few["search_linked_projects"], false);
    assert_eq!(few["search_devices"], false);
    assert_eq!(few["search_groups"], false);
    assert_eq!(few["linked_projects_label"], "Link projects");

    let mut many = (*its.bench.actor.board.index).clone();
    many.states = None;
    let mut p42 = None;
    let mut p99 = None;
    for n in 1..=100u64 {
        let id = ProjectId::made_at(500_000 + n);
        if n == 42 {
            p42 = Some(id);
        }
        if n == 99 {
            p99 = Some(id);
        }
        many.state.projects.insert(
            id,
            meh_link::shared::Project {
                name: format!("project-{n:03}"),
                ..meh_link::shared::Project::default()
            },
        );
    }
    let template_worker = many
        .workers
        .values()
        .find(|info| info.online && info.spaces.is_supported)
        .expect("online space worker")
        .clone();
    for n in 1..=10u64 {
        let dev = DeviceId::made_at(550_000 + n);
        many.state.devices.insert(
            dev,
            meh_link::shared::Device::new(
                format!("worker-{n:02}"),
                meh_link::pairing::DeviceKind::Computer,
                meh_link::keys::DeviceKey::generate().public(),
            ),
        );
        many.workers.insert(dev, template_worker.clone());
    }
    for n in 1..=8u64 {
        many.state.projects.insert(
            ProjectId::made_at(560_000 + n),
            meh_link::shared::Project {
                name: format!("grouped-{n:02}"),
                group: Some(format!("Group {n:02}")),
                ..meh_link::shared::Project::default()
            },
        );
    }
    its.told(many);
    let form = its.last_space_form();
    assert!(form["linked_projects"].as_array().unwrap().len() >= 100);
    assert_eq!(form["search_linked_projects"], true);
    assert_eq!(form["search_devices"], true);
    assert_eq!(form["search_groups"], true);
    assert_eq!(form["linked_projects_label"], "Link projects");

    let p42 = p42.unwrap();
    let p99 = p99.unwrap();
    its.ask(json!({"ask": "update_space_form", "toggle_project": p42}));
    assert_eq!(its.last_space_form()["linked_projects_label"], "1 project");

    its.ask(json!({"ask": "update_space_form", "toggle_project": p99}));
    assert_eq!(its.last_space_form()["linked_projects_label"], "2 projects");

    its.ask(json!({"ask": "update_space_form", "toggle_project": p42}));
    its.ask(json!({"ask": "update_space_form", "toggle_project": p99}));
    assert_eq!(
        its.last_space_form()["linked_projects_label"],
        "Link projects"
    );
}
