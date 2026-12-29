mod atlas;

use atlas::{ASKS, Atlas, TAKES_LONG};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    answers,
    client_state::{self, Changed, ClientState, Happened, Stores},
    drafts::{Brings, Of, Written, Wrote},
    link::{Following, Link, Told},
    now_ms,
    outbox::{self, Before, Gone, Notice, Outbox, Outcome, To, is_starting},
    query::{Fresh, Shows},
    queue,
    reconnect::Connected,
    thread_commands::ToThread,
    usage::EachDayKept,
    webview_inbound::WebviewCall,
};
use meh_link::{
    api::{
        Index, News, NotSent, StartThread,
        extensions::GetExtensions,
        members::{ResumeDevice, SuspendDevice},
        settings::{Change, Named, SetupPart},
        threads::{
            AnswerQuestion, ArchiveThread, DeleteThread, GetBlob, InterruptThread, PinThread,
            RemoveMessage, RenameThread, RestoreThread, SendMessage,
        },
    },
    client::Paired,
    keys::DeviceKey,
    shared::Where,
};
use meh_proto::{
    content::{Block, Data, Looks},
    event::{EventKind, ModelChoice},
    extension::ExtensionMetadata,
    id::{FileId, MessageId, QuestionId, ThreadId},
    thread::Activity,
};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::mpsc::UnboundedReceiver, task::JoinSet};

const LONG_ENOUGH_TO_SEND_IT_AGAIN: Duration = Duration::from_secs(4);

struct App<'a> {
    atlas: &'a Atlas,
    home: PathBuf,
    link: Link,
    index: Index,
    news: Following<Told>,
    is_online: bool,
    has_heard: bool,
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
            outbox,
            ..
        } = self;
        drop((going, news, outbox));
        let paired: Paired = link.paired().clone();
        let key = DeviceKey::load_or_create(&home.join("app.key")).unwrap();
        Self::open(atlas, home, atlas.link_to(paired, key))
    }

    fn goes_on(&mut self) {
        let now = self.atlas.now_ms();
        while let Ok(told) = self.news.news.try_recv() {
            self.has_heard = true;
            match told {
                Told::Reached => {}
                Told::News(news) => {
                    self.is_online = true;
                    if matches!(news, News::All { .. }) {
                        self.outbox.is_back();
                    }
                    self.index.apply(news);
                }
                _ => self.is_online = false,
            }
        }
        while let Some(went) = self.going.try_join_next() {
            let (id, outcome) = went.unwrap();
            self.said.extend(self.outbox.went(id, outcome, now));
        }
        if self.is_online {
            let gateway = self.link.paired().gateway;
            self.gone.extend(
                self.outbox
                    .tidy(&self.index, &BTreeSet::new(), gateway, now),
            );
            for errand in self.outbox.next(&self.index, gateway, now, |_, _| false) {
                let (id, link) = (errand.id, self.link.clone());
                let going = async move { (id, errand.run(link).await) };
                self.going.spawn_on(going, self.atlas.handle());
            }
        }
        self.outbox.show(&mut self.index);
    }

    #[track_caller]
    fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        let atlas = self.atlas;
        atlas.until(what, || {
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
        self.atlas.passes(LONG_ENOUGH_TO_SEND_IT_AGAIN);
        self.goes_on();
        self.until("nothing is on its way", |app| app.going.is_empty());
    }

    fn say(&mut self, thread: ThreadId, text: &str) -> MessageId {
        self.say_all(thread, vec![Block::text(text)])
    }

    fn say_all(&mut self, thread: ThreadId, content: Vec<Block>) -> MessageId {
        let listed = &self.index.threads[&thread];
        let gateway = self.link.paired().gateway;
        let id = self
            .outbox
            .say(gateway, thread, listed, content, self.atlas.now_ms());
        self.goes_on();
        id
    }

    fn start(&mut self, text: &str) -> ThreadId {
        let start = start(self.atlas, text);
        let (thread, gateway) = (start.id, self.link.paired().gateway);
        self.outbox
            .start(gateway, start, Written::default(), self.atlas.now_ms());
        self.goes_on();
        thread
    }

    fn files(&mut self) -> Vec<String> {
        self.outbox.flush();
        let all = std::fs::read_dir(outbox::folder(&self.home));
        let all = all.into_iter().flatten().map(|file| file.unwrap().path());
        all.map(|path| std::fs::read_to_string(path).unwrap())
            .collect()
    }

    #[track_caller]
    fn has_nothing_left(&mut self) {
        self.until("nothing is left", |app| {
            let mut all = std::fs::read_dir(outbox::folder(&app.home))
                .into_iter()
                .flatten()
                .flatten();
            all.next().is_none()
        });
    }

    fn has_finished(&self, thread: ThreadId) -> bool {
        let listed = self.index.threads.get(&thread);
        listed.is_some_and(|it| !is_starting(it) && it.summary.now().doing == Activity::Over)
    }

    fn put_away(&mut self, told: &ToThread) {
        assert!(self.outbox.put_away(told, &self.index, self.atlas.now_ms()));
    }
}

fn start(atlas: &Atlas, text: &str) -> StartThread {
    StartThread {
        id: ThreadId::made_at(atlas.now_ms()),
        on: Where::Anywhere,
        project: atlas.project,
        profile: atlas.profile,
        choice: ModelChoice {
            model: "echo".into(),
            effort: None,
        },
        content: vec![Block::text(text)],
        parent: None,
        sender: None,
        title: None,
        notes: ExtensionMetadata::new(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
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
        app.index.threads[&thread].summary.now().is_in_a_turn()
    });
    app.has_nothing_left();
    (app, thread)
}

fn sent_from_another_device(atlas: &Atlas, thread: ThreadId, text: &str) {
    let id = MessageId::made_at(now_ms());
    atlas.hears(SendMessage {
        thread,
        id,
        content: vec![Block::text(text)],
        seen: None,
    });
}

type PutsAway = fn(ThreadId) -> ToThread;

fn archive(thread: ThreadId) -> ToThread {
    ArchiveThread { thread }.into()
}

fn delete(thread: ThreadId) -> ToThread {
    DeleteThread { thread }.into()
}

fn yes(thread: ThreadId, question: QuestionId) -> AnswerQuestion {
    let answer = "Yes".to_owned();
    AnswerQuestion {
        thread,
        question,
        answer,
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
    atlas.hears(ArchiveThread { thread });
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
    app.outbox.send_now(id, &app.index, atlas.now_ms());
    app.has_nothing_left();
    let all = ["First", "Tests, please", "Now the tests"];
    assert_eq!(atlas.told(thread), all);
}

#[test]
fn a_message_to_a_deleted_thread_goes_with_it() {
    let atlas = Atlas::new();
    let (mut app, thread) = left_waiting(&atlas, "Now the tests");
    atlas.hears(DeleteThread { thread });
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
    atlas.hears(DeleteThread { thread });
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
        looks: Looks::default(),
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
    let asked = GetBlob {
        thread,
        blob: *id,
        from: 0,
        mark: String::new(),
    };
    let came = atlas.handle().block_on(async {
        let mut coming = app.link.passed(&asked).await.unwrap();
        let mut came = vec![];
        while let Some(more) = coming.more().await.unwrap() {
            came.extend(more);
        }
        came
    });
    assert_eq!(came, bytes);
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
    atlas.until("the log is long", || {
        atlas.index().threads[&thread].summary.seq > before + 200
    });
    atlas.hears(SendMessage {
        thread,
        id,
        content: vec![Block::text("Now the tests")],
        seen: None,
    });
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
    app.outbox.reword(first, "Use spaces", None, atlas.now_ms());
    app.outbox.remove(second, atlas.now_ms());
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
            app.outbox.remove(id, atlas.now_ms());
        }
        app.is_cut_off();
        if !is_still_going {
            app.outbox.remove(id, atlas.now_ms());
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
        app.outbox
            .reword(id, "Keep everything", None, atlas.now_ms());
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
    app.outbox.remove(id, atlas.now_ms());
    app.is_cut_off();
    atlas.is_back();
    app.has_nothing_left();
    let remove = RemoveMessage {
        thread,
        message: id,
    };
    let why = "the agent has already taken that message".to_owned();
    assert_eq!(app.said, [Notice::NotChanged(remove.into(), why)]);
}

#[test]
fn a_change_to_a_new_thread_that_did_start_is_for_its_first_message() {
    let atlas = Atlas::new();
    let mut app = App::new(&atlas);
    atlas.lose_replies();
    let thread = app.start(TAKES_LONG);
    app.until("it starts", |_| atlas.told(thread).len() == 1);
    let its = app.outbox.rows(thread, &app.index, "atlas", true)[0].id;
    app.outbox.reword(its, "Be quick", None, atlas.now_ms());
    app.is_cut_off();
    atlas.is_back();
    app.has_nothing_left();
    let [Notice::NotChanged(ToThread::EditMessage(edit), _)] = &app.said[..] else {
        panic!("{:?}", app.said);
    };
    assert_eq!(edit.message, its);
    let is_first =
        |kind: &EventKind| matches!(kind, EventKind::UserMessage { id, .. } if *id == its);
    assert!(atlas.log(thread).iter().any(is_first));
}

#[test]
fn a_new_thread_whose_reply_was_lost_can_be_archived_or_deleted() {
    let ways: [(PutsAway, bool); 2] = [(archive, true), (delete, false)];
    for (put_away, is_there) in ways {
        let atlas = Atlas::new();
        let mut app = App::new(&atlas);
        atlas.lose_replies();
        let thread = app.start(TAKES_LONG);
        app.until("it starts", |_| atlas.told(thread).len() == 1);
        app.is_cut_off();
        app.put_away(&put_away(thread));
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
    app.put_away(&archive(thread));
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
    app.outbox.reword(one, "One, changed", None, atlas.now_ms());
    let mut app = app.quit_and_open();
    app.outbox.reword(two, "Two, changed", None, atlas.now_ms());
    app.outbox.remove(one, atlas.now_ms());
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
    app.outbox.reword(id, "Changed here", None, atlas.now_ms());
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

struct Driven<'a> {
    atlas: &'a Atlas,
    board: ClientState,
    happened: UnboundedReceiver<Happened>,
    news: Following<Told>,
    is_online: bool,
    is_suspended: bool,
    is_refused: bool,
    said: Vec<client_state::Notice>,
}

impl<'a> Driven<'a> {
    fn open(atlas: &'a Atlas, link: Link, home: &Path) -> Self {
        Self::open_with(atlas, link, Stores::open(home).unwrap())
    }

    fn open_with(atlas: &'a Atlas, link: Link, stores: Stores) -> Self {
        let (mut board, happened) = ClientState::new(stores);
        let news = link.follow();
        board.connects(link);
        Self {
            atlas,
            board,
            happened,
            news,
            is_online: false,
            is_suspended: false,
            is_refused: false,
            said: vec![],
        }
    }

    fn quits_and_opens(self, home: &Path) -> Self {
        let paired = self.board.link.as_ref().unwrap().paired().clone();
        let atlas = self.atlas;
        drop(self);
        let key = DeviceKey::load_or_create(&home.join("app.key")).unwrap();
        Self::open(atlas, atlas.link_to(paired, key), home)
    }

    fn is_cut_off(&mut self) {
        self.atlas.cut_off();
        self.until("it's offline", |it| !it.is_online);
    }

    #[track_caller]
    fn until(&mut self, what: &str, is_so: impl Fn(&Self) -> bool) {
        let atlas = self.atlas;
        atlas.until(what, || {
            while let Ok(told) = self.news.news.try_recv() {
                self.is_online = matches!(told, Told::News(_));
                self.is_suspended = matches!(told, Told::Suspended);
                self.is_refused = matches!(told, Told::Refused(_));
                match told {
                    Told::Reached => self.board.reaches(),
                    Told::News(news) => self.board.hears(news),
                    Told::Suspended | Told::Refused(_) => self.board.was_refused(),
                    _ => self.board.is_cut_off(),
                }
            }
            while let Ok(happened) = self.happened.try_recv() {
                let said = self.board.happened(happened).into_iter();
                let isnt_a_drawing = |it: &_| !matches!(it, client_state::Notice::Drawings(_));
                self.said.extend(said.filter(isnt_a_drawing));
            }
            is_so(self)
        });
    }
}

fn asked(atlas: &Atlas) -> (Driven<'_>, PathBuf, ThreadId, QuestionId) {
    let mut app = App::new(atlas);
    let thread = app.start(ASKS);
    let question = |index: &Index| index.threads.get(&thread)?.summary.question;
    app.until("it asks", |app| question(&app.index).is_some());
    app.has_nothing_left();
    let question = question(&app.index).unwrap();
    let App { link, home, .. } = app;
    let mut driven = Driven::open(atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    (driven, home, thread, question)
}

#[test]
fn an_answer_whose_reply_was_lost_is_found_in_its_thread() {
    for quits in [false, true] {
        let atlas = Atlas::new();
        let (mut driven, home, thread, question) = asked(&atlas);
        atlas.lose_replies();
        assert!(driven.board.answer(
            yes(thread, question),
            Some(Wrote::into(Of::Thread(thread), "Yes"))
        ));
        driven.until("it arrives", |_| atlas.answers(thread) == ["Yes"]);
        assert!(answers::file(&home).exists(), "its words are kept");
        if quits {
            driven = driven.quits_and_opens(&home);
        }
        atlas.is_back();
        driven.until("it's found", |it| !it.said.is_empty());
        let [client_state::Notice::Answered(answer)] = &driven.said[..] else {
            panic!("{:?}", driven.said);
        };
        assert_eq!(answer.question, question);
        assert!(!answers::file(&home).exists());
        assert_eq!(atlas.answers(thread), ["Yes"]);
    }
}

#[test]
fn an_answer_given_offline_arrives_once_after_a_quit() {
    for typed in [Some("Yes".to_owned()), None] {
        let atlas = Atlas::new();
        let (mut driven, home, thread, question) = asked(&atlas);
        driven.is_cut_off();
        assert!(driven.board.answer(
            yes(thread, question),
            typed.map(|it| Wrote::into(Of::Thread(thread), it))
        ));
        let mut driven = driven.quits_and_opens(&home);
        assert!(driven.board.answering(thread).unwrap().waits.is_some());
        assert_eq!(atlas.answers(thread), [""; 0]);
        atlas.is_back();
        driven.until("it arrives", |it| !it.said.is_empty());
        let said = &driven.said[..];
        assert!(
            matches!(said, [client_state::Notice::Answered(_)]),
            "{said:?}"
        );
        assert_eq!(atlas.answers(thread), ["Yes"]);
        assert!(!answers::file(&home).exists());
    }
}

#[test]
fn an_answer_another_device_was_quicker_with_comes_back() {
    let atlas = Atlas::new();
    let (mut driven, _, thread, question) = asked(&atlas);
    atlas.hears(AnswerQuestion {
        thread,
        question,
        answer: "No".into(),
    });
    let of = Of::Thread(thread);
    driven.board.types(&of, "Yes\n\nThen this");
    let typed = Some(Wrote::into(of.clone(), "Yes"));
    assert!(driven.board.answer(yes(thread, question), typed));
    assert_eq!(driven.board.drafts().text(&of), "Then this");
    driven.until("it says so", |it| !it.said.is_empty());
    let [client_state::Notice::NotAnswered(answer, _)] = &driven.said[..] else {
        panic!("{:?}", driven.said);
    };
    assert_eq!(answer.typed.as_deref(), Some("Yes"));
    assert_eq!(driven.board.drafts().text(&of), "Yes\n\nThen this");
    assert_eq!(atlas.answers(thread), ["No"]);
}

fn attaches(board: &mut ClientState, of: &Of, name: &str, bytes: &[u8]) -> FileId {
    let keeper = board.drafts().keeper();
    let file = keeper.keep(name, Brings::Bytes(bytes.to_vec()), now_ms());
    let file = file.unwrap();
    let id = file.file.id;
    board.attaches(of, file);
    id
}

#[test]
fn what_you_wrote_offline_is_in_one_place_after_a_quit() {
    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    driven.is_cut_off();
    let of = Of::Thread(thread);
    let goes = attaches(&mut driven.board, &of, "notes.md", b"hi");
    let stays = attaches(&mut driven.board, &of, "later.md", b"not yet");
    driven.board.types(&of, "Read this\n\nAnd then");
    let written = driven.board.drafts().written(&of, "Read this", &[goes]);
    let message = driven.board.write(thread, written.unwrap()).unwrap();
    driven.until("prepared and kept", |it| it.board.outbox().is_kept(message));
    let is_right = |board: &ClientState| {
        let (drafts, sent) = (board.drafts(), board.outbox().get(message).unwrap());
        let left: Vec<_> = drafts.attached(&of).iter().map(|file| file.id).collect();
        assert_eq!((drafts.text(&of), &*left), ("And then", &[stays][..]));
        assert_eq!(sent.content.last(), Some(&Block::text("Read this")));
        assert_eq!(sent.content.len(), 2);
    };
    is_right(&driven.board);
    let mut driven = driven.quits_and_opens(&home);
    is_right(&driven.board);
    atlas.is_back();
    driven.until("it arrives", |_| atlas.told(thread).len() == 2);
}

#[test]
fn a_thread_that_never_went_comes_back_as_you_wrote_it() {
    let atlas = Atlas::new();
    let App { link, home, .. } = App::new(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.state.projects.contains_key(&atlas.project)
    });
    driven.is_cut_off();
    let file = attaches(&mut driven.board, &Of::New, "notes.md", b"hi");
    driven.board.types(&Of::New, "Read this");
    let written = driven
        .board
        .drafts()
        .written(&Of::New, "Read this", &[file])
        .unwrap();
    let start = start(&atlas, "");
    let message = driven.board.start(start, written).unwrap();
    driven.until("prepared and kept", |it| it.board.outbox().is_kept(message));
    assert_eq!(driven.board.drafts().of(&Of::New), None);
    driven.board.types(&Of::New, "Another");
    let of_the_outbox = |home: &Path| {
        let all = std::fs::read_dir(outbox::folder(home)).unwrap().flatten();
        let read = |path: PathBuf| (path.clone(), std::fs::read(path).unwrap());
        all.map(|it| read(it.path())).collect::<Vec<_>>()
    };
    let before = of_the_outbox(&home);
    let back = driven.board.takes_back(message).unwrap();
    assert_eq!(back.text, "Read this");
    for (path, bytes) in before {
        std::fs::write(path, bytes).unwrap();
    }
    let driven = driven.quits_and_opens(&home);
    let is_there_twice = driven.board.outbox().holds(message);
    assert!(!is_there_twice, "a crash came before it left the outbox");
    let drafts = driven.board.drafts();
    assert_eq!(drafts.text(&Of::New), "Read this\n\nAnother");
    let [file] = drafts.attached(&Of::New) else {
        panic!("it's {:?}", drafts.attached(&Of::New));
    };
    assert_eq!(
        (&*file.name, file.read().unwrap()),
        ("notes.md", b"hi".to_vec())
    );
}

#[test]
fn a_comment_that_was_posted_leaves_what_you_typed_since() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    let of = Of::Field {
        thread,
        on: "comment".into(),
    };
    driven.board.types(&of, "Looks good");
    let said = driven.board.drafts().says(&of, "Looks good").unwrap();
    driven.board.types(&of, "Looks good\n\nAlso check this");
    driven.board.has_said(&said);
    assert_eq!(driven.board.drafts().text(&of), "Also check this");
    driven.board.types(&of, "Something else");
    driven.board.has_said(&said);
    assert_eq!(driven.board.drafts().text(&of), "Something else");
}

#[test]
fn what_you_were_writing_goes_with_its_thread() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    let reply = Of::Field {
        thread,
        on: "graph".into(),
    };
    driven.board.types(&Of::Thread(thread), "Never mind");
    driven.board.types(&reply, "Nor this");
    driven.board.types(&Of::New, "This stays");
    driven.board.tell(delete(thread));
    driven.until("it's gone", |it| {
        !it.board.index.threads.contains_key(&thread) && it.board.drafts().of(&reply).is_none()
    });
    let left: Vec<_> = driven.board.drafts().iter().map(|(of, _)| of).collect();
    assert_eq!(left, [&Of::New]);
}

#[test]
fn a_board_sends_what_was_written_offline_and_says_what_wasnt_sent() {
    let atlas = Atlas::new();
    let (app, thread) = with_a_thread(&atlas);
    let App { link, home, .. } = app;
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    let write = |driven: &mut Driven, text: &str| {
        let id = driven.board.write(thread, vec![Block::text(text)]);
        driven.board.send_what_waits();
        id.unwrap()
    };
    write(&mut driven, "Now the tests");
    let second = write(&mut driven, "And the docs");
    let text = "And the site".to_owned();
    let changed = driven.board.change_unsent(
        &WebviewCall::EditMessage {
            message: second,
            text,
        },
        None,
    );
    assert_eq!(changed, Some(Changed::Stays));
    atlas.is_back();
    driven.until("they arrive", |_| atlas.told(thread).len() == 3);
    let all = ["First", "Now the tests", "And the site"];
    assert_eq!(atlas.told(thread), all);

    atlas.cut_off();
    driven.until("it's offline again", |it| !it.is_online);
    write(&mut driven, "One more");
    atlas.hears(ArchiveThread { thread });
    atlas.is_back();
    driven.until("it says so", |it| !it.said.is_empty());
    let [client_state::Notice::NotSent(its, problem)] = &driven.said[..] else {
        panic!("{:?}", driven.said);
    };
    assert_eq!((*its, &*problem.why), (thread, "This thread was archived."));
    assert_eq!(problem.what, "Couldn't send your message to “First”");
    assert_eq!(atlas.told(thread).len(), 3);
}

#[test]
fn what_another_outbox_left_is_taken_over_and_never_sent_twice() {
    let atlas = Atlas::new();
    let (mut app, thread) = with_a_thread(&atlas);
    let seen = app.index.threads[&thread].summary.seq;
    let arrived = app.say(thread, "Now the tests");
    app.has_nothing_left();
    let App { link, home, .. } = app;
    let gateway = link.paired().gateway;
    let [never_went, came_back] = [1, 2].map(|_| MessageId::made_at(now_ms()));
    let mut outbox = Outbox::open(outbox::folder(&home));
    for (id, text, is_yours_to_send) in [
        (arrived, "Now the tests", false),
        (never_went, "And the docs", false),
        (came_back, "And the site", true),
    ] {
        let before = Before {
            gateway,
            id,
            at_ms: now_ms(),
            to: To::Thread { thread, seen },
            content: vec![Block::text(text)],
            is_yours_to_send,
        };
        outbox.take_over(before).unwrap();
    }
    let stores = Stores {
        outbox,
        ..Stores::open(&home).unwrap()
    };
    let mut driven = Driven::open_with(&atlas, link, stores);
    driven.until("only one is left", |it| {
        let rows = it.board.unsent(thread);
        rows.len() == 1 && rows[0].not_sent.is_some()
    });
    assert_eq!(
        atlas.told(thread),
        ["First", "Now the tests", "And the docs"]
    );
    let send = WebviewCall::SendNow { message: came_back };
    assert_eq!(
        driven.board.change_unsent(&send, None),
        Some(Changed::Stays)
    );
    driven.until("it arrives", |_| atlas.told(thread).len() == 4);
    assert_eq!(atlas.told(thread)[3], "And the site");
}

fn at_a_board(atlas: &Atlas) -> Driven<'_> {
    let App { link, home, .. } = App::new(atlas);
    let mut driven = Driven::open(atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.state.projects.contains_key(&atlas.project)
    });
    driven
}

fn named(atlas: &Atlas, name: &str) -> Change {
    Change::Name {
        of: Named::Project(atlas.project),
        name: name.into(),
    }
}

fn its_name(atlas: &Atlas, index: &Index) -> Option<String> {
    let project = index.state.projects.get(&atlas.project);
    project.map(|project| project.name.clone())
}

#[test]
fn settings_changed_offline_show_at_once_and_go_in_order_when_its_back() {
    let atlas = Atlas::new();
    let mut driven = at_a_board(&atlas);
    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    for name in ["web", "site", "docs"] {
        driven.board.change(named(&atlas, name));
        let shown = its_name(&atlas, &driven.board.index);
        assert_eq!(shown.as_deref(), Some(name));
    }
    driven.board.change(Change::AutomaticUpdates { on: false });
    assert_eq!(its_name(&atlas, &atlas.index()).as_deref(), Some("api"));
    atlas.is_back();
    driven.until("they arrive", |_| atlas.index().state.no_updates);
    assert_eq!(its_name(&atlas, &atlas.index()).as_deref(), Some("docs"));
    assert_eq!(driven.said, []);
}

#[test]
fn a_setting_whose_reply_was_lost_goes_again_and_is_kept() {
    let atlas = Atlas::new();
    let mut driven = at_a_board(&atlas);
    atlas.lose_replies();
    driven.board.change(named(&atlas, "web"));
    driven.board.change(Change::AutomaticUpdates { on: false });
    let has_it = |atlas: &Atlas| its_name(atlas, &atlas.index()).as_deref() == Some("web");
    driven.until("the first arrives", |_| has_it(&atlas));
    assert!(!atlas.index().state.no_updates, "the next one waits");
    atlas.is_back();
    driven.until("the next one follows", |_| atlas.index().state.no_updates);
    assert!(has_it(&atlas));
    assert_eq!(driven.said, []);
}

#[test]
fn a_refused_setting_is_undone_with_why_and_the_next_one_still_goes() {
    let atlas = Atlas::new();
    let mut driven = at_a_board(&atlas);
    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    let turns = Change::DeviceTurns {
        device: *driven.board.index.workers.keys().next().unwrap(),
        most: Some(0),
    };
    driven.board.change(vec![named(&atlas, "web"), turns]);
    driven.board.change(Change::AutomaticUpdates { on: false });
    atlas.is_back();
    driven.until("it says so", |it| !it.said.is_empty());
    let [
        client_state::Notice::SettingsAreBack,
        client_state::Notice::Problem(problem),
    ] = &driven.said[..]
    else {
        panic!("{:?}", driven.said);
    };
    assert_eq!(problem.what, "Couldn't change that");
    assert!(!problem.why.is_empty());
    let name = its_name(&atlas, &driven.board.index);
    assert_eq!(name.as_deref(), Some("api"));
    driven.until("the next one goes", |_| atlas.index().state.no_updates);
    let name = its_name(&atlas, &atlas.index());
    assert_eq!(name.as_deref(), Some("api"), "all or none");
}

#[test]
fn a_change_to_what_was_removed_meanwhile_says_so() {
    let atlas = Atlas::new();
    let mut driven = at_a_board(&atlas);
    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    driven.board.change(named(&atlas, "web"));
    atlas.removes_its_project();
    atlas.is_back();
    driven.until("it says so", |it| !it.said.is_empty());
    let Some(client_state::Notice::Problem(problem)) = driven.said.last() else {
        panic!("{:?}", driven.said);
    };
    assert_eq!(problem.why, "that project was removed");
    assert_eq!(its_name(&atlas, &driven.board.index), None);
}

fn why_it_was_undone(driven: &mut Driven) -> String {
    driven.until("it says so", |it| !it.said.is_empty());
    let said = driven.said.drain(..).next_back();
    let Some(client_state::Notice::Problem(problem)) = said else {
        panic!("{said:?}");
    };
    problem.why
}

#[test]
fn a_resume_that_waited_doesnt_undo_a_newer_suspension() {
    let atlas = Atlas::new();
    let device = atlas.has_another_device();
    let mut driven = at_a_board(&atlas);
    let laptop = driven.board.link.as_ref().unwrap().paired().device;
    atlas.knows_its_theirs(laptop);
    let resume = || ResumeDevice {
        device,
        since_ms: None,
    };
    let is_out = |index: &Index| index.state.devices[&device].suspended.is_some();
    atlas.suspends(device);
    driven.until("it shows", |it| is_out(&it.board.index));
    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    driven.board.change(resume());
    assert!(!is_out(&driven.board.index));
    atlas.resumes(device);
    atlas.suspends(device);
    atlas.is_back();
    let why = why_it_was_undone(&mut driven);
    assert_eq!(why, "it was blocked again since");
    assert!(is_out(&atlas.index()) && is_out(&driven.board.index));

    atlas.cut_off();
    driven.until("it's offline", |it| !it.is_online);
    driven.board.change(resume());
    driven.board.change(SuspendDevice { device });
    driven.board.change(resume());
    driven.board.change(Change::AutomaticUpdates { on: false });
    atlas.is_back();
    driven.until("all of it arrives", |_| atlas.index().state.no_updates);
    assert!(!is_out(&atlas.index()), "its own suspension is no surprise");
    assert_eq!(driven.said, []);
}

#[test]
fn a_setting_thats_too_large_is_undone_and_the_next_one_still_goes() {
    let atlas = Atlas::new();
    let mut driven = at_a_board(&atlas);
    driven.board.change(Change::SetUpWorktrees {
        project: atlas.project,
        part: SetupPart::Script(Some("x".repeat(5 << 20))),
    });
    driven.board.change(Change::AutomaticUpdates { on: false });
    let why = why_it_was_undone(&mut driven);
    assert_eq!(why, "64 KB is the most it can be");
    driven.until("the next one goes", |_| atlas.index().state.no_updates);
}

fn with_a_thread_at_a_board(atlas: &Atlas) -> (Driven<'_>, ThreadId) {
    let (App { link, home, .. }, thread) = with_a_thread(atlas);
    let mut driven = Driven::open(atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    (driven, thread)
}

#[test]
fn a_change_to_a_thread_whose_reply_was_lost_stays_and_nobody_says_it_failed() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    let has_both = |index: &Index| {
        let summary = &index.threads[&thread].summary;
        summary.pinned && summary.archived.is_some()
    };
    atlas.lose_replies();
    driven.board.tell(PinThread {
        thread,
        pinned: true,
    });
    driven.board.tell(archive(thread));
    let is_pinned = |index: &Index| index.threads[&thread].summary.pinned;
    driven.until("the first arrives", |_| is_pinned(&atlas.index()));
    driven.until("it's offline", |it| !it.is_online);
    assert!(!has_both(&atlas.index()), "the next one waits its turn");
    assert!(has_both(&driven.board.index), "it still shows them");
    atlas.is_back();
    driven.until("they arrive", |_| has_both(&atlas.index()));
    atlas.passes(LONG_ENOUGH_TO_SEND_IT_AGAIN);
    driven.until("it goes on", |_| true);
    assert!(has_both(&driven.board.index));
    assert_eq!(driven.said, []);
}

#[test]
fn changes_whose_requests_were_lost_go_again_in_order() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    let is_archived = |index: &Index| index.threads[&thread].summary.archived.is_some();
    atlas.goes_silent();
    driven.board.tell(archive(thread));
    driven.board.tell(RestoreThread { thread });
    driven.board.tell(archive(thread));
    driven.until("it's offline", |it| !it.is_online);
    assert!(is_archived(&driven.board.index) && !is_archived(&atlas.index()));
    atlas.is_back();
    let is_archive = |kind: &&EventKind| matches!(kind, EventKind::Archived { .. });
    driven.until("all of it arrives", |_| {
        atlas.log(thread).iter().filter(is_archive).count() == 2
    });
    assert!(is_archived(&atlas.index()) && is_archived(&driven.board.index));
    assert_eq!(driven.said, []);
}

#[test]
fn an_interrupt_whose_request_was_lost_goes_again_and_nobody_says_it_failed() {
    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    atlas.goes_silent();
    let interrupt = InterruptThread {
        thread,
        messages: vec![MessageId::made_at(1)],
        keeps_what_runs: true,
    };
    let ended = RefCell::new(driven.board.tell_and_hear(interrupt.into()));
    let is_kept = || ended.borrow_mut().try_recv() == Ok(client_state::Ended::Done);
    driven.until("the page may keep it as sent", |it| {
        !it.is_online && is_kept()
    });
    driven.board.finish_keeping();
    assert!(queue::file(&home).exists(), "it waits for the gateway");
    atlas.is_back();
    driven.until("it's answered", |_| !queue::file(&home).exists());
    assert_eq!(driven.said, []);
}

fn rename(thread: ThreadId, title: &str) -> RenameThread {
    RenameThread {
        thread,
        title: title.into(),
        was: None,
    }
}

#[test]
fn what_you_changed_offline_arrives_after_a_quit() {
    let atlas = Atlas::new();
    let (app, thread) = with_a_thread(&atlas);
    let App { link, home, .. } = app;
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    driven.is_cut_off();
    driven.board.tell(rename(thread, "Mine"));
    driven.board.tell(archive(thread));
    driven.board.change(named(&atlas, "web"));
    driven.board.finish_keeping();
    let mut driven = driven.quits_and_opens(&home);
    driven.board.recalls();
    let is_changed = |index: &Index| {
        let summary = &index.threads[&thread].summary;
        let is_named = its_name(&atlas, index).as_deref() == Some("web");
        summary.title == "Mine" && summary.archived.is_some() && is_named
    };
    assert!(is_changed(&driven.board.index), "it shows before it's back");
    assert!(!is_changed(&atlas.index()));
    atlas.is_back();
    driven.until("it arrives", |_| is_changed(&atlas.index()));
    driven.until("nothing is left", |_| !queue::file(&home).exists());
    assert_eq!(driven.said, []);
}

#[test]
fn what_a_screen_knew_is_there_after_a_quit_and_asked_again_when_its_back() {
    let atlas = Atlas::new();
    let App { link, home, .. } = App::new(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| !it.board.index.workers.is_empty());
    let usage = driven.board.shows(EachDayKept);
    assert_eq!(usage.now(), Shows::NotYet { is_slow: false });
    driven.until("it's known", |_| usage.now().is() == Fresh::Now);
    let known = usage.now().here().cloned();

    driven.is_cut_off();
    driven.board.finish_keeping();
    let mut driven = driven.quits_and_opens(&home);
    driven.board.recalls();
    let usage = driven.board.shows(EachDayKept);
    assert_eq!(usage.now().here().cloned(), known);
    let says_nothing_new = |it: &Driven| it.board.nothing_new() == "Nothing new.";
    assert!(!says_nothing_new(&driven), "it hasn't asked yet");
    driven.until("it says how old it is", |_| usage.now().as_of().is_some());
    assert!(!says_nothing_new(&driven));
    let missing = driven.board.shows(GetExtensions {});
    assert!(matches!(missing.now(), Shows::Not { .. }));

    atlas.is_back();
    driven.until("it's online", |it| it.is_online);
    assert!(says_nothing_new(&driven));
    driven.until("it's asked again", |_| usage.now().is() == Fresh::Now);
}

#[test]
fn a_name_that_waited_doesnt_undo_a_newer_one() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    driven.is_cut_off();
    driven.board.tell(rename(thread, "Mine"));
    atlas.hears(rename(thread, "Theirs"));
    atlas.is_back();
    let why = why_it_was_undone(&mut driven);
    assert_eq!(why, "it was renamed since");
    assert_eq!(atlas.index().threads[&thread].summary.title, "Theirs");
    let title = |it: &Driven| it.board.index.threads[&thread].summary.title.clone();
    driven.until("it shows theirs", |it| title(it) == "Theirs");
}

#[test]
fn a_thread_is_archived_after_what_you_wrote_in_it() {
    let atlas = Atlas::new();
    let (mut driven, thread) = with_a_thread_at_a_board(&atlas);
    driven.is_cut_off();
    let content = vec![Block::text("Then the docs")];
    driven.board.write(thread, content).unwrap();
    atlas.passes(Duration::from_secs(1));
    driven.board.tell(archive(thread));
    atlas.is_back();
    let is_archived = |index: &Index| index.threads[&thread].summary.archived.is_some();
    driven.until("it's archived", |_| is_archived(&atlas.index()));
    assert_eq!(atlas.told(thread).len(), 2);
    assert_eq!(driven.said, []);
}

#[test]
fn an_app_that_vanished_isnt_taken_for_open() {
    let atlas = Atlas::new();
    let driven = at_a_board(&atlas);
    let is_open = |atlas: &Atlas| {
        let laptop = driven.board.index.apps.keys().copied().max();
        atlas.index().apps[&laptop.unwrap()].online
    };
    atlas.until("it's open", || is_open(&atlas));
    atlas.goes_silent();
    atlas.passes(Duration::from_secs(60));
    assert!(!is_open(&atlas));
}

fn moved_away(atlas: &Atlas, key: &DeviceKey) -> Link {
    let link = atlas.pair(key.clone());
    let paired = Paired {
        addresses: vec!["127.0.0.1:1".into()],
        ..link.paired().clone()
    };
    atlas.link_to(paired, key.clone())
}

#[test]
fn an_app_reconnects_to_its_gateway_at_a_new_address_as_the_same_device() {
    let atlas = Atlas::new();
    let link = moved_away(&atlas, &DeviceKey::generate());
    let laptop = link.paired().device;
    atlas.knows_its_theirs(laptop);
    let before = atlas.index().state.devices;
    let connected = atlas.reconnects(&link, vec!["127.0.0.1:2".into(), atlas.address()]);
    let Ok(Connected::SameDevice(paired)) = connected else {
        panic!("{connected:?}");
    };
    assert_eq!(paired.device, laptop);
    assert_eq!(paired.addresses, [atlas.address(), "127.0.0.1:1".into()]);
    assert_eq!(atlas.index().state.devices, before, "nobody new joined");
}

#[test]
fn an_app_that_was_removed_or_suspended_comes_back_as_a_new_device() {
    for leaves in [Atlas::removes, Atlas::suspends] {
        let atlas = Atlas::new();
        let link = moved_away(&atlas, &DeviceKey::generate());
        leaves(&atlas, link.paired().device);
        let connected = atlas.reconnects(&link, vec![atlas.address()]);
        let Ok(Connected::NewDevice(paired)) = connected else {
            panic!("{connected:?}");
        };
        assert!(link.paired().is_same_gateway(&paired));
    }
}

#[test]
fn an_app_in_doubt_gets_a_new_key_only_if_that_one_is_trusted() {
    let atlas = Atlas::new();
    let link = moved_away(&atlas, &DeviceKey::generate());
    let before = atlas.index().state.devices;
    let refused = atlas.reconnects(&link, vec![atlas.address()]).unwrap_err();
    assert!(refused.contains("in the app on desktop."), "{refused}");
    assert_eq!(atlas.index().state.devices, before, "the new device left");

    atlas.only_app_leaves();
    let connected = atlas.reconnects(&link, vec![atlas.address()]);
    let Ok(Connected::NewDevice(paired)) = connected else {
        panic!("{connected:?}");
    };
    assert!(link.paired().is_same_gateway(&paired));
    let devices = atlas.index().state.devices;
    assert!(devices[&paired.device].concerns.is_empty());
    assert!(
        devices.contains_key(&link.paired().device),
        "someone else decides about the old one"
    );
}

#[test]
fn a_gateway_that_claims_the_id_of_an_apps_own_isnt_taken_for_it() {
    let (atlas, other) = (Atlas::new(), Atlas::new());
    let key = DeviceKey::generate();
    let claimed = other.pair(key.clone()).paired().gateway;
    let paired = Paired {
        gateway: claimed,
        ..moved_away(&atlas, &key).paired().clone()
    };
    let link = atlas.link_to(paired, key);
    let connected = other.reconnects(&link, vec![other.address()]);
    let Ok(Connected::NewDevice(paired)) = connected else {
        panic!("{connected:?}");
    };
    assert_eq!(paired.gateway, claimed);
    assert!(!link.paired().is_same_gateway(&paired));
}

#[test]
fn an_app_that_recognizes_its_gateway_only_after_pairing_stays_the_same_device() {
    let atlas = Atlas::new();
    let link = moved_away(&atlas, &DeviceKey::generate());
    let laptop = link.paired().device;
    atlas.knows_its_theirs(laptop);
    let before = atlas.index().state.devices;
    let connected = atlas.reconnects(&link, vec!["127.0.0.1:2".into()]);
    let Ok(Connected::SameDevice(paired)) = connected else {
        panic!("{connected:?}");
    };
    assert_eq!(paired.device, laptop);
    assert_eq!(atlas.index().state.devices, before, "the new device left");
}

#[test]
fn a_blocked_device_keeps_data_across_restart_and_sends_once_when_unblocked() {
    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let device = link.paired().device;
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    driven.is_cut_off();
    driven.board.types(&Of::Thread(thread), "Keep this draft");
    driven
        .board
        .write(thread, vec![Block::text("Send once after unblock")])
        .unwrap();
    driven.board.finish_keeping();

    atlas.suspends(device);
    atlas.is_back();
    driven.until("it's blocked", |it| it.is_suspended);
    assert_eq!(
        driven.board.drafts().text(&Of::Thread(thread)),
        "Keep this draft"
    );
    assert_eq!(driven.board.unsent(thread).len(), 1);
    assert_eq!(atlas.told(thread), ["First"]);

    let mut driven = driven.quits_and_opens(&home);
    driven.board.recalls();
    driven.until("still blocked after restart", |it| it.is_suspended);
    assert_eq!(
        driven.board.drafts().text(&Of::Thread(thread)),
        "Keep this draft"
    );
    assert_eq!(driven.board.unsent(thread).len(), 1);
    assert_eq!(atlas.told(thread), ["First"]);

    atlas.hears(ResumeDevice {
        device,
        since_ms: None,
    });
    driven.until("it arrives after unblock", |_| {
        atlas.told(thread).len() == 2
    });
    driven.until("nothing left unsent", |it| {
        it.board.unsent(thread).is_empty()
    });
    assert_eq!(atlas.told(thread), ["First", "Send once after unblock"]);
    assert_eq!(
        driven.board.drafts().text(&Of::Thread(thread)),
        "Keep this draft"
    );
}

#[test]
fn a_removed_device_paired_with_same_gateway_keeps_data_and_sends_once() {
    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let device = link.paired().device;
    let old_paired = link.paired().clone();
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    driven.is_cut_off();
    driven.board.types(&Of::Thread(thread), "Survives removal");
    driven
        .board
        .write(thread, vec![Block::text("Send once after re-pair")])
        .unwrap();
    driven.board.finish_keeping();

    atlas.removes(device);
    atlas.is_back();
    driven.until("it's removed", |it| it.is_refused);
    assert_eq!(
        driven.board.drafts().text(&Of::Thread(thread)),
        "Survives removal"
    );
    assert_eq!(driven.board.unsent(thread).len(), 1);
    assert_eq!(atlas.told(thread), ["First"]);
    drop(driven);

    let new_key = DeviceKey::generate();
    let new_link = atlas.pair(new_key);
    assert!(old_paired.is_same_gateway(new_link.paired()));
    let mut driven = Driven::open(&atlas, new_link, &home);
    driven.until("it arrives after re-pair", |_| {
        atlas.told(thread).len() == 2
    });
    driven.until("nothing left unsent", |it| {
        it.board.unsent(thread).is_empty()
    });
    assert_eq!(atlas.told(thread), ["First", "Send once after re-pair"]);
    assert_eq!(
        driven.board.drafts().text(&Of::Thread(thread)),
        "Survives removal"
    );
}

#[test]
fn pairing_with_a_different_gateway_leaves_nothing_from_the_old_one() {
    let (atlas, other) = (Atlas::new(), Atlas::new());
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let old_paired = link.paired().clone();
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    driven.is_cut_off();
    driven.board.types(&Of::Thread(thread), "Old gateway draft");
    driven
        .board
        .write(thread, vec![Block::text("Old gateway message")])
        .unwrap();
    driven.board.finish_keeping();

    let new_link = other.pair(DeviceKey::generate());
    assert!(!old_paired.is_same_gateway(new_link.paired()));
    driven.board.forgets();
    drop(driven);

    let mut driven = Driven::open(&other, new_link, &home);
    driven.until("it's online on the new gateway", |it| it.is_online);
    assert!(!driven.board.index.threads.contains_key(&thread));
    assert_eq!(driven.board.drafts().text(&Of::Thread(thread)), "");
    assert!(driven.board.unsent(thread).is_empty());
    assert_eq!(atlas.told(thread), ["First"]);
}

#[test]
fn sending_png_and_bmp_clears_draft_keeps_stable_blob_ids_and_delivers() {
    use meh_client::pending_messages::{ReadBlob, Sending};
    use meh_proto::content::{Data, Size};

    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    let of = Of::Thread(thread);
    let mut png = vec![0u8; 64 * 1024];
    png[..24].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x07\x80\0\0\x04\x38");
    let mut bmp = vec![0xABu8; 64 * 1024];
    bmp[..2].copy_from_slice(b"BM");
    let png_id = attaches(&mut driven.board, &of, "shot.png", &png);
    let bmp_id = attaches(&mut driven.board, &of, "capture.bmp", &bmp);
    driven.board.types(&of, "Look at both images");

    let written = driven
        .board
        .drafts()
        .written(&of, "Look at both images", &[png_id, bmp_id])
        .unwrap();
    let id = driven.board.write(thread, written).unwrap();
    assert_eq!(driven.board.drafts().text(&of), "");
    assert!(driven.board.drafts().attached(&of).is_empty());

    let mut sending = Sending::default();
    let rows = driven.board.unsent(thread);
    assert!(sending.update(thread, rows, driven.board.outbox(), &driven.board.index));
    let items = sending.items(thread);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].content.len(), 3);
    let Block::Image {
        mime,
        data:
            Data::Blob {
                id: png_blob,
                bytes: png_bytes,
                text: false,
            },
        looks,
        ..
    } = &items[0].content[0]
    else {
        panic!("expected image block: {:?}", items[0].content[0]);
    };
    assert_eq!(mime, "image/png");
    assert_eq!(*png_bytes, png.len() as u64);
    assert_eq!(
        looks.size,
        Some(Size {
            width: 1920,
            height: 1080
        })
    );
    let Block::Resource {
        mime: bmp_mime,
        data:
            Data::Blob {
                id: bmp_blob,
                bytes: bmp_bytes,
                text: false,
            },
        ..
    } = &items[0].content[1]
    else {
        panic!("expected resource block: {:?}", items[0].content[1]);
    };
    assert_eq!(bmp_mime, "application/octet-stream");
    assert_eq!(*bmp_bytes, bmp.len() as u64);
    let (png_blob, bmp_blob) = (*png_blob, *bmp_blob);

    driven.until("prepared and kept", |it| it.board.outbox().is_kept(id));
    let rows = driven.board.unsent(thread);
    sending.update(thread, rows, driven.board.outbox(), &driven.board.index);
    let items = sending.items(thread);
    if !items.is_empty() {
        let Block::Image {
            data: Data::Blob { id: after_png, .. },
            ..
        } = &items[0].content[0]
        else {
            panic!();
        };
        let Block::Resource {
            data: Data::Blob { id: after_bmp, .. },
            ..
        } = &items[0].content[1]
        else {
            panic!();
        };
        assert_eq!((*after_png, *after_bmp), (png_blob, bmp_blob));
        match sending.blob(png_blob).unwrap().read() {
            ReadBlob::Bytes(mime, bytes) => {
                assert_eq!(mime, "image/png");
                assert_eq!(bytes, png);
            }
            _ => panic!("expected readable png blob"),
        }
    }

    driven.until("delivered", |_| atlas.told(thread).len() == 2);
    assert_eq!(atlas.told(thread), ["First", "Look at both images"]);
}

#[test]
fn taking_back_a_new_thread_before_preparation_finishes_keeps_attached_files() {
    let atlas = Atlas::new();
    let App { link, home, .. } = App::new(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.state.projects.contains_key(&atlas.project)
    });
    driven.is_cut_off();
    let file = attaches(&mut driven.board, &Of::New, "capture.bmp", b"BM123456");
    driven.board.types(&Of::New, "Check this");
    let written = driven
        .board
        .drafts()
        .written(&Of::New, "Check this", &[file])
        .unwrap();
    let message = driven.board.start(start(&atlas, ""), written).unwrap();
    let back = driven.board.takes_back(message).unwrap();
    assert_eq!(back.text, "Check this");
    let driven = driven.quits_and_opens(&home);
    assert!(!driven.board.outbox().holds(message));
    assert_eq!(driven.board.drafts().text(&Of::New), "Check this");
    let [restored] = driven.board.drafts().attached(&Of::New) else {
        panic!(
            "expected restored file: {:?}",
            driven.board.drafts().attached(&Of::New)
        );
    };
    assert_eq!(restored.name, "capture.bmp");
    assert_eq!(restored.read().unwrap(), b"BM123456");
}

#[test]
fn flush_drafts_reports_prepare_failure_notices() {
    let atlas = Atlas::new();
    let (App { link, home, .. }, thread) = with_a_thread(&atlas);
    let mut driven = Driven::open(&atlas, link, &home);
    driven.until("it's online", |it| {
        it.board.index.threads.contains_key(&thread)
    });
    let of = Of::Thread(thread);
    let file_id = attaches(&mut driven.board, &of, "missing.bmp", b"BM123456");
    let path = driven.board.drafts().attached(&of)[0]
        .path()
        .unwrap()
        .to_path_buf();
    let written = driven
        .board
        .drafts()
        .written(&of, "Send it", &[file_id])
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    driven.board.write(thread, written).unwrap();
    driven.board.flush_drafts();
    driven.until("notice delivered", |it| !it.said.is_empty());
    assert!(matches!(
        driven.said.as_slice(),
        [client_state::Notice::NotSent(t, _)] if *t == thread
    ));
}
