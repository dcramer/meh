use super::{
    errand::{Since, There},
    *,
};
use crate::sidebar::{State, tests::Bench};
use errand::is_final;
use meh_link::{
    api::{ErrorCode, WorkerInfo},
    client::ClientError,
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, Profile},
};
use meh_proto::{
    content::Data,
    event::{Archived, ModelChoice},
    extension::Notes,
    id::{ProfileId, QuestionId},
    profile::{Account, Harness},
};
use std::fs;

const WRITTEN: u64 = 1_000_000;
const MINUTE: u64 = 60 * 1000;

struct Trial {
    home: meh_testing::Folder,
    outbox: Outbox,
    bench: Bench,
    here: DeviceId,
}

fn device(n: u64) -> DeviceId {
    DeviceId::made_at(n)
}

fn said(text: &str) -> Vec<Block> {
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64("aGk=".into()),
        name: Some("race.png".into()),
        size: None,
    };
    vec![picture, Block::text(text)]
}

fn message(seq: u64, id: MessageId, device: Option<DeviceId>, text: &str) -> Event {
    let content = vec![Block::text(text)];
    let kind = EventKind::UserMessage {
        id,
        content,
        device,
        queued: false,
        from: None,
    };
    event(seq, kind)
}

fn event(seq: u64, kind: EventKind) -> Event {
    let at_ms = WRITTEN + seq;
    Event { seq, at_ms, kind }
}

impl Trial {
    fn new() -> Self {
        let home = meh_testing::Folder::new();
        Self {
            outbox: Outbox::open(folder(&home)),
            home,
            bench: Bench::new(),
            here: device(21),
        }
    }

    fn gateway(&self) -> DeviceId {
        self.bench.worker
    }

    fn reopen(&mut self) {
        self.outbox = Outbox::open(folder(&self.home));
    }

    fn thread(&mut self) -> ThreadId {
        self.bench.thread("Fix the race", |summary| summary.seq = 4)
    }

    fn say(&mut self, thread: ThreadId, text: &str) -> MessageId {
        self.say_at(WRITTEN, thread, text)
    }

    fn say_at(&mut self, now_ms: u64, thread: ThreadId, text: &str) -> MessageId {
        let summary = self.bench.index.threads[&thread].summary.clone();
        let gateway = self.gateway();
        self.outbox
            .say(gateway, thread, &summary, said(text), now_ms)
    }

    fn can_start(&mut self, profile: ProfileId) {
        let (gateway, project) = (self.gateway(), self.bench.project);
        let info = self.bench.index.workers.get_mut(&gateway).unwrap();
        (info.projects.has, info.agents.profiles) = ([project].into(), [profile].into());
        let state = &mut self.bench.index.state;
        let device = Device {
            name: "atlas".into(),
            kind: DeviceKind::Computer,
            key: DeviceKey::generate().public(),
            gateway: None,
            tags: BTreeSet::new(),
            group: None,
            no_threads: false,
            most_turns: None,
            suspended: None,
            concerns: Default::default(),
        };
        state.devices.insert(gateway, device);
        let shared = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
            },
            group: None,
        };
        state.profiles.insert(profile, shared);
    }

    fn start(&mut self, text: &str) -> (ThreadId, MessageId) {
        self.can_start(ProfileId::made_at(1));
        let profile = *self.bench.index.state.profiles.keys().next().unwrap();
        let start = StartThread {
            id: ThreadId::made_at(WRITTEN),
            on: Where::Anywhere,
            project: self.bench.project,
            profile,
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            content: said(text),
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
        };
        let (thread, gateway) = (start.id, self.gateway());
        let id = self.outbox.start(gateway, start, gateway, WRITTEN);
        (thread, id)
    }

    fn next(&mut self, now_ms: u64) -> Vec<Errand> {
        self.outbox.next(&self.bench.index, self.here, now_ms)
    }

    fn only(&mut self, now_ms: u64) -> Errand {
        let mut errands = self.next(now_ms);
        assert_eq!(errands.len(), 1, "{errands:?}");
        errands.remove(0)
    }

    fn files(&self) -> Vec<String> {
        let all = fs::read_dir(folder(&self.home)).into_iter().flatten();
        let mut names: Vec<_> = all
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn row(&self, thread: ThreadId) -> Row {
        let mut rows = self.outbox.rows(thread, &self.bench.index, "atlas", true);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }
}

fn judge(errand: &Errand, events: &[Event]) -> Option<Outcome> {
    let mut since = Since::default();
    let there = errand.read(events, &mut since);
    errand.judge(there, &since)
}

fn told(owed: Owed) -> Outcome {
    let refused = None;
    Outcome::Told { owed, refused }
}

fn as_written() -> Outcome {
    Outcome::Arrived { as_written: true }
}

fn archive() -> ThreadCommand {
    ThreadCommand::Archive {
        drop_folders: vec![],
    }
}

#[test]
fn a_message_and_its_picture_outlive_the_app_until_they_arrive() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Look at this");
    assert_eq!(trial.only(WRITTEN).id, id);

    trial.reopen();
    let again = trial.only(WRITTEN + MINUTE);
    assert_eq!((again.id, &again.content), (id, &said("Look at this")));
    assert!(again.looks_first, "it may have arrived before the app quit");
    trial.outbox.went(id, as_written(), WRITTEN);
    assert_eq!(trial.files(), [""; 0]);
    trial.reopen();
    assert!(trial.next(WRITTEN).is_empty());
}

#[test]
fn a_new_thread_outlives_the_app_on_the_device_it_was_shown_on() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let worker = trial.gateway();
    trial.reopen();
    let errand = trial.only(WRITTEN + MINUTE);
    let To::NewThread(start) = &errand.to else {
        panic!("{errand:?}");
    };
    assert_eq!((start.id, errand.id), (thread, id));
    assert_eq!(start.on, Where::Computer { id: worker });
    let chosen = trial.outbox.get(id).unwrap().chosen.clone();
    assert_eq!(chosen, Some(Where::Anywhere), "what they picked");
    assert_eq!(errand.content, said("Fix the race"));
}

#[cfg(unix)]
#[test]
fn only_you_can_read_what_waits() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let folder = folder(&trial.home);
    assert_eq!(mode(folder.join(format!("{id}.json"))), 0o600);
    assert_eq!(mode(folder), 0o700);
}

#[test]
fn a_file_it_cant_read_never_stops_the_others() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Still here");
    let folder = folder(&trial.home);
    fs::write(folder.join("broken.json"), "{not json").unwrap();
    fs::write(folder.join("half.new"), "{\"id\":").unwrap();
    fs::create_dir(folder.join("odd.json")).unwrap();
    let old = folder.join("old.json");
    fs::write(&old, "{}").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 60 * 60);
    let file = fs::File::options().write(true).open(&old).unwrap();
    file.set_modified(long_ago).unwrap();
    trial.reopen();
    assert_eq!(trial.only(WRITTEN).id, id);
    assert_eq!(
        trial.files(),
        [
            format!("{id}.json"),
            "broken.json".into(),
            "odd.json".into()
        ]
    );
}

#[test]
fn a_full_disk_doesnt_stop_it_going_and_says_so_once_if_it_waits() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    fs::create_dir_all(&trial.home).unwrap();
    fs::write(folder(&trial.home), "in the way").unwrap();
    let id = trial.say(thread, "Go on");
    assert_eq!(trial.only(WRITTEN).id, id);
    assert_eq!(trial.outbox.couldnt_keep(), None, "it's on its way");
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert!(trial.outbox.couldnt_keep().is_some());
    assert_eq!(trial.outbox.couldnt_keep(), None);
    fs::remove_file(folder(&trial.home)).unwrap();
    trial.only(WRITTEN + MINUTE);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert_eq!(trial.files(), [format!("{id}.json")]);
}

#[test]
fn a_message_just_sent_goes_straight_away_and_one_that_waited_looks_first() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    assert!(!trial.only(WRITTEN).looks_first);
    assert!(trial.next(WRITTEN).is_empty(), "it's already going");
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert!(trial.next(WRITTEN + 1000).is_empty(), "not again at once");
    assert!(trial.only(WRITTEN + 3000).looks_first);

    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Typed while the device was away");
    assert!(trial.only(WRITTEN + MINUTE).looks_first);

    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Typed while the gateway was away");
    trial.outbox.is_back();
    assert!(trial.only(WRITTEN).looks_first);
}

#[test]
fn it_waits_for_the_threads_device() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let worker = trial.gateway();
    let set = |trial: &mut Trial, online| {
        trial.bench.index.workers.get_mut(&worker).unwrap().online = online;
    };
    set(&mut trial, false);
    assert!(trial.next(WRITTEN).is_empty());
    set(&mut trial, true);
    assert_eq!(trial.next(WRITTEN).len(), 1);
}

#[test]
fn a_removal_waits_for_the_threads_device_and_for_nothing_else() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say(thread, "First");
    let second = trial.say_at(WRITTEN + 1, thread, "Second");
    trial.reopen();
    trial.outbox.remove(second, WRITTEN);
    let worker = trial.gateway();
    let info = trial.bench.index.workers.get_mut(&worker).unwrap();
    info.online = false;
    assert!(trial.next(WRITTEN).is_empty());
    let info = trial.bench.index.workers.get_mut(&worker).unwrap();
    info.online = true;
    let went = trial.next(WRITTEN);
    let went: Vec<_> = went.iter().map(|it| (it.id, it.owed)).collect();
    assert_eq!(went, [(first, None), (second, Some(Owed::Remove))]);
}

#[test]
fn what_waits_goes_at_once_when_the_gateway_is_back() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.only(WRITTEN);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert!(trial.next(WRITTEN + 1).is_empty());
    trial.outbox.is_back();
    assert_eq!(trial.only(WRITTEN + 1).id, id);
}

#[test]
fn messages_to_one_thread_keep_their_order() {
    let mut trial = Trial::new();
    let (thread, other) = (trial.thread(), trial.thread());
    let first = trial.say(thread, "First");
    let second = trial.say(thread, "Second");
    let elsewhere = trial.say(other, "Elsewhere");
    let ids = |errands: Vec<Errand>| errands.iter().map(|it| it.id).collect::<Vec<_>>();
    assert_eq!(ids(trial.next(WRITTEN)), [first, elsewhere]);
    trial.outbox.went(first, Outcome::Unsure, WRITTEN);
    assert!(trial.next(WRITTEN).is_empty(), "the second waits its turn");
    assert_eq!(ids(trial.next(WRITTEN + MINUTE)), [first]);
    trial.outbox.went(first, as_written(), WRITTEN);
    assert_eq!(ids(trial.next(WRITTEN)), [second]);
}

#[test]
fn it_reads_what_happened_since_before_going() {
    let mut trial = Trial::new();
    let question = QuestionId::made_at(5);
    let thread = trial.bench.thread("Fix the race", |summary| {
        (summary.seq, summary.question) = (4, Some(question));
    });
    let id = trial.say(thread, "Now the tests");
    trial.reopen();
    let errand = trial.only(WRITTEN + MINUTE);
    let other = |seq, device| message(seq, MessageId::made_at(9), device, "Another");
    let asked = |id| {
        let kind = EventKind::Asked {
            id,
            question: "Which one?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        event(6, kind)
    };
    let archived = || {
        let why = Archived::Merged;
        event(7, EventKind::Archived { why })
    };
    let judge = |events: &[Event]| judge(&errand, events);
    let no = |why| Some(Outcome::NotSent(why));

    assert_eq!(judge(&[]), None);
    assert_eq!(judge(&[other(5, None)]), None, "a thread wrote that");
    assert_eq!(judge(&[other(5, Some(trial.here))]), None);
    assert_eq!(judge(&[other(5, Some(device(3)))]), no(NotSent::MovedOn));
    assert_eq!(judge(&[asked(question)]), no(NotSent::Asked));
    assert_eq!(judge(&[asked(QuestionId::made_at(4))]), None, "answered");
    assert_eq!(judge(&[archived()]), no(NotSent::Archived));
    assert_eq!(judge(&[archived(), event(8, EventKind::Restored)]), None);

    let here = Some(trial.here);
    let ours = message(5, id, here, "Now the tests");
    assert_eq!(judge(&[ours, archived()]), Some(as_written()));
    let as_it_was = message(5, id, here, "Before it was changed");
    let changed = Outcome::Arrived { as_written: false };
    assert_eq!(judge(&[as_it_was]), Some(changed));
}

#[test]
fn it_goes_by_itself_however_long_it_waited() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.reopen();
    let month = 30 * 24 * 60 * MINUTE;
    let (gateway, later) = (trial.gateway(), WRITTEN + month);
    assert_eq!(trial.outbox.tidy(&trial.bench.index, gateway, later), []);
    let errand = trial.only(later);
    assert_eq!(judge(&errand, &[]), None);
    let ours = message(5, id, Some(trial.here), "Go on");
    assert_eq!(judge(&errand, &[ours]), Some(as_written()));
}

#[test]
fn what_an_older_version_gave_up_on_stays_yours_to_send() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    let file = folder(&trial.home).join(format!("{id}.json"));
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    old["not_sent"] = "too_late".into();
    old.as_object_mut().unwrap().remove("is_left_over").unwrap();
    fs::write(&file, old.to_string()).unwrap();
    trial.reopen();
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(
        trial.row(thread).not_sent.as_deref(),
        Some("An older version of meh didn't send it.")
    );
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    assert_eq!(judge(&trial.only(WRITTEN), &[]), None);
}

#[test]
fn what_was_taken_over_as_yours_goes_only_once_you_send_it() {
    let mut trial = Trial::new();
    let (thread, id) = (trial.thread(), MessageId::made_at(WRITTEN));
    let before = Before {
        gateway: trial.gateway(),
        id,
        at_ms: WRITTEN,
        to: To::Thread {
            thread,
            after: 4,
            seen: 4,
        },
        content: said("Go on"),
        is_yours_to_send: true,
    };
    trial.outbox.take_over(before).unwrap();
    trial.reopen();
    let errand = trial.only(WRITTEN);
    let ours = message(5, id, Some(trial.here), "Go on");
    assert_eq!(judge(&errand, &[ours]), Some(as_written()));
    let outcome = judge(&errand, &[]).unwrap();
    assert_eq!(outcome, Outcome::NotSent(NotSent::LeftOver));
    trial.outbox.went(id, outcome, WRITTEN);
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    trial.reopen();
    assert_eq!(judge(&trial.only(WRITTEN), &[]), None);
}

#[test]
fn what_wasnt_sent_stays_until_you_say_what_to_do() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.only(WRITTEN);
    let why = NotSent::Archived;
    let said_so = trial
        .outbox
        .went(id, Outcome::NotSent(why.clone()), WRITTEN);
    assert_eq!(said_so, Some(Notice::NotSent(thread, why)));
    trial.reopen();
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(trial.outbox.not_sent(), BTreeSet::from([thread]));
    assert_eq!(
        trial.row(thread).not_sent.as_deref(),
        Some("This thread was archived.")
    );

    trial
        .bench
        .index
        .threads
        .get_mut(&thread)
        .unwrap()
        .summary
        .seq = 7;
    let much_later = WRITTEN + 300 * MINUTE;
    trial.outbox.send_now(id, &trial.bench.index, much_later);
    trial.reopen();
    let errand = trial.only(much_later);
    assert_eq!(errand.id, id);
    assert_eq!(
        errand.to,
        To::Thread {
            thread,
            after: 7,
            seen: 7
        }
    );

    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(id, archived, much_later);
    trial.outbox.remove(id, much_later);
    assert_eq!(trial.files(), [""; 0]);
    assert!(trial.next(much_later + MINUTE).is_empty());
}

#[test]
fn rewording_keeps_the_id_and_the_picture() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go onn");
    trial.outbox.reword(id, " Go on ", WRITTEN);
    trial.reopen();
    let errand = trial.only(WRITTEN);
    assert_eq!((errand.id, errand.content), (id, said("Go on")));
}

#[test]
fn a_no_is_told_from_no_answer() {
    let refused = |code| ClientError::Refused {
        code,
        message: "linux-01 has no room left".into(),
    };
    for no in [ErrorCode::Refused, ErrorCode::TooLarge] {
        assert!(is_final(&refused(no)), "{no:?}");
    }
    for unsure in [
        ErrorCode::SignedOut,
        ErrorCode::NotPaired,
        ErrorCode::NoThread,
        ErrorCode::Moved,
        ErrorCode::Suspended,
        ErrorCode::Failed,
        ErrorCode::Offline,
        ErrorCode::TooSlow,
    ] {
        assert!(!is_final(&refused(unsure)), "{unsure:?}");
    }
    assert!(!is_final(&ClientError::Lost));
    let no = || refused(ErrorCode::Refused);
    let why = NotSent::Refused(no().to_string());
    assert_eq!(Outcome::from(no()), Outcome::NotSent(why.clone()));
    assert_eq!(why.why(), "Linux-01 has no room left.");
}

#[test]
fn a_message_goes_with_its_thread() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let (here, now) = (trial.gateway(), WRITTEN + MINUTE);
    let index = &mut trial.bench.index;
    assert_eq!(trial.outbox.tidy(index, here, now), []);
    index.threads.remove(&thread);
    assert_eq!(trial.outbox.tidy(index, here, now), [Gone::Thread]);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn a_message_on_its_way_to_a_deleted_thread_goes_once_that_fails() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    assert_eq!(trial.next(WRITTEN).len(), 1);
    let (here, now) = (trial.gateway(), WRITTEN + MINUTE);
    let index = &mut trial.bench.index;
    index.threads.remove(&thread);
    assert_eq!(trial.outbox.tidy(index, here, now), []);
    trial.outbox.went(id, Outcome::Unsure, now);
    assert_eq!(trial.outbox.tidy(index, here, now), [Gone::Thread]);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn another_gateways_message_stays_a_week_and_never_goes_here() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let listed = trial.bench.index.threads.remove(&thread).unwrap();
    let (other, day) = (device(8), 24 * 60 * MINUTE);
    let index = &trial.bench.index;
    assert_eq!(trial.outbox.tidy(index, other, WRITTEN + 6 * day), []);
    assert!(trial.next(WRITTEN).is_empty());

    trial.bench.index.threads.insert(thread, listed);
    let its = &trial.bench.index;
    let moved = trial.outbox.tidy(its, other, WRITTEN + 8 * day);
    assert_eq!(moved, [], "this gateway took the thread over");
    assert_eq!(trial.files().len(), 1);
    trial.bench.index.threads.clear();
    let index = &trial.bench.index;
    let gone = trial.outbox.tidy(index, other, WRITTEN + 8 * day);
    assert_eq!(gone, [Gone::Thread], "it's this gateway's now");
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_waits_for_another_gateway_isnt_counted_and_is_told_about_when_it_goes() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let (here, other) = (trial.gateway(), device(8));
    let waiting = [here, other].map(|gateway| trial.outbox.waiting(gateway));
    assert_eq!(waiting, [1, 0]);
    trial.bench.index.threads.clear();
    let later = WRITTEN + 8 * 24 * 60 * MINUTE;
    let gone = trial.outbox.tidy(&trial.bench.index, other, later);
    assert_eq!(gone, [Gone::Gateway]);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn a_device_that_was_removed_keeps_nothing_it_couldnt_send() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Where the keys are");
    trial.start("Fix the race");
    let id = trial.say(thread, "Changed there meanwhile");
    trial.next(WRITTEN);
    fs::write(folder(&trial.home).join("damaged.json"), b"{").unwrap();
    let elsewhere = device(8);
    let summary = trial.bench.index.threads[&thread].summary.clone();
    let its = trial
        .outbox
        .say(elsewhere, thread, &summary, said("Go on"), WRITTEN);

    trial.outbox.was_refused_by(trial.gateway());
    assert_eq!(trial.files(), [format!("{its}.json")]);
    assert_eq!(trial.outbox.went(id, Outcome::Unsure, WRITTEN), None);
    trial.reopen();
    assert!(trial.outbox.holds(its), "another gateway still knows it");
}

#[test]
fn what_arrived_isnt_the_outboxs_to_change() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.only(WRITTEN);
    assert!(trial.outbox.holds(id));
    trial.outbox.went(id, as_written(), WRITTEN);
    assert!(!trial.outbox.holds(id));
    assert!(trial.row(thread).busy, "it shows until the log has it");
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(
        trial.outbox.rows(thread, &trial.bench.index, "atlas", true),
        []
    );
}

#[test]
fn a_change_made_while_it_goes_follows_it_across_a_restart() {
    for reply_was_lost in [false, true] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let id = trial.say(thread, "Delete the old tests");
        trial.only(WRITTEN);
        trial.outbox.reword(id, "Keep the old tests", WRITTEN);
        if reply_was_lost {
            trial.reopen();
            let again = trial.only(WRITTEN + MINUTE);
            let first = message(6, id, Some(trial.here), "Delete the old tests");
            let outcome = judge(&again, &[first]).unwrap();
            assert_eq!(outcome, Outcome::Arrived { as_written: false });
            trial.outbox.went(id, outcome, WRITTEN);
        } else {
            trial.outbox.went(id, as_written(), WRITTEN);
        }
        assert!(
            trial.outbox.holds(id),
            "a newer change has to come after it"
        );
        assert!(!trial.outbox.is_unsent(id));
        trial.reopen();
        let edit = trial.only(WRITTEN + 90 * MINUTE);
        assert_eq!(edit.owed, Some(Owed::Edit));
        assert_eq!(edit.content, said("Keep the old tests"));
        trial.outbox.went(id, told(Owed::Edit), WRITTEN);
        assert!(!trial.outbox.holds(id));
        assert_eq!(trial.files(), [""; 0]);
    }
}

#[test]
fn a_change_made_while_the_last_one_goes_goes_too() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "One");
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Two", WRITTEN);
    trial.outbox.went(id, as_written(), WRITTEN);
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Three", WRITTEN);
    let refused = Some((ThreadCommand::Unread, "it was too late".into()));
    let owed = Owed::Edit;
    let said_so = trial
        .outbox
        .went(id, Outcome::Told { owed, refused }, WRITTEN);
    assert_eq!(said_so, None, "the last one says it");
    assert_eq!(trial.only(WRITTEN).content, said("Three"));
    trial.outbox.remove(id, WRITTEN);
    trial.outbox.went(id, told(Owed::Edit), WRITTEN);
    assert_eq!(trial.only(WRITTEN).owed, Some(Owed::Remove));
}

#[test]
fn a_change_that_was_refused_is_told_about() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "One");
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Two", WRITTEN);
    trial.outbox.went(id, as_written(), WRITTEN);
    trial.only(WRITTEN);
    let command = ThreadCommand::Remove { message: id };
    let why = "the agent has already taken that message".to_owned();
    let refused = Some((command.clone(), why.clone()));
    let owed = Owed::Edit;
    let said_so = trial
        .outbox
        .went(id, Outcome::Told { owed, refused }, WRITTEN);
    assert_eq!(said_so, Some(Notice::NotChanged(thread, command, why)));
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_you_remove_is_removed_there_too_unless_it_never_went() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.outbox.remove(id, WRITTEN);
    assert_eq!(trial.files(), [""; 0]);

    for outcome in [Some(as_written()), Some(Outcome::Unsure), None] {
        let id = trial.say(thread, "Between us");
        trial.only(WRITTEN);
        trial.outbox.remove(id, WRITTEN);
        let file = folder(&trial.home).join(format!("{id}.json"));
        assert!(!fs::read_to_string(file).unwrap().contains("Between us"));
        let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
        assert_eq!(rows, []);
        assert_eq!(trial.outbox.waiting(trial.gateway()), 0);
        match outcome {
            Some(outcome) => drop(trial.outbox.went(id, outcome, WRITTEN)),
            None => trial.reopen(),
        }
        let errand = trial.only(WRITTEN + 90 * MINUTE);
        assert_eq!((errand.id, errand.owed), (id, Some(Owed::Remove)));
        trial.outbox.went(id, told(Owed::Remove), WRITTEN);
        assert_eq!(trial.files(), [""; 0]);
        assert!(!trial.outbox.is_waiting());
    }

    let id = trial.say(thread, "Between us");
    trial.only(WRITTEN);
    trial.outbox.remove(id, WRITTEN);
    let refused = Outcome::NotSent(NotSent::Refused("no".into()));
    assert_eq!(trial.outbox.went(id, refused, WRITTEN), None);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_you_remove_never_comes_back_from_a_full_disk() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.only(WRITTEN);
    let file = format!("{id}.new");
    fs::create_dir(folder(&trial.home).join(&file)).unwrap();
    trial.outbox.remove(id, WRITTEN);
    assert_eq!(trial.files(), [file]);
    assert_eq!(trial.outbox.couldnt_keep(), None);
}

#[test]
fn a_new_thread_you_put_away_is_put_away_if_it_did_start() {
    for (command, owed) in [
        (archive(), Owed::Archive),
        (ThreadCommand::Delete, Owed::Delete),
    ] {
        let mut trial = Trial::new();
        let (thread, id) = trial.start("Fix the race");
        let real = trial.outbox.all[0].listed().unwrap();
        trial.outbox.show(&mut trial.bench.index);
        trial.only(WRITTEN);
        let index = &trial.bench.index;
        assert!(trial.outbox.put_away(thread, &command, index, WRITTEN));
        trial.outbox.show(&mut trial.bench.index);
        assert!(trial.bench.index.threads.is_empty());
        trial.outbox.went(id, Outcome::Unsure, WRITTEN);
        trial.reopen();
        assert!(
            trial.next(WRITTEN + MINUTE).is_empty(),
            "nothing to put away"
        );
        let here = trial.gateway();
        let later = WRITTEN + 59 * MINUTE;
        assert_eq!(trial.outbox.tidy(&trial.bench.index, here, later), []);
        assert_eq!(trial.files().len(), 1);

        let mut late = real.clone();
        late.summary.seq = 2;
        trial.bench.index.threads.insert(thread, late);
        assert_eq!(trial.only(later).owed, Some(owed));
        trial.outbox.went(id, told(owed), later);
        assert_eq!(trial.files(), [""; 0]);
    }
}

#[test]
fn a_new_thread_you_put_away_is_forgotten_an_hour_after_it_never_came() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    trial.only(WRITTEN);
    trial.reopen();
    let archive = archive();
    let index = &trial.bench.index;
    assert!(trial.outbox.put_away(thread, &archive, index, WRITTEN));
    let here = trial.gateway();
    let later = WRITTEN + 61 * MINUTE;
    let set = |trial: &mut Trial, online| {
        trial.bench.index.workers.get_mut(&here).unwrap().online = online;
    };
    set(&mut trial, false);
    trial.outbox.tidy(&trial.bench.index, here, later);
    assert_eq!(trial.files().len(), 1, "its device may still have it");
    set(&mut trial, true);
    assert_eq!(trial.outbox.tidy(&trial.bench.index, here, later), []);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn a_new_thread_that_never_went_or_is_there_isnt_the_outboxs_to_put_away() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed().unwrap();
    let archive = archive();
    let index = &trial.bench.index;
    assert!(
        !trial
            .outbox
            .put_away(thread, &ThreadCommand::Unread, index, WRITTEN)
    );
    assert!(trial.outbox.put_away(thread, &archive, index, WRITTEN));
    assert_eq!(trial.files(), [""; 0]);

    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    trial.only(WRITTEN);
    real.summary.seq = 2;
    trial.bench.index.threads.insert(thread, real);
    let index = &trial.bench.index;
    assert!(!trial.outbox.put_away(thread, &archive, index, WRITTEN));
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_you_change_in_a_thread_that_did_start_is_told_by_its_real_id() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed().unwrap();
    real.summary.seq = 2;
    trial.bench.index.threads.insert(thread, real);
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Fix the tests", WRITTEN);
    trial.outbox.went(id, as_written(), WRITTEN);
    let edit = trial.only(WRITTEN);
    let first = MessageId::made_at(3);
    let log = [message(2, first, Some(trial.here), "Fix the race")];
    let there = edit.read(&log, &mut Since::default());
    let as_written = false;
    assert_eq!(
        there,
        Some(There {
            message: first,
            as_written
        })
    );
}

#[test]
fn what_arrived_isnt_written_again_when_the_gateway_moves() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.only(WRITTEN);
    trial.outbox.went(id, as_written(), WRITTEN);
    trial.outbox.tidy(&trial.bench.index, device(8), WRITTEN);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_moved_with_its_thread_is_the_new_gateways_after_a_restart() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let other = device(8);
    trial.outbox.tidy(&trial.bench.index, other, WRITTEN);
    trial.reopen();
    assert_eq!(trial.outbox.waiting(other), 1);
}

#[test]
fn what_follows_a_message_that_wasnt_sent_waits_for_you_too() {
    let mut trial = Trial::new();
    let (thread, other) = (trial.thread(), trial.thread());
    let first = trial.say(thread, "Look at branch one");
    let summary = trial.bench.index.threads[&thread].summary.clone();
    let (gateway, later) = (trial.gateway(), WRITTEN + MINUTE);
    let content = said("Now delete it");
    let second = trial.outbox.say(gateway, thread, &summary, content, later);
    let elsewhere = trial.say(other, "Go on");
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.reopen();
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let why: Vec<_> = rows
        .iter()
        .map(|row| row.not_sent.clone().unwrap())
        .collect();
    assert_eq!(
        why,
        [
            "This thread was archived.",
            "The one before it wasn't sent."
        ]
    );
    assert_eq!(trial.only(WRITTEN).id, elsewhere);
    trial.outbox.send_now(second, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, second);
}

#[test]
fn what_was_held_goes_once_the_one_before_it_did() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let ids = ["One", "Two", "Three"].map(|text| trial.say(thread, text));
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(ids[0], archived, WRITTEN);
    trial.outbox.send_now(ids[0], &trial.bench.index, WRITTEN);
    for id in ids {
        assert_eq!(trial.only(WRITTEN).id, id);
        trial.outbox.went(id, as_written(), WRITTEN);
    }
    assert!(trial.outbox.not_sent().is_empty());
}

#[test]
fn what_was_held_in_another_thread_stays() {
    let mut trial = Trial::new();
    let (here, other) = (trial.thread(), trial.thread());
    let [there, first] = [other, here].map(|thread| trial.say(thread, "One"));
    for thread in [other, here] {
        trial.say(thread, "Two");
    }
    assert_eq!(trial.next(WRITTEN).len(), 2);
    for id in [there, first] {
        let moved_on = Outcome::NotSent(NotSent::MovedOn);
        trial.outbox.went(id, moved_on, WRITTEN);
    }
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    trial.only(WRITTEN);
    trial.outbox.went(first, as_written(), WRITTEN);
    assert_eq!(trial.outbox.not_sent(), [other].into());
    assert_eq!(trial.outbox.waiting(trial.gateway()), 1);
}

#[test]
fn what_was_held_may_have_arrived_before_a_quit() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say(thread, "One");
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    trial.only(WRITTEN);
    let moved_on = Outcome::NotSent(NotSent::MovedOn);
    trial.outbox.went(first, moved_on, WRITTEN);
    trial.reopen();
    trial.outbox.remove(second, WRITTEN);
    let errand = trial.only(WRITTEN);
    assert_eq!((errand.id, errand.owed), (second, Some(Owed::Remove)));
}

#[test]
fn what_was_held_stays_when_you_remove_the_one_before_it() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let ids = [(1, "One"), (2, "Two"), (3, "Three")];
    let ids = ids.map(|(after, text)| trial.say_at(WRITTEN + after, thread, text));
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(ids[0], archived, WRITTEN);
    trial.outbox.remove(ids[0], WRITTEN);
    trial.reopen();
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let why = rows.iter().map(|row| row.not_sent.as_deref().unwrap());
    assert_eq!(
        why.collect::<Vec<_>>(),
        [
            "The one before it was removed.",
            "The one before it wasn't sent."
        ]
    );
    assert!(trial.next(WRITTEN).is_empty());
}

#[test]
fn a_new_thread_waits_until_its_device_says_it_can_take_it() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let gateway = trial.gateway();
    let info = trial.bench.index.workers.get_mut(&gateway).unwrap();
    let ready = std::mem::replace(
        info,
        WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        },
    );
    trial.reopen();
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(
        trial.row(thread).waits.as_deref(),
        Some("Waiting for atlas")
    );
    trial.bench.index.workers.insert(gateway, ready);
    assert_eq!(trial.only(WRITTEN + MINUTE).id, id);
}

#[test]
fn a_new_thread_its_device_still_cant_take_goes_to_hear_why() {
    let mut trial = Trial::new();
    let (_, id) = trial.start("Fix the race");
    let gateway = trial.gateway();
    let info = trial.bench.index.workers.get_mut(&gateway).unwrap();
    info.agents.profiles.clear();
    let half_a_minute = MINUTE / 2;
    assert!(trial.next(WRITTEN).is_empty());
    assert!(trial.next(WRITTEN + half_a_minute - 1).is_empty());
    assert_eq!(trial.only(WRITTEN + half_a_minute).id, id);
    let why = NotSent::Refused("Claude isn't signed in on atlas".into());
    trial
        .outbox
        .went(id, Outcome::NotSent(why), WRITTEN + half_a_minute);
    trial
        .outbox
        .send_now(id, &trial.bench.index, WRITTEN + MINUTE);
    assert_eq!(trial.only(WRITTEN + MINUTE).id, id, "it says so at once");
}

#[test]
fn a_device_that_was_away_gets_its_half_minute_again() {
    let mut trial = Trial::new();
    let (_, id) = trial.start("Fix the race");
    let gateway = trial.gateway();
    let set = |trial: &mut Trial, online| {
        let info = trial.bench.index.workers.get_mut(&gateway).unwrap();
        (info.online, info.agents.profiles) = (online, BTreeSet::new());
    };
    let second = 1000;
    for (at, online) in [(0, true), (20, false), (25, true), (31, true), (54, true)] {
        set(&mut trial, online);
        assert!(trial.next(WRITTEN + at * second).is_empty(), "at {at}");
    }
    assert_eq!(trial.only(WRITTEN + 55 * second).id, id);
}

#[test]
fn it_says_when_what_shows_changed() {
    let mut trial = Trial::new();
    let (_, id) = trial.start("Fix the race");
    let show = |trial: &mut Trial| trial.outbox.show(&mut trial.bench.index);
    assert!(show(&mut trial));
    assert!(!show(&mut trial));
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(id, archived, WRITTEN);
    assert!(show(&mut trial));
    trial.outbox.remove(id, WRITTEN);
    assert!(show(&mut trial));
}

#[test]
fn a_new_thread_shows_until_the_real_one_does() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race. Then test it.");
    trial.reopen();
    trial.outbox.show(&mut trial.bench.index);
    let shown = &trial.bench.index.threads[&thread];
    assert_eq!(shown.summary.title, "Fix the race");
    assert_eq!(State::of(&shown.summary), State::Working);
    assert!(is_starting(shown));

    let mut real = shown.clone();
    real.summary.seq = 2;
    trial.only(WRITTEN);
    trial.outbox.went(id, as_written(), WRITTEN);
    trial.outbox.show(&mut trial.bench.index);
    assert!(trial.bench.index.threads.contains_key(&thread));
    trial.bench.index.threads.insert(thread, real.clone());
    trial.outbox.show(&mut trial.bench.index);
    assert_eq!(trial.bench.index.threads[&thread], real);
}

#[test]
fn a_new_thread_shows_the_title_and_notes_it_was_given() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    assert!(trial.row(thread).goes_back);
    let To::NewThread(start) = &mut trial.outbox.all[0].to else {
        panic!()
    };
    let notes: Notes = [("issues".to_owned(), serde_json::json!(62))].into();
    (start.title, start.notes) = (Some("A race".into()), notes.clone());
    assert!(!trial.row(thread).goes_back, "a new one wouldn't have them");
    let id = trial.outbox.all[0].id;
    trial.outbox.reword(id, "Fix it", WRITTEN);
    trial.outbox.show(&mut trial.bench.index);
    let summary = &trial.bench.index.threads[&thread].summary;
    assert_eq!((&*summary.title, &summary.notes), ("A race", &notes));
    let errand = trial.only(WRITTEN);
    assert_eq!(errand.content, said("Fix it"));
    let To::NewThread(went) = errand.to else {
        panic!()
    };
    assert_eq!((went.title.as_deref(), went.notes), (Some("A race"), notes));
}

#[test]
fn a_new_thread_goes_away_when_you_remove_it() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("hi");
    trial.outbox.show(&mut trial.bench.index);
    assert!(trial.bench.index.threads.contains_key(&thread));
    trial.outbox.remove(id, WRITTEN);
    trial.outbox.show(&mut trial.bench.index);
    assert!(trial.bench.index.threads.is_empty());
}

#[test]
fn a_thread_that_did_start_is_known_by_its_first_message() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed().unwrap();
    real.summary.seq = 2;
    trial.bench.index.threads.insert(thread, real);
    trial.reopen();
    let errand = trial.only(WRITTEN + 90 * MINUTE);
    assert!(errand.is_there);
    let first = |device| message(2, MessageId::made_at(3), device, "Fix the race");
    let ours = judge(&errand, &[first(Some(trial.here))]);
    assert_eq!(ours, Some(as_written()));
}

#[test]
fn a_row_says_whom_it_waits_for() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    let waits = |trial: &Trial, is_online| {
        let index = &trial.bench.index;
        let rows = trial.outbox.rows(thread, index, "atlas", is_online);
        rows[0].waits.clone()
    };
    trial.only(WRITTEN);
    assert_eq!(waits(&trial, true), None, "it's only just been sent");
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    let atlas = Some("Waiting for atlas".to_owned());
    assert_eq!(waits(&trial, true), atlas);
    assert_eq!(waits(&trial, false), atlas);
    let archived = NotSent::Archived;
    trial.outbox.went(id, Outcome::NotSent(archived), WRITTEN);
    assert_eq!(waits(&trial, false), None);
}

fn slow_start(outcome: Outcome) -> (Trial, ThreadId, MessageId, Listed) {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed().unwrap();
    real.summary.seq = 2;
    trial.only(WRITTEN);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN + MINUTE);
    let late = WRITTEN + 11 * MINUTE;
    trial.only(late);
    trial.outbox.went(id, outcome, late);
    (trial, thread, id, real)
}

#[test]
fn a_new_thread_that_takes_long_to_start_still_waits() {
    let (mut trial, thread, id, _) = slow_start(Outcome::Unsure);
    assert_eq!(trial.row(thread).not_sent, None);
    let errand = trial.only(WRITTEN + 40 * MINUTE);
    assert_eq!((errand.id, judge(&errand, &[])), (id, None));
}

#[test]
fn a_thread_that_started_late_has_arrived_whatever_its_log_says() {
    for outcome in [Outcome::Unsure, Outcome::NotSent(NotSent::LeftOver)] {
        let (mut trial, thread, id, real) = slow_start(outcome);
        trial.bench.index.threads.insert(thread, real);
        let later = WRITTEN + 12 * MINUTE;
        let errand = trial.only(later);
        assert!(trial.outbox.not_sent().is_empty());
        let outcome = judge(&errand, &[]);
        assert_eq!(outcome, Some(as_written()));
        trial.outbox.went(id, outcome.unwrap(), later);
        assert_eq!(trial.files(), [""; 0]);
    }
}

#[test]
fn removing_a_start_that_takes_long_still_counts_if_it_starts() {
    for outcome in [Outcome::Unsure, Outcome::NotSent(NotSent::LeftOver)] {
        let (mut trial, thread, id, real) = slow_start(outcome);
        trial.outbox.remove(id, WRITTEN + 11 * MINUTE);
        trial.bench.index.threads.insert(thread, real);
        let errand = trial.only(WRITTEN + 12 * MINUTE);
        assert_eq!(
            errand.owed,
            Some(Owed::Archive),
            "it runs although it was removed"
        );
    }
}

#[test]
fn an_edit_to_a_held_message_that_did_arrive_isnt_lost_by_send() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say(thread, "One");
    trial.only(WRITTEN);
    trial
        .outbox
        .went(first, Outcome::NotSent(NotSent::MovedOn), WRITTEN);
    let second = trial.say(thread, "Delete it");
    trial.only(WRITTEN);
    trial.outbox.went(second, Outcome::Unsure, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    let errand = trial.only(WRITTEN + 1000);
    assert_eq!(errand.id, first);
    trial.outbox.went(
        first,
        Outcome::NotSent(NotSent::Refused("no".into())),
        WRITTEN + 1000,
    );
    trial
        .bench
        .index
        .threads
        .get_mut(&thread)
        .unwrap()
        .summary
        .seq = 9;
    trial.outbox.reword(second, "Keep it", WRITTEN + 2000);
    trial
        .outbox
        .send_now(second, &trial.bench.index, WRITTEN + 2000);
    let errand = trial.only(WRITTEN + 3000);
    let own = Some(errand.own);
    let elsewhere = Some(device(77));
    let another = MessageId::made_at(3);
    let mut log = vec![message(5, second, own, "Delete it")];
    assert_eq!(
        judge(&errand, &log),
        Some(Outcome::Arrived { as_written: false })
    );
    log[0] = message(5, another, elsewhere, "Seen before Send was pressed");
    assert_eq!(judge(&errand, &log), None);
    log.push(message(10, another, elsewhere, "Not seen"));
    let moved_on = Outcome::NotSent(NotSent::MovedOn);
    assert_eq!(judge(&errand, &log), Some(moved_on));
}

#[test]
fn what_was_held_isnt_blamed_on_one_that_went_or_was_removed() {
    for removed in [false, true] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let first = trial.say(thread, "One");
        trial.say(thread, "Two");
        trial.only(WRITTEN);
        trial
            .outbox
            .went(first, Outcome::NotSent(NotSent::MovedOn), WRITTEN);
        if removed {
            trial.outbox.remove(first, WRITTEN);
        } else {
            trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
            trial.only(WRITTEN);
            trial.outbox.went(first, as_written(), WRITTEN);
            trial.next(WRITTEN + MINUTE);
        }
        let said = trial.row(thread).not_sent;
        assert_ne!(said.as_deref(), Some("The one before it wasn't sent."));
    }
}

#[test]
fn a_removal_isnt_undone_by_a_second_quit_or_a_move() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Delete it");
    trial.only(WRITTEN);
    trial.outbox.remove(id, WRITTEN);
    trial.outbox.tidy(&trial.bench.index, device(8), WRITTEN);
    trial.reopen();
    trial.reopen();
    let errand = trial.only(WRITTEN + MINUTE);
    assert_eq!((errand.owed, errand.content), (Some(Owed::Remove), vec![]));
}

#[test]
fn a_thread_put_away_while_offline_shows_nowhere_and_counts_nowhere() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    trial.only(WRITTEN);
    let here = trial.gateway();
    trial
        .outbox
        .put_away(thread, &ThreadCommand::Delete, &trial.bench.index, WRITTEN);
    assert_eq!(trial.outbox.waiting(here), 0);
    assert_eq!(
        trial.outbox.rows(thread, &trial.bench.index, "atlas", true),
        []
    );
    assert!(!trial.outbox.show(&mut trial.bench.index));
}
