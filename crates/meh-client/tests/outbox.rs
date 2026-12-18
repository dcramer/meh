#[path = "outbox/atlas.rs"]
mod atlas;

use atlas::{Atlas, TAKES_LONG, until};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    link::{Following, Link, Told},
    now_ms,
    outbox::{self, Gone, NotSent, Notice, Outbox, Outcome, is_starting},
};
use meh_link::{
    api::{Index, News, StartThread, ThreadCommand},
    client::Paired,
    keys::DeviceKey,
    shared::Where,
};
use meh_proto::{
    content::{Block, Data},
    event::{EventKind, ModelChoice},
    extension::Notes,
    id::{MessageId, ThreadId},
};
use serde_json::json;
use std::path::PathBuf;
use tokio::task::JoinSet;

const LONG_ENOUGH_TO_SEND_IT_AGAIN_MS: u64 = 4_000;

struct App<'a> {
    atlas: &'a Atlas,
    home: PathBuf,
    link: Link,
    index: Index,
    news: Following<Told>,
    is_online: bool,
    has_heard: bool,
    later_ms: u64,
    outbox: Outbox,
    going: JoinSet<(MessageId, Outcome)>,
    said: Vec<Notice>,
    gone: Vec<Gone>,
}

impl<'a> App<'a> {
    fn new(atlas: &'a Atlas) -> Self {
        let home = atlas.dir.join("laptop");
        std::fs::create_dir_all(&home).unwrap();
        let link = atlas.pair(DeviceKey::load_or_create(&home.join("app.key")).unwrap());
        let mut app = Self::open(atlas, home, link);
        app.until("it's online", |app| app.is_online);
        app
    }

    fn open(atlas: &'a Atlas, home: PathBuf, link: Link) -> Self {
        Self {
            atlas,
            outbox: Outbox::open(outbox::folder(&home)),
            home,
            news: link.follow(),
            link,
            index: Index::default(),
            is_online: false,
            has_heard: false,
            later_ms: 0,
            going: JoinSet::new(),
            said: vec![],
            gone: vec![],
        }
    }

    fn quit_and_open(self) -> Self {
        let Self {
            atlas,
            home,
            link,
            going,
            news,
            ..
        } = self;
        drop((going, news));
        let paired: Paired = link.paired().clone();
        let key = DeviceKey::load_or_create(&home.join("app.key")).unwrap();
        Self::open(atlas, home, atlas.link_to(paired, key))
    }

    fn goes_on(&mut self) {
        let now = now_ms() + self.later_ms;
        while let Ok(told) = self.news.news.try_recv() {
            self.has_heard = true;
            if let Told::News(news) = told {
                self.is_online = true;
                if matches!(news, News::All { .. }) {
                    self.outbox.is_back();
                }
                self.index.apply(news);
            } else {
                self.is_online = false;
            }
        }
        while let Some(went) = self.going.try_join_next() {
            let (id, outcome) = went.unwrap();
            self.said.extend(self.outbox.went(id, outcome, now));
        }
        if self.is_online {
            let (own, gateway) = (self.link.paired().device, self.link.paired().gateway);
            self.gone
                .extend(self.outbox.tidy(&self.index, gateway, now));
            for errand in self.outbox.next(&self.index, own, now) {
                let (id, link) = (errand.id, self.link.clone());
                let going = async move { (id, errand.run(link).await) };
                self.going.spawn_on(going, self.atlas.handle());
            }
        }
        self.outbox.show(&mut self.index);
    }

    #[track_caller]
    fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        until(what, || {
            self.goes_on();
            is_so(self)
        });
    }

    #[track_caller]
    fn is_cut_off(&mut self) {
        self.atlas.cut_off();
        self.until("it's offline", |app| !app.is_online);
    }

    fn has_nothing_to_do_later_either(&mut self) {
        self.until("it's online", |app| app.is_online);
        self.later_ms += LONG_ENOUGH_TO_SEND_IT_AGAIN_MS;
        self.goes_on();
        self.until("nothing is on its way", |app| app.going.is_empty());
    }

    fn say(&mut self, thread: ThreadId, text: &str) -> MessageId {
        self.say_all(thread, vec![Block::text(text)])
    }

    fn say_all(&mut self, thread: ThreadId, content: Vec<Block>) -> MessageId {
        let summary = &self.index.threads[&thread].summary;
        let gateway = self.link.paired().gateway;
        let id = self.outbox.say(gateway, thread, summary, content, now_ms());
        self.goes_on();
        id
    }

    fn start(&mut self, text: &str) -> ThreadId {
        let start = StartThread {
            id: ThreadId::made_at(now_ms()),
            on: Where::Anywhere,
            project: self.atlas.project,
            profile: self.atlas.profile,
            choice: ModelChoice {
                model: "echo".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
        };
        let (thread, gateway) = (start.id, self.link.paired().gateway);
        let worker = *self.index.workers.keys().next().unwrap();
        self.outbox.start(gateway, start, worker, now_ms());
        self.goes_on();
        thread
    }

    fn files(&self) -> Vec<String> {
        let all = std::fs::read_dir(outbox::folder(&self.home));
        let all = all.into_iter().flatten().map(|file| file.unwrap().path());
        all.map(|path| std::fs::read_to_string(path).unwrap())
            .collect()
    }

    #[track_caller]
    fn has_nothing_left(&mut self) {
        self.until("nothing is left", |app| app.files().is_empty());
    }

    fn has_finished(&self, thread: ThreadId) -> bool {
        let listed = self.index.threads.get(&thread);
        listed.is_some_and(|it| !is_starting(it) && !it.summary.running && !it.summary.due)
    }

    fn put_away(&mut self, thread: ThreadId, command: &ThreadCommand) {
        assert!(self.outbox.put_away(thread, command, &self.index, now_ms()));
    }
}

fn with_a_thread(atlas: &Atlas) -> (App<'_>, ThreadId) {
    let mut app = App::new(atlas);
    let thread = app.start("First");
    app.until("it's done", |app| app.has_finished(thread));
    app.has_nothing_left();
    (app, thread)
}

fn left_waiting<'a>(atlas: &'a Atlas, text: &str) -> (App<'a>, ThreadId) {
    let (mut app, thread) = with_a_thread(atlas);
    app.is_cut_off();
    app.say(thread, text);
    (app, thread)
}

fn while_it_works(atlas: &Atlas) -> (App<'_>, ThreadId) {
    let mut app = App::new(atlas);
    let thread = app.start(TAKES_LONG);
    app.until("the agent works", |app| {
        app.index.threads[&thread].summary.running
    });
    app.has_nothing_left();
    (app, thread)
}

fn sent_from_another_device(atlas: &Atlas, thread: ThreadId, text: &str) {
    let content = json!([{"type": "text", "text": text}]);
    atlas.tell(thread, &json!({"do": "send", "content": content}));
}

fn archive() -> ThreadCommand {
    ThreadCommand::Archive {
        drop_folders: vec![],
    }
}

#[test]
fn a_message_goes_once_when_the_gateway_is_back_after_a_quit() {
    let atlas = Atlas::new();
    let (app, thread) = left_waiting(&atlas, "Now the tests");
    let mut app = app.quit_and_open();
    app.until("it knows that it's offline", |app| app.has_heard);
    assert_eq!(app.files().len(), 1);
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.told(thread), ["First", "Now the tests"]);
}

#[test]
fn a_message_whose_reply_was_lost_isnt_sent_twice() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    atlas.lose_replies();
    app.say(thread, "Now the tests");
    app.until("it arrives", |_| atlas.told(thread).len() == 2);
    app.is_cut_off();
    let mut app = app.quit_and_open();
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.told(thread), ["First", "Now the tests"]);
    assert_eq!(app.said, []);
}

#[test]
fn a_new_thread_starts_once_when_the_gateway_is_back_after_a_quit() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    app.is_cut_off();
    let thread = app.start("Fix the race");
    let mut app = app.quit_and_open();
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.threads(), [thread]);
    assert_eq!(atlas.told(thread), ["Fix the race"]);
}

#[test]
fn a_new_thread_whose_reply_was_lost_isnt_started_twice() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    atlas.lose_replies();
    let thread = app.start("Fix the race");
    app.until("it starts", |_| atlas.told(thread).len() == 1);
    app.is_cut_off();
    let mut app = app.quit_and_open();
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.threads(), [thread]);
    assert_eq!(atlas.told(thread), ["Fix the race"]);
}

#[test]
fn a_message_waits_for_you_when_the_thread_was_archived_meanwhile() {
    let atlas = Atlas::new();
    let (mut app, thread) = left_waiting(&atlas, "Now the tests");
    atlas.tell(thread, &json!({"do": "archive"}));
    atlas.is_back();
    app.until("it says so", |app| !app.said.is_empty());
    assert_eq!(app.said, [Notice::NotSent(thread, NotSent::Archived)]);
    assert_eq!(atlas.told(thread), ["First"]);
}

#[test]
fn a_message_waits_for_you_when_you_wrote_from_another_device_meanwhile() {
    let atlas = Atlas::new();
    let (mut app, thread) = left_waiting(&atlas, "Now the tests");
    sent_from_another_device(&atlas, thread, "Tests, please");
    atlas.is_back();
    app.until("it says so", |app| !app.said.is_empty());
    assert_eq!(app.said, [Notice::NotSent(thread, NotSent::MovedOn)]);
    assert_eq!(atlas.told(thread), ["First", "Tests, please"]);

    let rows = app.outbox.rows(thread, &app.index, "atlas", true);
    let id = rows.iter().find(|row| row.not_sent.is_some()).unwrap().id;
    app.outbox.send_now(id, &app.index, now_ms());
    app.has_nothing_left();
    let all = ["First", "Tests, please", "Now the tests"];
    assert_eq!(atlas.told(thread), all);
}

#[test]
fn a_message_to_a_deleted_thread_goes_with_it() {
    let atlas = Atlas::new();
    let (mut app, thread) = left_waiting(&atlas, "Now the tests");
    atlas.tell(thread, &json!({"do": "delete"}));
    atlas.is_back();
    app.has_nothing_left();
    assert_eq!(app.gone, [Gone::Thread]);
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.threads(), []);
}

#[test]
fn a_new_thread_deleted_meanwhile_stays_deleted() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    atlas.lose_replies();
    let thread = app.start("Fix the race");
    app.until("it starts", |_| atlas.told(thread).len() == 1);
    app.is_cut_off();
    atlas.tell(thread, &json!({"do": "delete"}));
    atlas.is_back();
    app.until("it says so", |app| !app.said.is_empty());
    let why = NotSent::Refused("this thread was deleted".into());
    assert_eq!(app.said, [Notice::NotSent(thread, why)]);
    assert_eq!(atlas.threads(), []);
}

#[test]
fn a_picture_arrives_whole_once_after_a_quit_and_a_lost_reply() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    let bytes: Vec<u8> = (0..200_000_u32).map(|n| (n * 7) as u8).collect();
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(STANDARD.encode(&bytes)),
        name: Some("race.png".into()),
        size: None,
    };
    atlas.lose_replies();
    app.say_all(thread, vec![picture, Block::text("Look")]);
    app.until("it arrives", |_| atlas.told(thread).len() == 2);
    app.is_cut_off();
    let mut app = app.quit_and_open();
    atlas.is_back();
    app.has_nothing_left();
    let said = atlas.content(thread);
    assert_eq!(said.len(), 2, "{said:?}");
    let Block::Image {
        data: Data::Blob { id, .. },
        ..
    } = &said[1][0]
    else {
        panic!("{said:?}");
    };
    let blob = atlas.handle().block_on(app.link.blob(thread, *id));
    assert_eq!(blob.unwrap().1, bytes);
}

#[test]
fn a_message_far_down_the_log_is_known_to_have_arrived() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    let before = app.index.threads[&thread].summary.seq;
    app.is_cut_off();
    let id = app.say(thread, "Now the tests");
    for _ in 0..101 {
        sent_from_another_device(&atlas, thread, "More");
    }
    until("the log is long", || {
        atlas.index().threads[&thread].summary.seq > before + 200
    });
    let content = json!([{"type": "text", "text": "Now the tests"}]);
    atlas.tell(thread, &json!({"do": "send", "id": id, "content": content}));
    atlas.is_back();
    app.has_nothing_left();
    assert_eq!(app.said, []);
}

#[test]
fn a_message_that_waits_can_be_changed_or_removed() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    app.is_cut_off();
    let first = app.say(thread, "Use tabs");
    let second = app.say(thread, "Delete it");
    app.outbox.reword(first, "Use spaces", now_ms());
    app.outbox.remove(second, now_ms());
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.told(thread), ["First", "Use spaces"]);
}

#[test]
fn what_you_remove_after_its_reply_was_lost_is_removed_there_too() {
    for (is_still_going, quits) in [(true, false), (false, false), (false, true)] {
        let atlas = Atlas::new();
        let (mut app, thread) = while_it_works(&atlas);
        atlas.lose_replies();
        let id = app.say(thread, "Delete everything");
        app.until("it arrives", |_| atlas.told(thread).len() == 2);
        if is_still_going {
            app.outbox.remove(id, now_ms());
        }
        app.is_cut_off();
        if !is_still_going {
            app.outbox.remove(id, now_ms());
        }
        let kept = app.files().concat();
        assert!(!kept.contains("everything"), "{kept}");
        if quits {
            app = app.quit_and_open();
        }
        atlas.is_back();
        app.has_nothing_left();
        let removed = EventKind::MessageRemoved { id };
        assert!(atlas.log(thread).contains(&removed));
        assert_eq!(app.said, []);
    }
}

#[test]
fn a_change_made_after_its_reply_was_lost_follows_it_there() {
    for quits in [false, true] {
        let atlas = Atlas::new();
        let (mut app, thread) = while_it_works(&atlas);
        atlas.lose_replies();
        let id = app.say(thread, "Delete everything");
        app.until("it arrives", |_| atlas.told(thread).len() == 2);
        app.outbox.reword(id, "Keep everything", now_ms());
        app.is_cut_off();
        if quits {
            app = app.quit_and_open();
        }
        atlas.is_back();
        app.has_nothing_left();
        let content = vec![Block::text("Keep everything")];
        let edited = EventKind::MessageEdited { id, content };
        assert!(atlas.log(thread).contains(&edited));
        assert_eq!(atlas.told(thread).len(), 2);
    }
}

#[test]
fn a_change_the_agent_was_too_quick_for_is_told_about() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    atlas.lose_replies();
    let id = app.say(thread, "Delete everything");
    app.until("it arrives", |_| atlas.told(thread).len() == 2);
    app.outbox.remove(id, now_ms());
    app.is_cut_off();
    atlas.is_back();
    app.has_nothing_left();
    let command = ThreadCommand::Remove { message: id };
    let why = "the agent has already taken that message".to_owned();
    assert_eq!(app.said, [Notice::NotChanged(thread, command, why)]);
}

#[test]
fn a_change_to_a_new_thread_that_did_start_is_for_the_message_it_has_there() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    atlas.lose_replies();
    let thread = app.start(TAKES_LONG);
    app.until("it starts", |_| atlas.told(thread).len() == 1);
    let its = app.outbox.rows(thread, &app.index, "atlas", true)[0].id;
    app.outbox.reword(its, "Be quick", now_ms());
    app.is_cut_off();
    atlas.is_back();
    app.has_nothing_left();
    let first = atlas.log(thread).into_iter().find_map(|kind| match kind {
        EventKind::UserMessage { id, .. } => Some(id),
        _ => None,
    });
    let [Notice::NotChanged(_, ThreadCommand::Edit { message, .. }, _)] = &app.said[..] else {
        panic!("{:?}", app.said);
    };
    assert_eq!(Some(*message), first);
    assert_ne!(*message, its);
}

#[test]
fn a_new_thread_whose_reply_was_lost_can_be_archived_or_deleted() {
    for (command, is_there) in [(archive(), true), (ThreadCommand::Delete, false)] {
        let atlas = Atlas::new();
        let mut app = App::new(&atlas);
        atlas.lose_replies();
        let thread = app.start(TAKES_LONG);
        app.until("it starts", |_| atlas.told(thread).len() == 1);
        app.is_cut_off();
        app.put_away(thread, &command);
        let mut app = app.quit_and_open();
        atlas.is_back();
        app.has_nothing_left();
        assert_eq!(atlas.threads().contains(&thread), is_there);
        let is_archive = |kind: &EventKind| matches!(kind, EventKind::Archived { .. });
        assert_eq!(atlas.log(thread).iter().any(is_archive), is_there);
    }
}

#[test]
fn a_new_thread_that_never_went_can_be_thrown_away() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    app.is_cut_off();
    let thread = app.start("Fix the race");
    app.put_away(thread, &archive());
    assert_eq!(app.files(), [""; 0]);
    atlas.is_back();
    app.has_nothing_to_do_later_either();
    assert_eq!(atlas.threads(), []);
}

#[test]
fn two_messages_edited_and_removed_while_replies_are_lost() {
    let atlas = Atlas::new();
    let (mut app, thread) = while_it_works(&atlas);
    atlas.lose_replies();
    let one = app.say(thread, "One");
    app.until("it arrives", |_| atlas.told(thread).len() == 2);
    app.is_cut_off();
    let two = app.say(thread, "Two");
    app.outbox.reword(one, "One, changed", now_ms());
    let mut app = app.quit_and_open();
    app.outbox.reword(two, "Two, changed", now_ms());
    app.outbox.remove(one, now_ms());
    let mut app = app.quit_and_open();
    atlas.is_back();
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    let log = atlas.log(thread);
    assert!(log.contains(&EventKind::MessageRemoved { id: one }));
    assert_eq!(atlas.told(thread)[2..], ["Two, changed"]);
    assert_eq!(
        log.iter()
            .filter(|kind| matches!(kind, EventKind::MessageRemoved { .. }))
            .count(),
        1
    );
    assert_eq!(app.said, []);
}

#[test]
fn an_edit_whose_own_reply_is_lost_isnt_repeated_harmfully() {
    let atlas = Atlas::new();
    let (mut app, thread) = while_it_works(&atlas);
    atlas.lose_replies();
    let id = app.say(thread, "One");
    app.until("it arrives", |_| atlas.told(thread).len() == 2);
    app.outbox.reword(id, "Changed here", now_ms());
    app.is_cut_off();
    atlas.is_back();
    let is_edit = |kind: &EventKind| matches!(kind, EventKind::MessageEdited { .. });
    app.until("edited", |_| atlas.log(thread).iter().any(is_edit));
    app.has_nothing_left();
    app.has_nothing_to_do_later_either();
    assert_eq!(
        atlas
            .log(thread)
            .iter()
            .filter(|kind| is_edit(kind))
            .count(),
        1
    );
}
