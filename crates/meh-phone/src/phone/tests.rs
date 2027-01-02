use super::*;
use crate::{draft_migration, panel::overview::is_only_for_a_computer};
use meh_client::{
    empty_states::{Moment, say},
    link::needs_a_newer_mehd,
    local::LocalStore,
    outbox::{self, Outbox},
    views::{CHANGE, FILE},
};
use meh_client_mock::{Pacing, Scenario};
use meh_link::{
    api::{
        Index, LastHere, News, OnScreen, Why,
        profiles::{AgentSignIn as Listed, AgentSignInIs},
        updates::{UpdateState, Updating},
    },
    habitat::SandboxAvailability,
    tls::GatewayCertificate,
};
use meh_proto::{
    content::Block,
    id::{MessageId, ProjectId, QuestionId},
    thread::{Summary, WaitsForYou},
};
use meh_telemetry::Uuid;
use meh_testing::PatchSummary as _;
use std::{
    path::Path,
    sync::mpsc::{Receiver, channel},
};

struct Trial {
    phone: Phone,
    heard: Receiver<String>,
    home: meh_testing::TestDir,
}

fn trial() -> Trial {
    trial_in(meh_testing::TestDir::new())
}

fn trial_in(home: meh_testing::TestDir) -> Trial {
    let (ear, heard) = channel();
    let ear = std::sync::Mutex::new(ear);
    let phone = Phone::start(
        home.clone(),
        Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said)))),
        Arc::new(|_, _| {}),
    )
    .expect("the phone starts");
    Trial { phone, heard, home }
}

impl Trial {
    fn hear(&self, kind: &str) -> Value {
        loop {
            let said = meh_testing::next_from(&self.heard);
            let said: Value = serde_json::from_str(&said).expect("JSON");
            if said["heard"] == kind {
                return said;
            }
        }
    }

    fn answer_to(&self, asked: Value) -> Value {
        self.phone.ask(&asked.to_string());
        loop {
            let said = self.hear("reply");
            if said["id"] == asked["request_id"] {
                return said;
            }
        }
    }
}

#[test]
fn asking_for_the_fence_leaves_it_where_it_is() {
    let Trial { phone, .. } = trial();
    let first = phone.fence();
    assert_eq!(phone.fence(), first);
    let raised = phone.raise_fence();
    assert_ne!(raised, first);
    assert_eq!(phone.fence(), raised);
}

#[test]
fn a_new_phone_is_unpaired() {
    let trial = trial();
    let said = trial.hear("standing");
    assert_eq!(said["standing"], json!({"type": "unpaired"}));
    assert_eq!(said["gateway"], Value::Null);
}

#[test]
fn what_an_older_app_kept_of_folded_projects_goes() {
    let home = meh_testing::TestDir::new();
    let older = home.join("folded.json");
    std::fs::write(&older, "[]").expect("it's written");
    let _trial = trial_in(home);
    assert!(!older.exists());
}

#[test]
fn asking_before_pairing_says_why() {
    let trial = trial();
    let said = trial.answer_to(json!({"request_id": 1, "ask": "close"}));
    assert_eq!(said["error"], "This phone isn't paired with a gateway yet");
}

#[test]
fn the_theme_can_change_before_pairing() {
    let trial = trial();
    let said =
        trial.answer_to(json!({"request_id": 2, "ask": "theme", "theme": "nord", "dark": false}));
    assert_eq!(said["ok"], Value::Null);
    assert_eq!(said["error"], Value::Null);
}

#[test]
fn an_odd_ask_is_answered() {
    let trial = trial();
    let said = trial.answer_to(json!({"request_id": 3, "ask": "fly"}));
    let error = said["error"].as_str().expect("an error");
    assert!(error.starts_with("the app asked something odd"), "{error}");
}

#[test]
fn pairing_says_what_to_paste() {
    let trial = trial();
    let said = trial.answer_to(
        json!({"request_id": 4, "ask": "pair", "link": "K7Q4M2", "name": "phone", "model": ""}),
    );
    assert_eq!(
        said["error"],
        "Paste the link from Add device on your computer"
    );
    let said = trial.answer_to(json!({
        "request_id": 5, "ask": "pair", "link": "https://127.0.0.1:7480/", "code": "abc", "name": "phone", "model": ""
    }));
    assert_eq!(
        said["error"],
        "A code is six letters and numbers, such as K7Q4M2"
    );
}

#[test]
fn pairing_with_nothing_there_says_where_it_looked() {
    let trial = trial();
    let said = trial.answer_to(json!({
        "request_id": 6, "ask": "pair", "link": "https://127.0.0.1:9/#K7Q4M2", "name": "phone", "model": ""
    }));
    let error = said["error"].as_str().expect("an error");
    assert!(error.starts_with("Can't reach "), "{error}");
    assert!(!trial.home.join("paired.json").exists());
}

struct Bench {
    actor: Actor,
    done: UnboundedReceiver<Done>,
    happened: UnboundedReceiver<Happened>,
    came: UnboundedReceiver<Came>,
    heard: Receiver<String>,
    token: String,
    home: meh_testing::TestDir,
    _runtime: tokio::runtime::Runtime,
}

const NOBODY_LISTENS: &str = "127.0.0.1:9";

fn just_paired() -> Bench {
    let home = meh_testing::TestDir::new();
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let (ear, heard) = channel();
    let ear = std::sync::Mutex::new(ear);
    let ear: Ear = Arc::new(move |said| drop(ear.lock().map(|ear| ear.send(said))));
    let certificate = GatewayCertificate::generate()
        .expect("a certificate")
        .fingerprint();
    let key = DeviceKey::generate();
    let paired: Paired = serde_json::from_value(json!({
        "device": DeviceId::made_at(1), "gateway": DeviceId::made_at(1),
        "gateway_key": key.public(), "gateway_name": "gateway",
        "addresses": [NOBODY_LISTENS], "certificate": STANDARD.encode(certificate),
    }))
    .expect("paired");
    let link = Link::new(paired, key, runtime.handle().clone()).expect("a link");
    let mut stores = paired::stores_in(&home).unwrap();
    stores.local = LocalStore::memory();
    let eye: Eye = Arc::new(|_, _| {});
    let (ears, runs) = ((ear, eye), runtime.handle().clone());
    let screens = Screens::default();
    let (mut actor, outcomes) = Actor::new(home.clone(), ears, runs, stores, screens);
    actor.news = Some(link.follow());
    actor.board.connects(link);
    actor.board.hears(News::All {
        index: Box::default(),
    });
    (actor.standing, actor.has_synced) = (Standing::Online, true);
    let mut bench = Bench {
        actor,
        done: outcomes.done,
        happened: outcomes.happened,
        came: outcomes.came,
        heard,
        token: String::new(),
        home,
        _runtime: runtime,
    };
    bench.actor.tell_lock();
    bench
}

fn bench() -> Bench {
    let bench = just_paired();
    bench.heard();
    bench
}

impl Bench {
    fn thread(&mut self, question: Option<QuestionId>) -> ThreadId {
        let thread = ThreadId::made_at(now_ms());
        let project = ProjectId::made_at(1);
        let summary = json!({
            "seq": 1, "title": "Fix the login", "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "opus", "effort": null}, "parent": null, "running": false,
            "question": question, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null,
            "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
        });
        let listed = meh_link::api::Listed::new(
            DeviceId::made_at(1),
            project,
            serde_json::from_value(summary).expect("a summary"),
        );
        self.actor
            .board
            .index
            .beneath(|index| index.threads.insert(thread, listed));
        thread
    }

    fn show(&mut self, thread: ThreadId) {
        self.show_with(thread, &json!([]));
    }

    fn show_with(&mut self, thread: ThreadId, content: &Value) -> MessageId {
        let id = MessageId::made_at(3);
        let summary = self.actor.board.index.threads[&thread].summary.clone();
        let event = serde_json::from_value(json!({
            "seq": 1, "at_ms": 1, "kind": "user_message", "id": id,
            "content": content, "device": self.actor.own(),
        }));
        let mut copy = meh_client::thread_cache::Copy::starting(summary);
        copy.events.push(event.expect("an event"));
        self.actor.copies.open(thread).1.closes(Some(copy));
        self.actor.page.open(&self.actor.board, thread, None);
        self.is_ready();
        id
    }

    fn is_ready(&mut self) {
        self.actor.page.set_up(
            &self.actor.board,
            around(ThemePalette::of(Theme::System, true)),
        );
        self.heard();
        let ready = json!({"ask": "page_said", "said": {"call": "ready"}});
        self.ask(ready);
        let start = self.last_told("start");
        self.token = start["token"].as_str().expect("a token").into();
    }

    fn ask(&mut self, ask: Value) {
        let mut ask = ask;
        ask["request_id"] = json!(1);
        if ask["ask"] == "draft" && ask["set"].is_null() {
            ask["set"] = json!(self.actor.writing.set());
        }
        self.actor.ask(serde_json::from_value(ask).expect("an ask"));
        self.actor.settle();
    }

    fn heard(&self) -> Vec<Value> {
        let heard = self.heard.try_iter();
        heard
            .map(|said| serde_json::from_str(&said).expect("JSON"))
            .collect()
    }

    fn typed(&self, key: &str) -> Option<&str> {
        let text = self.actor.board.drafts().text(&Of::keyed(key)?);
        (!text.is_empty()).then_some(text)
    }

    fn on_disk(&self, key: &str) -> Option<String> {
        self.actor.board.drafts().flush();
        let older = || Ok(Vec::new());
        let folder = drafts::folder(&self.home);
        let drafts = drafts::Drafts::open(&folder, older, [], now_ms()).unwrap();
        let text = drafts.text(&Of::keyed(key)?);
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn attach(&mut self, key: &str, name: &str, bytes: &[u8]) -> Value {
        let (of, bytes) = (Of::keyed(key).expect("a key"), bytes.to_vec());
        let keeper = self.actor.board.drafts().keeper();
        let kept = keeper.keep(name, Brings::Bytes(bytes), now_ms());
        let generation = self.actor.draft_generations.get(&of).copied().unwrap_or(0);
        self.actor
            .finished(Done::Attached(None, of, generation, kept));
        let told = self.heard().pop().expect("it's told");
        assert_eq!(
            (&told["heard"], &told["key"]),
            (&json!("attached"), &json!(key))
        );
        told["attached"].clone()
    }

    fn say(&mut self, thread: ThreadId, text: &str) {
        let draft = json!({"ask": "draft", "key": thread, "text": text});
        self.ask(draft);
        self.ask(json!({"ask": "say", "thread": thread, "text": text}));
    }

    fn last_told(&self, what: &str) -> Value {
        let heard = self.heard().into_iter();
        let mut told = heard.filter_map(|said| {
            let told = said["js"].as_str()?.strip_prefix("meh.hear(")?;
            serde_json::from_str::<Value>(told.strip_suffix(')')?).ok()
        });
        told.rfind(|told| told["tell"] == what).expect("it's told")
    }

    fn gateway(&self) -> DeviceId {
        let link = self.actor.board.link.as_ref();
        link.expect("a link").paired().gateway
    }

    fn can_start(&mut self) -> ProjectId {
        let (own, project) = (self.gateway(), ProjectId::made_at(1));
        let profile = meh_proto::id::ProfileId::made_at(1);
        let info = json!({"online": true, "projects": [project], "profiles": [profile]});
        let shared = json!({
            "name": "Claude", "harness": "claude_code",
            "account": {"type": "subscription", "email": null, "plan": null},
        });
        let device =
            json!({"name": "atlas", "kind": "computer", "key": DeviceKey::generate().public()});
        self.actor.board.index.beneath(|index| {
            let worker = serde_json::from_value(info).expect("a worker");
            index.workers.insert(own, worker);
            let state = &mut index.state;
            let named = serde_json::from_value(json!({
                "name": "api", "remote": null, "setup": {}, "limits": {},
            }));
            state.projects.insert(project, named.expect("a project"));
            let shared = serde_json::from_value(shared).expect("a profile");
            state.profiles.insert(profile, shared);
            let device = serde_json::from_value(device).expect("a device");
            state.devices.insert(own, device);
        });
        project
    }

    fn trouble(&self) -> String {
        let heard = self.heard();
        let toasts = heard
            .iter()
            .rfind(|said| said["heard"] == "toasts")
            .expect("toasts");
        let last = toasts["toasts"]
            .as_array()
            .and_then(|all| all.last())
            .expect("a toast");
        let what = last["what"].as_str().expect("what");
        match last["more"].as_str() {
            Some(more) => format!("{what}: {more}"),
            None => what.to_owned(),
        }
    }
}

fn locked() -> (Bench, ThreadId, QuestionId) {
    let mut bench = bench();
    let question = QuestionId::made_at(5);
    let thread = bench.thread(Some(question));
    bench.show(thread);
    bench.ask(json!({"ask": "choose_lock", "on": true}));
    bench.ask(json!({"ask": "lock"}));
    bench.heard();
    (bench, thread, question)
}

#[test]
fn nothing_of_a_gateway_is_left_once_the_phone_leaves_it() {
    let paired = |bench: &Bench| {
        let link = bench.actor.board.link.as_ref().expect("a link");
        let mut other = link.paired().clone();
        other.gateway = DeviceId::made_at(999);
        Done::Paired(
            bench.actor.pairing_attempt,
            Ok(Box::new((other, DeviceKey::generate()))),
            None,
        )
    };
    let leaves: [fn(&mut Bench, Done); 4] = [
        |bench, paired| bench.actor.finished(paired),
        |bench, _| bench.actor.finished(Done::Forgot(None)),
        |bench, _| bench.actor.enter_mock(None, "typical", true),
        |bench, _| bench.actor.exit_mock(None),
    ];
    for (at, leave) in leaves.into_iter().enumerate() {
        let mut bench = bench();
        let question = QuestionId::made_at(1);
        let thread = bench.thread(Some(question));
        bench.show(thread);
        bench.ask(json!({
            "ask": "answer", "thread": thread, "question": question, "text": "Yes",
        }));
        assert!(bench.actor.board.answers().is_going(question), "{at}");
        let actor = &mut bench.actor;
        actor.notifications.shows(true, false);
        actor.outside.waits(FromOutside {
            id: None,
            thread,
            question: None,
            text: "Yes".into(),
        });
        let paired = paired(&bench);
        leave(&mut bench, paired);
        let actor = &mut bench.actor;
        assert_eq!(actor.page.thread(), None, "{at}");
        assert!(actor.notifications.history().is_none(), "{at}");
        assert!(actor.outside.waited().is_empty(), "{at}");
        assert_eq!(actor.outside.ended(question), None, "{at}");
        assert!(!actor.has_synced, "{at}");
    }
}

#[test]
fn a_message_you_edit_waits_also_when_the_app_was_closed_meanwhile() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    bench.say(thread, "One");
    let message = bench.last_told("sending")["messages"][0]["id"].clone();
    let about = |call: &str| json!({"call": call, "message": message});
    let is_held = |bench: &Bench| bench.last_told("sending")["messages"][0]["held"].clone();
    says(&mut bench, thread, about("beginEdit"));
    assert_eq!(is_held(&bench), true);
    says(&mut bench, thread, about("leaveEdit"));
    assert_eq!(is_held(&bench), false);

    says(&mut bench, thread, about("beginEdit"));
    bench.actor.board.finish_keeping();
    let left = Outbox::open(outbox::folder(&bench.home));
    let id = serde_json::from_value(message.clone()).expect("an ID");
    assert!(left.is_held(id), "it's on disk");

    let mut edit = about("editMessage");
    edit["text"] = "Two".into();
    says(&mut bench, thread, edit);
    let heard = bench.last_told("sending")["messages"][0].clone();
    assert_eq!(heard["held"], false);
    assert_eq!(heard["content"][0]["text"], "Two");
}

#[test]
fn the_page_hears_that_what_it_asked_for_didnt_get_through() {
    let mut bench = bench();
    let thread = bench.thread(None);
    let id = bench.show_with(thread, &json!([{"type": "text", "text": "One"}]));
    says(
        &mut bench,
        thread,
        json!({"call": "sendNow", "message": id}),
    );
    bench.happens();
    bench.page_comes();
    let settled = bench.last_told("settled");
    assert_eq!(settled["ended"], "refused");
    assert_eq!(settled["message"], json!(id));
}

#[test]
fn what_you_send_is_on_the_page_at_once_and_waits_without_an_answer() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    bench.say(thread, "One");
    assert_eq!(bench.typed(&thread.to_string()), None);
    let message = &bench.last_told("sending")["messages"][0];
    let is_on_its_way = json!({"text": "One", "not_sent": null});
    let text = &message["content"][0]["text"];
    assert_eq!(
        json!({"text": text, "not_sent": message["not_sent"]}),
        is_on_its_way
    );
    bench.happens();
    assert!(!bench.heard().iter().any(|said| said["heard"] == "toasts"));
    bench.actor.board.finish_keeping();
    let outbox = Outbox::open(outbox::folder(&bench.home));
    assert_eq!(outbox.waiting(bench.gateway()), 1, "it's on disk");
    assert_eq!(bench.actor.board.waiting(), 1);
}

#[test]
fn a_new_thread_is_there_at_once_and_its_words_come_back() {
    let mut bench = bench();
    let project = bench.can_start();
    let before = bench.actor.board.illustrations.drawing(0);
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
    bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
    let heard = bench.heard();
    let reply = heard.iter().find(|said| said["heard"] == "reply");
    assert_eq!(bench.typed("new"), None);
    assert_ne!(bench.actor.board.illustrations.drawing(0), before);
    let thread = heard.last().expect("a reply")["ok"].clone();
    assert!(reply.is_some() && thread.is_string(), "{heard:?}");
    let view = heard.iter().rfind(|said| said["heard"] == "view");
    let title = &view.expect("a view")["threads"][thread.as_str().expect("an ID")]["title"];
    assert_eq!(title, "Fix it");

    let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
    bench.is_ready();
    bench.ask(json!({"ask": "open", "thread": thread}));
    bench.flush();
    let load = bench.last_told("load");
    assert_eq!(load["sending"][0]["starts"], true, "{load}");
    let message = bench.actor.board.unsent(thread)[0].id;
    bench.isnt_going(message);
    says(
        &mut bench,
        thread,
        json!({"call": "takeBack", "message": message}),
    );
    assert_eq!(bench.typed("new"), Some("Fix it"));
    let over = json!({"heard": "start_over", "project": project});
    assert!(bench.heard().contains(&over));
    assert!(!bench.actor.board.index.threads.contains_key(&thread));
}

#[test]
fn an_expired_thread_continues_in_a_new_one_that_names_it() {
    let mut bench = bench();
    let project = bench.can_start();
    let old = bench.thread(None);
    bench.actor.board.index.beneath(|index| {
        index.threads.get_mut(&old).expect("it").target = project.into();
    });
    bench.ask(json!({"ask": "continue", "thread": old}));
    let typed = bench.typed("new").expect("a prompt");
    assert!(typed.contains(&meh_client::link_to(old)), "{typed}");
    let over = json!({"heard": "start_over", "project": project});
    assert!(bench.heard().contains(&over));
}

#[test]
fn a_model_that_isnt_there_is_refused_and_nothing_you_typed_or_chose_is_lost() {
    let mut bench = bench();
    let project = bench.can_start();
    let (own, lab) = (bench.gateway(), DeviceId::made_at(8));
    let profiles = &bench.actor.board.index.state.profiles;
    let of = *profiles.keys().next().expect("a profile");
    let signed_in = |bench: &mut Bench, is_there: bool| {
        bench.actor.board.index.beneath(|index| {
            let its = &mut index.workers.get_mut(&lab).expect("lab").agents;
            its.profiles = is_there.then_some(of).into_iter().collect();
        });
    };
    let models = json!({"said_by": [own, lab], "all": [
        {"id": "opus", "name": "Opus", "description": "", "efforts": [],
         "default_effort": null, "is_default": true},
        {"id": "early", "name": "Early", "description": "", "efforts": [],
         "default_effort": null, "is_default": false, "only_on": [lab]},
    ]});
    bench.actor.board.index.beneath(|index| {
        let (worker, device) = (
            index.workers[&own].clone(),
            index.state.devices[&own].clone(),
        );
        index.workers.insert(lab, worker);
        index.state.devices.insert(lab, device);
        let shared = index.state.projects.get_mut(&project).expect("api");
        shared.remote = Some("git@x:y.git".into());
        let models = serde_json::from_value(models).expect("models");
        index.models.insert(of, models);
    });
    signed_in(&mut bench, false);
    bench.ask(json!({"ask": "compose", "project": project}));
    bench.ask(json!({"ask": "pick", "pick": {"kind": "device"}}));
    let early = json!({"model": "early"});
    let pick = json!({"kind": "model", "profile": of, "choice": early});
    bench.ask(json!({"ask": "pick", "pick": pick}));
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
    bench.heard();
    let start = json!({"ask": "start", "project": project, "text": "Fix it"});
    bench.ask(start.clone());
    assert_eq!(bench.heard()[0]["error"], "Early isn't on atlas yet.");
    assert_eq!(bench.typed("new"), Some("Fix it"));

    signed_in(&mut bench, true);
    bench.ask(start);
    let heard = bench.heard();
    let thread = heard.last().expect("a reply")["ok"].clone();
    let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
    let choice = &bench.actor.board.index.threads[&thread].summary.choice;
    assert_eq!(json!(choice), early);
    bench.is_ready();
    bench.ask(json!({"ask": "open", "thread": thread}));
    let message = bench.actor.board.unsent(thread)[0].id;
    bench.isnt_going(message);
    let back = json!({"call": "takeBack", "message": message});
    says(&mut bench, thread, back);
    assert_eq!(bench.typed("new"), Some("Fix it"));
    bench.ask(json!({"ask": "compose", "project": project}));
    bench.heard();
    bench.flush();
    let heard = bench.heard();
    let start = heard.iter().find(|said| said["heard"] == "start");
    let title = &start.expect("choices")["title"];
    assert_eq!(title["said"], "api, Anywhere, Claude, Early");
}

#[test]
fn times_are_in_the_zone_the_phone_is_in() {
    let mut bench = bench();
    let afternoon_in_california = 1_797_635_760_000;
    let clock = || formatting::clock(afternoon_in_california);
    bench.ask(json!({"ask": "zone", "name": "America/Los_Angeles", "is_24_hour": true}));
    assert_eq!(clock(), "15:16");
    bench.ask(json!({"ask": "zone", "name": "America/Los_Angeles", "is_24_hour": false}));
    assert_eq!(clock(), "3:16 PM");
    let greeting = say(Moment::NewThread, afternoon_in_california);
    assert!(Moment::NewThread.lines(15).contains(&greeting));
    bench.ask(json!({"ask": "zone", "name": "Asia/Kathmandu", "is_24_hour": false}));
    assert_eq!(clock(), "5:01 AM");
    bench.ask(json!({"ask": "zone", "name": "Asia/Kathmandu", "is_24_hour": true}));
    assert_eq!(clock(), "05:01");
    bench.ask(json!({"ask": "zone", "name": "Nowhere/Land", "is_24_hour": true}));
    assert_eq!(clock(), "05:01", "a zone it doesn't know changes nothing");
}

#[test]
fn skills_come_from_the_gateway_for_a_new_thread_and_for_an_open_one() {
    let mut bench = bench();
    let project = bench.can_start();
    let thread = bench.thread(None);
    let own = bench.gateway();
    bench.actor.board.index.beneath(|index| {
        let info = index.workers[&own].clone();
        let its_worker = index.threads[&thread].worker;
        index.workers.insert(its_worker, info);
    });
    let starting = &bench.actor.starting;
    let new = starting.in_target(&bench.actor.board.index, project.into());
    assert!(
        new.whose_skills(project).is_some(),
        "a place and an account"
    );
    let says = Arc::<meh_client::link::stub_gateway::Says>::default();
    let within = bench._runtime.enter();
    bench.actor.board.connects(says.link());
    drop(within);
    let index = Box::new(bench.actor.board.index.clone());
    bench.actor.board.hears(News::All { index });
    for (of, asked) in [
        (json!({"project": project}), "GetProjectSkills"),
        (json!({"thread": thread}), "GetThreadSkills"),
    ] {
        says.holds(asked);
        let mut ask = of.clone();
        ask["ask"] = json!("skills");
        (ask["text"], ask["cursor"]) = (json!("$sh"), json!(3));
        bench.ask(ask.clone());
        let menu = &bench.heard()[0]["ok"];
        assert_eq!(menu["choices"], json!([]), "nobody has said yet");
        let there = json!({
            "skills": [{"name": "acme-skills:ship"}], "is_all": true,
            "commands": [{"name": "goal", "about": "Keep going", "hint": "<goal>",
                "suggestions": [{"text": "clear", "about": "Stop"}]}],
        });
        says.will_say_to(asked, Ok(there));
        while !bench.heard().contains(&json!({"heard": "skills"})) {
            bench.happens();
        }
        bench.ask(ask.clone());
        assert_eq!(
            bench.heard()[0]["ok"]["choices"][0]["written"],
            "$acme-skills:ship "
        );
        (ask["text"], ask["cursor"]) = (json!("/go"), json!(3));
        says.holds(asked);
        bench.ask(ask.clone());
        let menu = &bench.heard()[0]["ok"];
        assert_eq!(menu["choices"][0]["written"], "/goal ");
        (ask["text"], ask["cursor"]) = (json!("/goal "), json!(6));
        bench.ask(ask.clone());
        let menu = &bench.heard()[0]["ok"];
        let usage = json!({"text": "/goal <goal>", "about": "Keep going"});
        assert_eq!((&menu["usage"], &menu["likely"]), (&usage, &Value::Null));
        assert_eq!(menu["choices"][0]["written"], "clear");
        (ask["text"], ask["cursor"]) = (json!("ship"), json!(4));
        bench.ask(ask);
        assert_eq!(bench.heard()[0]["ok"], Value::Null);
    }
}

#[test]
fn a_new_thread_starts_and_asks_for_the_sign_in_it_waits_for() {
    let mut bench = bench();
    let project = bench.can_start();
    let own = bench.gateway();
    bench.ask(json!({"ask": "compose", "project": project}));
    let signed_out = |bench: &mut Bench, account: Option<Value>| {
        bench.actor.board.index.beneath(|index| {
            let its = &mut index.workers.get_mut(&own).expect("atlas").agents;
            its.profiles.clear();
            its.own_sign_ins = Some(BTreeMap::new());
            let profile = index.state.profiles.values_mut().next();
            if let Some(account) = account {
                profile.expect("a profile").account =
                    serde_json::from_value(account).expect("an account");
            }
        });
    };
    let start = json!({"ask": "start", "project": project, "text": "Fix it"});
    signed_out(&mut bench, None);
    bench.heard();
    bench.ask(start.clone());
    let heard = bench.heard();
    let sheet = heard.iter().find(|said| said["heard"] == "sign_in");
    assert_eq!(sheet.expect("the sheet")["device"], json!(own));
    let reply = heard.iter().find(|said| said["heard"] == "reply");
    assert!(reply.expect("a reply")["ok"].is_string(), "{heard:?}");
    assert_eq!(bench.actor.board.index.threads.len(), 1);

    assert_eq!(sheet.expect("the sheet")["habitat"], "worktree");

    let (first, lab) = (DeviceId::made_at(0), DeviceId::made_at(8));
    bench.actor.board.index.beneath(|index| {
        index.state.habitat = HabitatKind::Sandbox;
        index.state.projects.get_mut(&project).expect("api").remote =
            Some("git@github.com:acme/api.git".into());
        let (info, device) = (
            index.workers[&own].clone(),
            index.state.devices[&own].clone(),
        );
        for id in [first, lab] {
            index.workers.insert(id, info.clone());
            index.state.devices.insert(id, device.clone());
        }
        index.workers.get_mut(&own).expect("atlas").online = false;
        index.workers.get_mut(&first).expect("first").online = false;
        for info in index.workers.values_mut() {
            info.habitats.sandboxes = Some(SandboxAvailability::Ready);
        }
    });
    bench.ask(json!({"ask": "compose", "project": project}));
    bench.ask(json!({"ask": "pick", "pick": {"kind": "device"}}));
    bench.heard();
    bench.ask(start.clone());
    let heard = bench.heard();
    let sheet = heard.iter().find(|said| said["heard"] == "sign_in");
    let sheet = sheet.expect("the sheet");
    assert_eq!(sheet["device"], json!(lab), "where it goes");
    assert_eq!(sheet["habitat"], "sandbox", "and how it runs there");
    bench.actor.board.index.beneath(|index| {
        index.state.habitat = HabitatKind::Worktree;
        index.workers.retain(|id, _| *id == own);
        index.workers.get_mut(&own).expect("atlas").online = true;
    });

    bench.ask(json!({"ask": "draft", "key": "new", "text": "Fix it"}));
    let on_device = json!({"type": "on_device", "way": "bedrock"});
    signed_out(&mut bench, Some(on_device));
    bench.heard();
    bench.ask(start);
    let heard = bench.heard();
    let reply = heard.last().expect("a reply");
    assert_eq!(reply["error"], "Claude isn't signed in on atlas.");
    assert!(!heard.iter().any(|said| said["heard"] == "sign_in"));
    assert_eq!(bench.typed("new"), Some("Fix it"));
    assert_eq!(bench.actor.board.index.threads.len(), 2);
}

#[test]
fn a_new_thread_whose_project_is_gone_says_it_isnt_there() {
    let mut bench = bench();
    let project = bench.can_start();
    bench.ask(json!({"ask": "start", "project": project, "text": "Fix it"}));
    let heard = bench.heard();
    let thread = heard.last().expect("a reply")["ok"].clone();
    bench.ask(json!({"ask": "open", "thread": thread}));
    bench.flush();
    bench.heard();
    let index = &mut bench.actor.board.index;
    index.beneath(|index| {
        index.state.projects.remove(&project);
        index.threads.clear();
    });
    bench.flush();
    let gone = json!({"heard": "waiting", "thread": thread, "waiting": "gone"});
    assert_eq!(
        bench.heard().iter().filter(|said| **said == gone).count(),
        1
    );
    bench.flush();
    assert!(!bench.heard().contains(&gone), "it's said once");
}

#[test]
fn the_sidebar_isnt_built_again_just_because_something_waits() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    bench.say(thread, "One");
    while !bench.actor.dirty {
        bench.happens();
    }
    assert!(bench.actor.dirty, "it was tried");
    bench.flush();
    bench.happens();
    assert!(!bench.actor.dirty);
}

#[test]
fn it_keeps_the_gateways_answer_about_reports_until_it_forgets_the_gateway() {
    let mut bench = bench();
    let kept = bench.home.join("diagnostics.json");
    let shares = |share| {
        let mut state = meh_link::shared::State::default();
        state.diagnostics.share = Some(share);
        state.install = Some(Uuid::from_u128(7));
        Told::News(News::State {
            state: Box::new(state),
            questions: vec![],
            may_answer: Default::default(),
            views: None,
        })
    };
    for share in [true, false] {
        bench.actor.told(shares(share));
        let saved = std::fs::read(&kept).expect("it's kept");
        let saved: Value = serde_json::from_slice(&saved).expect("JSON");
        assert_eq!(saved["share"], share);
        assert_eq!(saved["install"], Uuid::from_u128(7).to_string());
    }
    bench.actor.finished(Done::Forgot(None));
    assert!(!kept.exists());
}

#[test]
fn its_back_before_the_list_comes_if_it_has_one() {
    let mut bench = bench();
    let comes_back = |bench: &mut Bench| {
        bench.actor.told(Told::Offline("nothing answered".into()));
        assert!(matches!(bench.actor.standing, Standing::Offline(_)));
        bench.actor.told(Told::Reached);
    };
    comes_back(&mut bench);
    assert!(bench.actor.standing == Standing::Online);
    bench.actor.board.starts_over();
    comes_back(&mut bench);
    assert!(bench.actor.standing == Standing::Connecting);
}

#[test]
fn a_gateway_that_updates_isnt_told_as_out_of_reach() {
    let mut bench = bench();
    let link = bench.actor.board.link.as_ref();
    let gateway = link.expect("it's paired").paired().gateway;
    let updates = |bench: &mut Bench, is: Updating| {
        let update = UpdateState {
            is,
            ..UpdateState::default()
        };
        let index = &mut bench.actor.board.index;
        index.beneath(|index| index.updates = Some([(gateway, update)].into()));
    };
    let standing = |bench: &Bench| {
        let mut heard = bench.heard().into_iter();
        let said = heard.rfind(|said| said["heard"] == "standing");
        let said = said.expect("how it stands");
        assert_eq!(said["standing"]["type"], "offline");
        ["trouble", "is_updating", "why"].map(|what| said["standing"][what].clone())
    };
    let version = "0.4.4".into();
    updates(&mut bench, Updating::Restarting { version });
    bench.actor.told(Told::Offline("nothing answered".into()));
    let updating = [json!("Updating gateway"), json!(true), Value::Null];
    assert_eq!(standing(&bench), updating);

    updates(&mut bench, Updating::default());
    bench.actor.settle();
    let why = json!("Nothing answered.");
    let out_of_reach = [json!("Can't reach gateway"), json!(false), why];
    assert_eq!(standing(&bench), out_of_reach);
    bench.actor.settle();
    assert!(!bench.heard().iter().any(|said| said["heard"] == "standing"));
}

#[test]
fn a_blocked_phone_stays_covered_keeps_copies_and_recovers_when_unblocked() {
    let mut bench = bench();
    let thread = bench.thread(None);
    let summary = bench.actor.board.index.threads[&thread].summary.clone();
    let mut copy = meh_client::thread_cache::Copy::starting(summary);
    copy.events.push(meh_proto::event::Event {
        seq: 1,
        at_ms: 1,
        kind: meh_proto::event::EventKind::note("For its eyes only".to_owned()),
    });
    bench.actor.copies.open(thread).1.closes(Some(copy));
    assert!(bench.actor.copies.open(thread).0.is_some());
    bench.actor.told(Told::Suspended);
    assert!(bench.actor.copies.open(thread).0.is_some());
    let heard = bench.heard();
    let said = heard.iter().rfind(|said| said["heard"] == "standing");
    let said = said.expect("how it stands");
    assert_eq!(said["standing"]["type"], "suspended");
    assert_eq!(said["access_revoked"], "blocked");
    bench.actor.told(Told::Offline("no internet".into()));
    assert_eq!(bench.actor.shut_out.get(), Some(AccessRevoked::Blocked));
    bench.actor.flush();
    assert!(
        !bench.heard().iter().any(|said| said["heard"] == "view"),
        "cached views stay hidden while blocked"
    );
    bench.actor.told(Told::Reached);
    assert_eq!(bench.actor.shut_out.get(), None);
    assert!(bench.actor.standing == Standing::Online, "it was unblocked");
}

#[test]
fn cancelling_a_pairing_ignores_late_completion_and_keeps_data() {
    let mut bench = bench();
    let original = bench.actor.board.link.as_ref().unwrap().paired().clone();
    paired::keeps(&bench.home, &original);
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Keep me"}));
    bench.actor.told(Told::Suspended);
    bench.actor.pairing_attempt += 1;
    let stale_attempt = bench.actor.pairing_attempt;
    bench.ask(json!({"ask": "cancel_pair"}));
    let other_key = DeviceKey::generate();
    let other_paired = Paired {
        device: DeviceId::made_at(99),
        gateway: DeviceId::made_at(100),
        gateway_key: DeviceKey::generate().public(),
        gateway_name: "other".into(),
        addresses: vec!["127.0.0.1:9".into()],
        certificate: meh_link::pairing::Bytes(vec![9]),
    };
    bench.actor.finished(Done::Paired(
        stale_attempt,
        Ok(Box::new((other_paired, other_key))),
        Some(42),
    ));
    assert_eq!(bench.actor.shut_out.get(), Some(AccessRevoked::Blocked));
    assert_eq!(bench.actor.board.drafts().text(&Of::New), "Keep me");
    assert_eq!(
        paired::kept_in(&bench.home).unwrap().gateway,
        original.gateway
    );

    bench.heard();
    bench.actor.finished(Done::Paired(
        stale_attempt,
        Err("unreachable".into()),
        Some(43),
    ));
    let replies = bench.heard();
    let cancelled = replies
        .iter()
        .find(|said| said["heard"] == "reply" && said["id"] == 43)
        .expect("cancelled failure reply");
    assert_eq!(cancelled["error"], "Pairing was cancelled");
}

#[test]
fn drafts_notes_and_attachments_still_save_while_blocked_or_removed() {
    let mut bench = bench();
    let thread = bench.thread(None);
    let key = thread.to_string();
    bench.ask(json!({"ask": "draft", "key": &key, "text": "Before block"}));

    bench.actor.told(Told::Suspended);
    assert_eq!(bench.actor.shut_out.get(), Some(AccessRevoked::Blocked));
    bench.heard();

    bench.ask(json!({"ask": "draft", "key": &key, "text": "Typed right before block"}));
    bench.ask(json!({"ask": "write_note", "thread": thread, "text": "Keep this note"}));
    let file = bench.home.join("note.txt");
    std::fs::write(&file, b"hello").unwrap();
    bench.ask(json!({
        "id": 90,
        "ask": "attach",
        "key": &key,
        "path": file.display().to_string(),
        "name": "note.txt",
        "set": 1,
    }));
    assert!(
        !bench
            .heard()
            .iter()
            .any(|said| said["heard"] == "reply" && said["id"] == 90 && said["error"].is_string()),
        "attach must pass the shut-out gate"
    );
    let kept = bench.actor.board.drafts().keeper().keep(
        "note.txt",
        Brings::Bytes(b"hello".to_vec()),
        now_ms(),
    );
    bench
        .actor
        .finished(Done::Attached(Some(90), Of::Thread(thread), 0, kept));
    let attached = bench.actor.board.drafts().attached(&Of::Thread(thread));
    assert_eq!(attached.len(), 1);
    let attached_id = attached[0].id;
    assert_eq!(
        bench.actor.board.drafts().text(&Of::Thread(thread)),
        "Typed right before block"
    );
    assert_eq!(
        bench.actor.board.drafts().text(&Of::note(thread)),
        "Keep this note"
    );
    assert!(
        !bench.heard().iter().any(|said| said["heard"] == "attached"),
        "attachment events stay hidden while blocked"
    );

    bench.actor.told(Told::Refused("removed".into()));
    assert_eq!(bench.actor.shut_out.get(), Some(AccessRevoked::Removed));
    bench.ask(json!({"ask": "detach", "key": &key, "file": attached_id}));
    assert!(
        bench
            .actor
            .board
            .drafts()
            .attached(&Of::Thread(thread))
            .is_empty()
    );
    bench.ask(json!({"ask": "draft", "key": &key, "text": "Saved while removed"}));

    bench.actor.told(Told::Reached);
    assert_eq!(bench.actor.shut_out.get(), None);
    assert_eq!(
        bench.actor.board.drafts().text(&Of::Thread(thread)),
        "Saved while removed"
    );
    assert_eq!(
        bench.actor.board.drafts().text(&Of::note(thread)),
        "Keep this note"
    );
}

#[test]
fn exports_wait_while_blocked_and_push_registration_clears_on_gateway_switch() {
    let mut bench = bench();
    let original = bench.actor.board.link.as_ref().unwrap().paired().clone();
    paired::keeps(&bench.home, &original);
    let registration = meh_link::api::notifications::PushRegistration {
        token: "old-token".into(),
        pass: "old-pass".into(),
        key: meh_link::push::PushKeyPair::generate().public(),
        sandbox: false,
        knows_spaces: false,
    };
    bench
        .actor
        .notifications
        .registers(&bench.actor.board, Some(registration));

    bench.actor.told(Told::Suspended);
    bench.heard();
    let saved = bench.actor.savings.a_folder().join("report.txt");
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    std::fs::write(&saved, b"secret").unwrap();
    bench
        .actor
        .finished(Done::KeptBlock(bench.actor.gateway_generation, Ok(saved)));
    assert!(
        !bench.heard().iter().any(|said| said["heard"] == "save"),
        "exports stay withheld while blocked"
    );

    bench.actor.pairing_attempt += 1;
    let attempt = bench.actor.pairing_attempt;
    let other_paired = Paired {
        device: DeviceId::made_at(77),
        gateway: DeviceId::made_at(88),
        gateway_key: DeviceKey::generate().public(),
        gateway_name: "other".into(),
        addresses: vec!["127.0.0.1:9".into()],
        certificate: meh_link::pairing::Bytes(vec![7]),
    };
    bench.actor.finished(Done::Paired(
        attempt,
        Ok(Box::new((other_paired, DeviceKey::generate()))),
        Some(9),
    ));
    assert!(
        !bench.heard().iter().any(|said| said["heard"] == "save"),
        "exports from the old gateway are dropped on switch"
    );
    assert!(
        !bench.actor.notifications.has_push(),
        "old gateway push registration is cleared on switch"
    );
    bench.actor.notifications.is_back(&bench.actor.board);
}

#[test]
fn pairing_with_same_gateway_keeps_data_and_different_gateway_erases_it() {
    let mut bench = bench();
    let original = bench.actor.board.link.as_ref().unwrap().paired().clone();
    paired::keeps(&bench.home, &original);
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Unsent draft"}));
    let saved_dir = bench.actor.savings.a_folder();
    std::fs::create_dir_all(&saved_dir).unwrap();
    std::fs::write(saved_dir.join("file.txt"), b"hello").unwrap();

    bench.actor.told(Told::Refused("removed".into()));
    assert_eq!(bench.actor.shut_out.get(), Some(AccessRevoked::Removed));
    assert_eq!(bench.actor.board.drafts().text(&Of::New), "Unsent draft");

    bench.actor.pairing_attempt += 1;
    let same_attempt = bench.actor.pairing_attempt;
    let same_paired = Paired {
        device: DeviceId::made_at(55),
        ..original.clone()
    };
    bench.actor.finished(Done::Paired(
        same_attempt,
        Ok(Box::new((same_paired, DeviceKey::generate()))),
        Some(1),
    ));
    assert_eq!(bench.actor.shut_out.get(), None);
    assert_eq!(bench.actor.board.drafts().text(&Of::New), "Unsent draft");
    assert!(saved_dir.exists());

    bench.actor.pairing_attempt += 1;
    let other_attempt = bench.actor.pairing_attempt;
    let other_paired = Paired {
        device: DeviceId::made_at(77),
        gateway: DeviceId::made_at(88),
        gateway_key: DeviceKey::generate().public(),
        gateway_name: "other".into(),
        addresses: vec!["127.0.0.1:9".into()],
        certificate: meh_link::pairing::Bytes(vec![7]),
    };
    bench.heard();
    bench.actor.finished(Done::Paired(
        other_attempt,
        Ok(Box::new((other_paired, DeviceKey::generate()))),
        Some(2),
    ));
    assert_eq!(bench.actor.board.drafts().text(&Of::New), "");
    assert!(!saved_dir.exists());
    assert!(
        bench
            .heard()
            .iter()
            .any(|said| said["heard"] == "left_gateway")
    );
}

#[test]
fn the_devices_say_how_old_they_are_while_the_gateway_is_away() {
    let mut bench = bench();
    let view = |bench: &mut Bench| {
        let view = viewed(bench);
        ["says", "is_old"].map(|what| view["devices"][what].clone())
    };
    assert_eq!(view(&mut bench), [json!(""), json!(false)]);
    bench.actor.a_minute_passes();
    assert!(!bench.actor.dirty, "nothing gets older");
    bench.actor.told(Told::Offline("nothing answered".into()));
    assert_eq!(view(&mut bench), [json!("As of just now"), json!(true)]);
    bench.actor.a_minute_passes();
    assert!(bench.actor.dirty, "it's older now");
}

#[test]
fn leaving_answers_once_its_reports_are_gone() {
    let trial = trial();
    let said = trial.answer_to(json!({"request_id": 7, "ask": "leaving"}));
    assert_eq!(said["error"], Value::Null);
}

#[test]
fn a_message_that_arrives_before_the_first_flush_still_clears_the_waiting_count() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.actor.board.is_cut_off();
    let message = bench
        .actor
        .board
        .write(thread, vec![Block::text("queued")])
        .expect("a message");
    bench.actor.set_standing(Standing::Connecting);
    bench.actor.board.has_arrived(message);
    bench.actor.settle();
    bench.actor.flush();
    let counts: Vec<_> = bench
        .heard()
        .iter()
        .filter_map(|said| said["outbox_waiting"].as_u64())
        .collect();
    assert_eq!(counts, [1, 0]);
}

#[test]
fn look_again_wakes_the_stream_while_locked_and_reports_reachability_details() {
    let (mut bench, ..) = locked();
    bench
        .actor
        .set_standing(Standing::Offline("nothing answered".into()));
    bench.heard();
    bench.actor.ask(Asked {
        id: None,
        ask: Ask::InBack,
    });
    bench.actor.ask(Asked {
        id: None,
        ask: Ask::FallsAsleep,
    });
    assert!(bench.actor.news.is_none());
    bench.actor.ask(Asked {
        id: Some(11),
        ask: Ask::LookAgain,
    });
    assert!(bench.actor.news.is_some());
    let heard = bench.heard();
    assert!(
        heard
            .iter()
            .any(|it| it["heard"] == "reply" && it["id"] == 11)
    );

    let thread = bench.thread(None);
    bench.actor.board.is_cut_off();
    let wrote = bench.actor.board.write(
        thread,
        vec![Block::Text {
            text: "queued".into(),
        }],
    );
    assert!(wrote.is_some());
    bench.actor.settle();
    bench.actor.flush();
    let standing = bench
        .heard()
        .into_iter()
        .rev()
        .find(|it| it["heard"] == "standing")
        .expect("standing update");
    assert_eq!(standing["outbox_waiting"], 1);
    assert!(standing["address"].is_string());
}

fn showing(bench: &mut Bench, content: &Value) -> ThreadId {
    let thread = bench.thread(None);
    bench.show_with(thread, content);
    thread
}

fn says(bench: &mut Bench, thread: ThreadId, said: Value) {
    let mut said = said;
    (said["token"], said["thread"]) = (json!(bench.token), json!(thread));
    bench.ask(json!({"ask": "page_said", "said": said}));
}

#[test]
fn the_phone_hears_when_back_closes_something_in_the_conversation() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let mut hears = |on: Option<bool>| {
        if let Some(on) = on {
            says(&mut bench, thread, json!({"call": "closable", "on": on}));
        } else {
            bench.ask(json!({"ask": "close"}));
        }
        let heard = bench.heard().into_iter();
        let told = heard.filter(|said| said["heard"] == "can_dismiss");
        told.map(|said| said["on"] == true).collect::<Vec<_>>()
    };
    assert_eq!(hears(Some(true)), [true]);
    assert_eq!(hears(Some(true)), [false; 0]);
    assert_eq!(hears(Some(false)), [false]);
    assert_eq!(hears(Some(true)), [true]);
    assert_eq!(hears(None), [false], "leaving the thread closes it too");
}

#[test]
fn the_phone_finds_in_the_thread_it_shows_and_hears_what_to_say() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let other = bench.thread(None);
    let finding = json!({"words": "token", "says": "7 of 8", "can_step": true, "note": null});
    says(
        &mut bench,
        thread,
        json!({"call": "finding", "finding": finding}),
    );
    let heard = bench.heard();
    let told = heard.iter().find(|said| said["heard"] == "finding");
    let told = told.expect("it's told");
    assert_eq!(
        (&told["thread"], &told["finding"]),
        (&json!(thread), &finding)
    );

    for asks in [
        json!({"ask": "find_words", "words": "token"}),
        json!({"ask": "find_step", "older": true}),
        json!({"ask": "find_words"}),
    ] {
        let mut its = |thread: ThreadId| {
            let mut asks = asks.clone();
            asks["thread"] = json!(thread);
            bench.ask(asks);
            let scripts = bench.heard().into_iter();
            scripts
                .filter(|said| said.to_string().contains("find"))
                .count()
        };
        assert_eq!((its(thread), its(other)), (1, 0), "{asks}");
    }
}

#[test]
fn what_a_page_said_before_it_crashed_is_heard_first_also_after_a_lock() {
    let mut bench = bench();
    showing(&mut bench, &json!([]));
    let ready = json!({"ask": "page_said", "said": {"call": "ready"}});
    let crashed = json!({"ask": "page_crashed"});
    for _ in 0..2 {
        bench.ask(crashed.clone());
        assert_ne!(bench.actor.page.waiting(), Waiting::Crashed);
        bench.ask(ready.clone());
    }
    bench.ask(json!({"ask": "choose_lock", "on": true}));
    bench.ask(json!({"ask": "lock"}));
    bench.ask(ready);
    bench.ask(crashed);
    bench.ask(json!({"ask": "unlock"}));
    assert_eq!(bench.actor.page.waiting(), Waiting::Crashed);
    assert!(!bench.actor.page.is_shown());
}

#[test]
fn a_block_you_copy_reaches_the_phone() {
    let mut bench = bench();
    let content = json!([
        {"type": "text", "text": "cargo test"},
        {"type": "image", "mime": "image/png", "data": {"base64": "aGk="}, "name": "shot"},
    ]);
    let thread = showing(&mut bench, &content);
    let mut does = |call: &str, index: usize| {
        let block = json!({"seq": 1, "index": index});
        says(&mut bench, thread, json!({"call": call, "block": block}));
        let done = bench
            .actor
            .runtime
            .block_on(meh_testing::soon(bench.done.recv()))
            .expect("copied");
        bench.actor.finished(done);
        let heard = meh_testing::next_from(&bench.heard);
        serde_json::from_str::<Value>(&heard).expect("JSON")
    };
    let text = json!({"heard": "copy", "text": "cargo test"});
    assert_eq!(does("copyBlock", 0), text);
    let mut picture = does("copyBlock", 1);
    let path = picture["picture"].take();
    let is_it = json!({"heard": "copy", "mime": "image/png", "picture": null});
    assert_eq!(picture, is_it);
    assert_eq!(std::fs::read(path.as_str().unwrap()).unwrap(), b"hi");
}

#[test]
fn a_file_shows_or_comes_to_the_phone_to_be_saved() {
    const FILES: &str = "/home/dana/.meh/files/";
    let trial = trial();
    let mock = json!({"request_id": 1, "ask": "mock", "scenario": "typical", "instant": true});
    assert_eq!(trial.answer_to(mock)["error"], Value::Null);
    let view = trial.hear("view");
    let mut threads = view["threads"].as_object().expect("threads").iter();
    let (thread, _) = threads
        .find(|(_, its)| its["title"] == "Fix the session timeout banner")
        .expect("a thread on a device that's there");
    let asks = |id: u64, ask: &str, name: &str| {
        let path = format!("{FILES}{name}");
        trial.answer_to(json!({"request_id": id, "ask": ask, "thread": thread, "path": path}))
    };
    trial.phone.ask(&json!({"ask": "in_front"}).to_string());
    let list = json!({"ask": "list", "thread": thread});
    trial.phone.ask(&list.to_string());
    let list = trial.hear("overview");
    assert_eq!(list["panels"][1]["name"], "Files");
    let files = list["panels"][1]["panel"].clone();
    let looks = |step: u32, name: &str| {
        let at = json!({"file": format!("{FILES}{name}")}).to_string();
        let look = json!({"ask": "look", "thread": thread, "panel": files, "step": step, "at": at});
        trial.phone.ask(&look.to_string());
        loop {
            let said = trial.hear("look");
            if said["at"] == at && !said["view"].is_null() {
                assert_eq!(said["saves"], format!("{FILES}{name}"));
                break said["view"].clone();
            }
        }
    };

    assert_eq!(looks(1, "notes.md")["view"], "code");
    assert_eq!(
        looks(2, "mehd-linux-x64")["text"],
        "Can't preview this file here."
    );
    assert_eq!(looks(3, "banner.jpg")["view"], "picture");
    let shown = &asks(5, "picture", "banner.jpg")["ok"];
    assert!(Path::new(shown["picture"].as_str().unwrap()).exists());

    assert_eq!(asks(6, "save_file", "banner.jpg")["ok"], Value::Null);
    let save = trial.hear("save");
    let path = save["path"].as_str().expect("a path");
    assert!(path.ends_with("banner.jpg"), "{path}");
    assert!(Path::new(path).starts_with(&*trial.home));
    assert!(std::fs::metadata(path).expect("it's there").len() > 0);

    assert_eq!(asks(7, "save_file", "mehd-linux-x64")["ok"], Value::Null);
    let coming = loop {
        let said = trial.hear("savings");
        if said["savings"][0]["part"].as_f64() > Some(0.) {
            break said["savings"][0].clone();
        }
    };
    assert_eq!(coming["name"], "mehd-linux-x64");
    let words = coming["words"].as_str().expect("words");
    assert!(words.ends_with(" of 93 MB"), "{words}");
    let stop = json!({"request_id": 8, "ask": "stop_saving", "saving": coming["id"]});
    trial.phone.ask(&stop.to_string());
    while trial.hear("savings")["savings"] != json!([]) {}
}

#[test]
fn a_block_you_save_waits_for_the_lock() {
    let mut bench = bench();
    let content = json!([
        {"type": "image", "mime": "image/png", "data": {"base64": "aGk="}, "name": "shot"},
    ]);
    let thread = showing(&mut bench, &content);
    let (done, mut finished) = unbounded_channel();
    bench.actor.done = done;
    let block = json!({"seq": 1, "index": 0});
    says(
        &mut bench,
        thread,
        json!({"call": "saveBlock", "block": block}),
    );
    let kept = finished.blocking_recv().expect("it's kept");
    bench.ask(json!({"ask": "choose_lock", "on": true}));
    bench.ask(json!({"ask": "lock"}));
    bench.actor.finished(kept);
    let saves = |bench: &Bench| {
        let mut heard = bench.heard();
        heard.retain(|said| said["heard"] == "save");
        heard
    };
    assert_eq!(saves(&bench), [] as [Value; 0]);
    bench.ask(json!({"ask": "unlock"}));
    let save = &saves(&bench)[0];
    let path = save["path"].as_str().expect("a path");
    assert!(path.ends_with("shot.png"), "{path}");
    assert_eq!(std::fs::read(path).expect("it's there"), b"hi");
}

#[test]
fn a_link_opens_outside_or_goes_to_its_thread() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let other = bench.thread(None);
    let mut opens = |said: Value| {
        says(&mut bench, thread, said);
        bench.heard()
    };
    let link = |url: String| json!({"call": "openLink", "url": url});
    let outside = json!({"heard": "open_link", "url": "https://x.dev"});
    let plain = opens(link("https://x.dev".into()));
    assert_eq!(plain, std::slice::from_ref(&outside));
    let with_ctrl = json!({"call": "openLink", "url": "https://x.dev", "outside": true});
    assert_eq!(opens(with_ctrl), [outside]);
    assert_eq!(opens(link("file:///etc/passwd".into())), [] as [Value; 0]);
    let goes = json!({"heard": "go", "thread": other});
    let by_link = opens(link(meh_client::link_to(other)));
    assert_eq!(by_link, std::slice::from_ref(&goes));
    let subthread = json!({"call": "openPanel", "name": "thread", "detail": other});
    assert_eq!(opens(subthread), [goes]);
    let page = json!({"call": "openPanel", "name": "page", "detail": "http://127.0.0.1:3000"});
    let elsewhere = "Open that in meh on your computer";
    let opened_page = opens(page);
    assert_eq!(opened_page.len(), 1);
    assert_eq!(opened_page[0]["heard"], "toasts");
    assert_eq!(opened_page[0]["toasts"][0]["kind"], "cant");
    assert_eq!(opened_page[0]["toasts"][0]["what"], elsewhere);
    let old = ThreadId::made_at(9);
    let goes = json!({"heard": "go", "thread": old});
    let by_link = opens(link(meh_client::link_to(old)));
    assert_eq!(by_link, [goes], "it isn't on this phone's list");
}

#[test]
fn a_deleted_thread_isnt_found_again() {
    let mut bench = bench();
    let old = bench.thread(None);
    let index = &mut bench.actor.board.index;
    let listed = index.beneath(|index| index.threads.remove(&old)).unwrap();
    let finds = |bench: &mut Bench, threads: meh_link::api::Threads| {
        bench.ask(json!({"ask": "jump", "typed": "login"}));
        let found = Ok(ThreadsFound { threads });
        let generation = bench.actor.search.generation();
        bench.actor.finished(Done::FoundTitles(generation, found));
        let mut heard = bench.heard().into_iter();
        let last = heard.rfind(|said| said["heard"] == "found");
        last.expect("it's told")["groups"].to_string()
    };
    let before = finds(&mut bench, [(old, listed)].into());
    assert!(before.contains(&old.to_string()), "{before}");
    bench.actor.board.hears(News::ThreadGone { thread: old });
    let after = finds(&mut bench, meh_link::api::Threads::new());
    assert!(!after.contains(&old.to_string()), "{after}");
}

impl Bench {
    fn happens(&mut self) {
        let happens = meh_testing::soon(self.happened.recv());
        let happened = self._runtime.block_on(happens).expect("it runs");
        self.actor.happened(happened);
        self.actor.settle();
    }

    fn cant_answer(&mut self, thread: ThreadId) {
        let answer = self.actor.board.answers().on_its_way(thread).cloned();
        let problem = Problem {
            what: "Couldn't answer".into(),
            why: "it was answered already".into(),
            again: None,
        };
        let answer = answer.expect("it's on its way");
        let words = answer.typed.as_deref().unwrap_or_default();
        self.actor.board.puts_back(&Of::Thread(thread), words);
        self.actor.not_answered(&answer, &problem);
    }

    fn page_comes(&mut self) {
        let came = meh_testing::soon(self.came.recv());
        let came = self._runtime.block_on(came).expect("it runs");
        self.actor.page.came(came, &self.actor.board);
    }

    fn isnt_going(&mut self, message: MessageId) {
        while self.actor.board.outbox().is_going(message) {
            self.happens();
        }
    }

    fn flush(&mut self) {
        self.actor.flush();
        self.actor.settle();
    }

    fn is_unread(&self, thread: ThreadId) -> bool {
        let threads = &self.actor.board.index.threads;
        threads[&thread].summary.unread.is_some()
    }
}

fn viewed(bench: &mut Bench) -> Value {
    bench.flush();
    let heard = bench.heard();
    let view = heard.into_iter().rfind(|said| said["heard"] == "view");
    view.expect("a view")
}

#[test]
fn an_archived_thread_goes_at_once_and_stays_when_the_gateway_is_away() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let project = bench.actor.board.index.threads[&thread]
        .target
        .project()
        .unwrap();
    let is_archived = |bench: &Bench| sidebar::is_archived(&bench.actor.board.index, thread);
    bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "archive"}}));
    assert!(is_archived(&bench));
    assert!(
        bench
            .heard()
            .contains(&json!({"heard": "left", "project": project}))
    );
    bench.happens();
    assert!(is_archived(&bench));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "toasts"));
}

#[test]
fn archiving_another_thread_leaves_the_open_one_where_it_is() {
    let mut bench = bench();
    showing(&mut bench, &json!([]));
    let other = bench.thread(None);
    bench.ask(json!({"ask": "tell", "thread": other, "command": {"do": "archive"}}));
    assert!(sidebar::is_archived(&bench.actor.board.index, other));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "left"));
}

#[test]
fn stopping_a_thread_sends_a_stop_command_and_reports_if_that_fails() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "stop"}}));
    let heard = bench.heard();
    let said = heard.iter().find(|said| said["heard"] == "reply").unwrap();
    assert_eq!(said["ok"], Value::Null);
    bench.happens();
    let trouble = bench.trouble();
    assert!(trouble.starts_with("Couldn't stop"), "{trouble}");
}

#[test]
fn sending_right_after_stopping_does_not_mark_the_message_as_queued() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).unwrap();
        listed.changes(|summary| {
            let _ = summary.apply(&meh_proto::event::Event {
                seq: 2,
                at_ms: 2,
                kind: meh_proto::event::EventKind::TurnStarted,
            });
        });
    });
    bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "stop"}}));
    bench.say(thread, "Try another way");
    let rows = bench.actor.board.unsent(thread);
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].queued);
}

#[test]
fn subthreads_stay_out_of_the_sidebar_and_mark_the_parent() {
    let mut bench = bench();
    let top = bench.thread(None);
    let child = bench.thread(None);
    bench.actor.board.index.beneath(|index| {
        let project = index.threads[&top].target.project().unwrap();
        let listed = index.threads.get_mut(&child).expect("it's there");
        listed.target = project.into();
        listed.changes(|its| {
            its.parent = Some(top);
            its.patch("running", true);
        });
        let shared = meh_link::shared::Project::default();
        index.state.projects.insert(project, shared);
    });
    let rows = |bench: &mut Bench| viewed(bench)["sections"][0]["rows"].take();
    let shown = rows(&mut bench);
    assert_eq!(shown.as_array().map(Vec::len), Some(1));
    assert_eq!(shown[0]["state"], json!("working"));

    let legacy = bench.home.join("folded.json");
    std::fs::write(&legacy, "[]").unwrap();
    bench.actor.finished(Done::Forgot(None));
    assert!(!legacy.exists());
}

#[test]
fn working_rings_stop_moving_when_disconnected() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.actor.board.index.beneath(|index| {
        let project = index.threads[&thread].target.project().unwrap();
        index
            .state
            .projects
            .insert(project, meh_link::shared::Project::default());
        index
            .threads
            .get_mut(&thread)
            .unwrap()
            .changes(|its| its.patch("running", true));
    });
    let view = viewed(&mut bench);
    assert_eq!(view["sections"][0]["rows"][0]["is_working"], true);

    bench.actor.told(Told::Offline("timed out".into()));
    let view = viewed(&mut bench);
    assert_eq!(view["sections"][0]["rows"][0]["is_working"], false);
}

#[test]
fn whats_known_shows_while_connecting_and_goes_with_the_gateway() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench
        .actor
        .board
        .hears(News::NotificationsSeen { at_ms: 1 });
    let view = viewed(&mut bench);
    assert_eq!(view["synced"], true);

    let starts_again = |bench: &mut Bench| {
        let paired = bench.actor.board.link.as_ref().unwrap().paired().clone();
        bench.actor.board.finish_keeping();
        let mut stores = paired::stores_in(&bench.home).unwrap();
        stores.local = bench.actor.board.local().clone();
        bench.actor.board.swap_stores(stores);
        bench.actor.connect(paired);
        viewed(bench)
    };
    let view = starts_again(&mut bench);
    assert_eq!(view["synced"], false);
    assert!(view["threads"][thread.to_string()].is_object());

    bench.actor.told(Told::News(News::All {
        index: Box::default(),
    }));
    let view = viewed(&mut bench);
    assert_eq!(view["synced"], true);
    assert_eq!(view["sections"], json!([]));

    bench.thread(None);
    let paired = bench.actor.board.link.as_ref().unwrap().paired().clone();
    bench.actor.finished(Done::Forgot(None));
    bench.actor.connect(paired);
    assert_eq!(viewed(&mut bench)["threads"], json!({}));
}

#[test]
fn a_thread_whose_device_is_off_says_so_or_shows_what_it_has() {
    assert_eq!(waits(Waiting::Offline, false), "offline");
    assert_eq!(waits(Waiting::Offline, true), "no", "what was read stays");
    assert_eq!(waits(Waiting::Loading, false), "loading");
    assert_eq!(waits(Waiting::Loading, true), "no");
    assert_eq!(waits(Waiting::Crashed, false), "crashed");
}

#[test]
fn what_an_agent_has_open_is_followed_while_you_see_its_card() {
    let mut bench = bench();
    showing(&mut bench, &json!([]));
    bench.actor.you.comes_to_front(now_ms());
    bench.actor.settle();
    assert_eq!(bench.actor.screens.of(), None);

    let thread = bench.thread(None);
    let summary = bench.actor.board.index.threads[&thread].summary.clone();
    let mut copy = meh_client::thread_cache::Copy::starting(summary);
    let used = json!({
        "seq": 1, "at_ms": 1, "kind": "screen_used",
        "by": "browser", "id": "a", "title": "To-dos", "content": [],
    });
    copy.events
        .push(serde_json::from_value(used).expect("an event"));
    bench.actor.copies.open(thread).1.closes(Some(copy));
    bench.actor.page.open(&bench.actor.board, thread, None);
    bench.is_ready();
    assert_eq!(bench.actor.screens.of(), Some(thread));

    let open = OnScreen {
        by: "browser".into(),
        id: "a".into(),
        title: "To-dos".into(),
        ..OnScreen::default()
    };
    bench.heard();
    bench.actor.has_open(thread, vec![open.clone()]);
    let heard = bench.heard();
    let told = json!({"heard": "screens", "thread": thread, "open": [open]});
    assert!(heard.contains(&told), "{heard:?}");

    let device = bench.actor.board.index.threads[&thread].worker;
    let works = |but: Value| News::ExtensionIs {
        extension: "browser".to_owned(),
        state: serde_json::from_value(
            json!({"on": {device.to_string(): {"is": "ready", "but": but}}}),
        )
        .unwrap(),
    };
    for (but, lacks) in [
        (json!({"what": "Slow"}), json!("Slow")),
        (Value::Null, Value::Null),
    ] {
        bench
            .actor
            .board
            .index
            .beneath(|index| index.apply(works(but)));
        bench.actor.settle();
        let heard = bench.heard();
        let told = heard.iter().find(|it| it["heard"] == "screens").unwrap();
        assert_eq!(told["open"][0]["lacks"], lacks);
        bench.actor.settle();
        assert!(bench.heard().iter().all(|it| it["heard"] != "screens"));
    }

    let screen = json!({"by": "browser", "id": "a"});
    says(
        &mut bench,
        thread,
        json!({"call": "openScreen", "screen": screen}),
    );
    let opens = json!({"heard": "open_panel", "thread": thread, "panel": "screen", "at": screen});
    assert_eq!(bench.heard(), [opens]);

    bench.ask(json!({
        "ask": "use_screen", "request_id": 5, "thread": thread, "screen": screen, "inputs": [{"do": "text", "text": "hi"}],
    }));
    bench.ask(json!({"ask": "in_back"}));
    assert_eq!(bench.actor.screens.of(), None);
}

#[test]
fn what_you_tap_goes_with_your_note_and_the_note_is_kept_until_its_sent() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let which = (thread, "browser".to_owned(), "a".to_owned());
    let open = OnScreen {
        by: "browser".into(),
        id: "a".into(),
        points: true,
        ..OnScreen::default()
    };
    bench.actor.has_open(thread, vec![open]);
    let does_on = |bench: &Bench, does: Value| {
        let does = serde_json::from_value(does).unwrap();
        bench.actor.screens.glass().does(does, Instant::now())
    };
    let on_glass = |bench: &Bench, does: Value| {
        does_on(bench, does);
        json!(bench.actor.screens.glass().drawn(Instant::now()))
    };
    on_glass(
        &bench,
        json!({"do": "opens", "thread": thread, "by": "browser", "id": "a"}),
    );
    on_glass(
        &bench,
        json!({"do": "takes_room", "width": 400, "height": 400}),
    );
    on_glass(&bench, json!({"do": "shows", "width": 400, "height": 400}));
    on_glass(&bench, json!({"do": "switches", "to": "annotate"}));
    let taps = |bench: &mut Bench, said: &str| {
        let wants = does_on(bench, json!({"do": "taps", "x": 9, "y": 9}));
        let [FromGlass::AsksAbout(at)] = wants[..] else {
            panic!("it asks one thing: {wants:?}");
        };
        let in_turn = InTurn {
            viewer: 1,
            number: 1,
        };
        let said = Ok(Some(Said::Words(said.to_owned())));
        let answered = Done::UsedScreen(which.clone(), in_turn, Some(at), said);
        bench.actor.finished(answered);
        on_glass(bench, json!({"do": "goes"}))["note"].clone()
    };
    assert_eq!(taps(&mut bench, "button \"Buy\"")["name"], "Buy");
    bench.ask(json!({"ask": "write_note", "thread": thread, "text": "Make it"}));
    on_glass(&bench, json!({"do": "closes"}));
    let again = taps(&mut bench, "button \"Buy\"");
    assert_eq!(again["text"], "Make it");
    assert_eq!(taps(&mut bench, "text \"$38\"")["role"], "2 things");

    bench.ask(json!({"ask": "send_note", "thread": thread, "text": " Make it blue "}));
    let going = bench.actor.board.waiting();
    assert_eq!(going, 1);
    assert_eq!(on_glass(&bench, json!({"do": "goes"}))["note"], Value::Null);
    assert_eq!(bench.actor.board.drafts().text(&Of::note(thread)), "");
    bench.ask(json!({"ask": "send_note", "thread": thread, "text": "Make it blue"}));
    assert_eq!(bench.actor.board.waiting(), 1, "it goes only once");
}

#[test]
fn what_only_a_computer_can_do_says_so() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    says(&mut bench, thread, json!({"call": "changeLimit"}));
    let trouble = bench.trouble();
    assert!(trouble.contains("on your computer"), "{trouble}");
    says(&mut bench, thread, json!({"call": "signIn"}));
    let heard = bench.heard();
    let sign_in = heard
        .iter()
        .find(|said| said["heard"] == "sign_in")
        .expect("sign_in");
    let listed = &bench.actor.board.index.threads[&thread];
    assert_eq!(sign_in["profile"], json!(listed.summary.profile));
    assert_eq!(sign_in["device"], json!(listed.worker));
}

#[test]
fn toasts_support_close_envelope_session_guards_and_covered_outbox_failures() {
    let parsed: Asked =
        serde_json::from_value(json!({"request_id": 42, "ask": "close_toast", "toast": 7}))
            .unwrap();
    assert_eq!(parsed.id, Some(42));
    assert!(matches!(parsed.ask, Ask::CloseToast { toast: 7 }));

    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.ask(json!({"ask": "in_front"}));
    bench.ask(json!({"ask": "toasts_visible", "on": true}));
    bench.heard();

    bench.ask(json!({"ask": "toast", "kind": "failed", "what": "Couldn't copy", "more": "clipboard busy"}));
    let added = bench.heard();
    let list = added
        .iter()
        .rfind(|said| said["heard"] == "toasts")
        .expect("toasts");
    let first_id = list["toasts"][0]["id"].as_u64().unwrap();
    assert_eq!(list["toasts"][0]["what"], "Couldn't copy");
    assert_eq!(list["toasts"][0]["more"], "Clipboard busy.");

    bench.ask(json!({"ask": "close_toast", "toast": first_id}));
    let closed = bench.heard();
    let empty = closed
        .iter()
        .rfind(|said| said["heard"] == "toasts")
        .expect("cleared");
    assert!(empty["toasts"].as_array().unwrap().is_empty());

    let old_op = bench.actor.operation_generation;
    bench.ask(json!({"ask": "toast", "kind": "cant", "what": "Only on your computer"}));
    assert!(bench.heard().iter().any(|said| said["heard"] == "toasts"));
    bench.actor.told(Told::Refused("removed".into()));
    let after_refused = bench.heard();
    let cleared = after_refused
        .iter()
        .rfind(|said| said["heard"] == "toasts")
        .expect("cleared on refusal");
    assert!(cleared["toasts"].as_array().unwrap().is_empty());

    bench.actor.finished(Done::Copied(
        old_op,
        Ok(json!({"heard": "copy", "text": "stale"})),
    ));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "copy"));

    bench.actor.shut_out.set(None);
    bench.actor.finished(Done::Copied(
        old_op,
        Err(("Couldn't copy item".into(), "stale".into())),
    ));
    assert!(!bench.heard().iter().any(|said| said["heard"] == "toasts"));

    bench.actor.finished(Done::Copied(
        bench.actor.operation_generation,
        Err(("Couldn't copy item".into(), "current".into())),
    ));
    let current = bench.heard();
    let toast = current
        .iter()
        .rfind(|said| said["heard"] == "toasts")
        .expect("current error toasts");
    assert!(toast["toasts"][0]["id"].as_u64().unwrap() > first_id);

    let now = Instant::now();
    bench.actor.settle_toasts_at(now);
    bench.actor.settle_toasts_at(now + Duration::from_secs(30));
    let expired = bench.heard();
    let gone = expired
        .iter()
        .rfind(|said| said["heard"] == "toasts")
        .expect("expired");
    assert!(gone["toasts"].as_array().unwrap().is_empty());

    assert_eq!(bench.actor.page.thread(), Some(thread));
    bench.ask(json!({"ask": "covered", "on": true}));
    assert!(bench.actor.you.is_covered());
    bench.ask(json!({"ask": "covered", "on": false}));
    assert!(!bench.actor.you.is_covered());
}

#[test]
fn mock_mode_connects_in_memory_and_forgets_without_touching_disk() {
    let mut bench = bench();
    bench.ask(json!({"ask": "mock", "scenario": "typical", "instant": true}));
    let told = bench.actor.runtime.block_on(async {
        let news = bench.actor.news.as_mut().expect("mock news stream");
        meh_testing::soon(news.news.recv())
            .await
            .expect("initial news")
    });
    bench.actor.told(told);
    assert!(bench.actor.standing == Standing::Online);
    assert!(bench.actor.board.index.threads.len() >= 6);
    bench.ask(json!({"ask": "draft", "key": "new", "text": "unsaved mock draft"}));
    assert_eq!(
        bench.on_disk("new"),
        None,
        "mock mode never writes drafts to disk"
    );
    let older = draft_migration::file(&bench.home);
    std::fs::write(&older, b"{}").expect("a file");
    bench.actor.told(Told::Refused("it was removed".into()));
    assert!(older.exists(), "a demo leaves what's yours alone");
    bench.ask(json!({"ask": "forget"}));
    assert!(bench.actor.mock.is_none());
    assert!(bench.actor.standing == Standing::Unpaired);
}

#[test]
fn speech_words_change_at_once_sort_and_report_invalid_ones() {
    let mut bench = bench();
    let _ = showing(&mut bench, &json!([]));
    bench.heard();

    bench.ask(json!({"ask": "set_word", "word": "Sentry", "on": true}));
    bench.ask(json!({"ask": "set_word", "word": "cramer", "on": true}));
    bench.ask(json!({"ask": "set_heard_as", "word": "cramer", "heard": "Kramer", "on": true}));
    let view = viewed(&mut bench);
    assert_eq!(
        view["words"],
        json!([
            {"word": "cramer", "heard_as": ["Kramer"]},
            {"word": "Sentry", "heard_as": []}
        ])
    );

    bench.heard();
    bench.ask(json!({"ask": "set_word", "word": "CRAMER", "on": true}));
    let replies = bench.heard();
    let refused = replies
        .iter()
        .find(|said| said["heard"] == "reply")
        .expect("a reply");
    assert_eq!(refused["error"], "Cramer is already in the list.");

    bench.ask(json!({"ask": "set_heard_as", "word": "cramer", "heard": "Kramer", "on": false}));
    bench.ask(json!({"ask": "set_word", "word": "Sentry", "on": false}));
    let view = viewed(&mut bench);
    assert_eq!(view["words"], json!([{"word": "cramer", "heard_as": []}]));

    let own = bench.actor.own().expect("paired");
    bench.actor.board.index.beneath(|index| {
        let mut device = meh_link::shared::Device::new(
            "phone".into(),
            meh_link::pairing::DeviceKind::Phone,
            DeviceKey::generate().public(),
        );
        device.turn(meh_link::api::Scope::Manage, false);
        index.state.devices.insert(own, device);
    });
    bench.heard();
    bench.ask(json!({"ask": "set_word", "word": "Rust", "on": true}));
    let replies = bench.heard();
    let refused = replies
        .iter()
        .find(|said| said["heard"] == "reply")
        .expect("a reply");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|why| why.contains("doesn't have permission")),
        "{refused:?}"
    );
    let view = viewed(&mut bench);
    assert_eq!(view["words"], json!([{"word": "cramer", "heard_as": []}]));
}

#[test]
fn pinning_and_unpinning_a_page_updates_the_view_even_without_manage_scope() {
    let mut bench = bench();
    let own = bench.actor.own().expect("paired");
    let project = ProjectId::made_at(1);
    let manifest = json!({
        "extensions": {
            "tools.meh": {
                "api": 19,
                "name": "Sentry",
                "pages": {
                    "issues": {
                        "name": "Issues",
                        "icon": "bug",
                        "of": "account"
                    }
                }
            }
        }
    })
    .to_string();
    let sentry: meh_proto::extension::ExtensionId = "sentry".parse().unwrap();
    bench.actor.board.index.beneath(|index| {
        let mut device = meh_link::shared::Device::new(
            "phone".into(),
            meh_link::pairing::DeviceKind::Phone,
            DeviceKey::generate().public(),
        );
        device.turn(meh_link::api::Scope::Manage, false);
        index.state.devices.insert(own, device);
        index
            .state
            .projects
            .insert(project, meh_link::shared::Project::default());
        index.state.extension_facts = None;
        index.state.extensions.insert(
            "sentry".to_owned(),
            meh_proto::extension::InstalledExtension::without_files(
                &meh_proto::extension::Package::new(manifest, ""),
            ),
        );
        index
            .state
            .accounts
            .insert(sentry, meh_link::shared::SignedIn::default());
        index.views = Some(index.state.views(&BTreeMap::new()));
    });
    bench.heard();
    bench.actor.dirty = true;
    let view = viewed(&mut bench);
    assert_eq!(view["pages"].as_array().map(Vec::len), Some(0));
    assert_eq!(view["page_groups"][0]["pages"][0]["is_pinned"], false);

    bench.ask(json!({
        "ask": "pin_page",
        "extension": "sentry",
        "page": "issues",
        "pinned": true,
    }));
    let view = viewed(&mut bench);
    assert_eq!(view["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(view["pages"][0]["name"], "Issues");
    assert_eq!(view["page_groups"][0]["pages"][0]["is_pinned"], true);

    bench.ask(json!({
        "ask": "pin_page",
        "extension": "sentry",
        "page": "issues",
        "pinned": false,
    }));
    let view = viewed(&mut bench);
    assert_eq!(view["pages"].as_array().map(Vec::len), Some(0));
    assert_eq!(view["page_groups"][0]["pages"][0]["is_pinned"], false);
}

mod automations;
mod catching_up;
mod lock;
mod notifications;
mod outside;
mod panel;
mod search;
mod sign_ins;
mod spaces;
mod usage;
mod writing;
mod you;

#[test]
fn a_saved_chat_starts_on_a_phone_with_no_projects_before_and_after_upgrade() {
    for knows_chats in [false, true] {
        let mut bench = bench();
        let last_project = bench.can_start();
        let chat = meh_proto::id::ChatId::from_project(last_project);
        let mut index = bench.actor.board.index.beneath(|index| index.clone());
        index.state.projects.clear();
        index.state.chats.insert(chat, Default::default());
        index.knows_chats = true;
        if !knows_chats {
            index.chats_to_projects();
        }
        bench.actor.board.hears(News::All {
            index: Box::new(index),
        });
        assert!(bench.actor.board.index.state.projects.is_empty());
        bench.ask(json!({"ask":"compose","project":last_project.to_string()}));
        bench.flush();
        let heard = bench.heard();
        let view = heard.iter().find(|it| it["heard"] == "view").unwrap();
        assert_eq!(
            view["projects"],
            json!([{"id":last_project,"name":"Chats"}])
        );
        let start = heard.iter().find(|it| it["heard"] == "start").unwrap();
        assert_eq!(start["project"], json!(last_project));
        assert_eq!(start["title"]["name"], "Chat");
        bench.ask(json!({"ask":"start","project":last_project,"text":"Plan a trip"}));
        let heard = bench.heard();
        let reply = heard.iter().find(|it| it["heard"] == "reply").unwrap();
        let thread: ThreadId = serde_json::from_value(reply["ok"].clone()).unwrap();
        assert_eq!(bench.actor.board.index.threads[&thread].target, chat.into());
    }
}
