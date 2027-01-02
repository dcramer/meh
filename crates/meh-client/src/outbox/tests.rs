mod stories;

use super::*;
use crate::sidebar::tests::Bench;
use delivery::why_not;
use meh_link::api::threads::{ArchiveThread, DeleteThread, EditMessage, MarkUnread};
use meh_link::{
    api::{ErrorCode, Starting, WorkerInfo},
    client::ClientError,
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, Profile},
};
use meh_proto::{
    content::{Data, Looks},
    event::ModelChoice,
    extension::ExtensionMetadata,
    id::ProfileId,
    profile::{Account, Harness},
    thread::State,
};
use std::fs;

const WRITTEN: u64 = 1_000_000;
const MINUTE: u64 = 60 * 1000;

struct Trial {
    home: meh_testing::TestDir,
    outbox: Outbox,
    bench: Bench,
}

fn device(n: u64) -> DeviceId {
    DeviceId::made_at(n)
}

fn said(text: &str) -> Vec<Block> {
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64("aGk=".into()),
        name: Some("race.png".into()),
        looks: Looks::default(),
    };
    vec![picture, Block::text(text)]
}

impl Trial {
    fn new() -> Self {
        let home = meh_testing::TestDir::new();
        Self {
            outbox: Outbox::open(folder(&home)),
            home,
            bench: Bench::new(),
        }
    }

    fn gateway(&self) -> DeviceId {
        self.bench.worker
    }

    fn reopen(&mut self) {
        self.outbox.flush();
        self.outbox = Outbox::open(folder(&self.home));
    }

    fn thread(&mut self) -> ThreadId {
        self.bench.thread("Fix the race", |summary| summary.seq = 4)
    }

    fn say(&mut self, thread: ThreadId, text: &str) -> MessageId {
        self.say_at(WRITTEN, thread, text)
    }

    fn say_at(&mut self, now_ms: u64, thread: ThreadId, text: &str) -> MessageId {
        let listed = self.bench.index.threads[&thread].clone();
        let gateway = self.gateway();
        self.outbox
            .say(gateway, thread, &listed, said(text), now_ms)
    }

    fn can_start(&mut self, profile: ProfileId) {
        let (gateway, project) = (self.gateway(), self.bench.project);
        let info = self.bench.index.workers.get_mut(&gateway).unwrap();
        (info.projects.has, info.agents.profiles) = ([project].into(), [profile].into());
        let state = &mut self.bench.index.state;
        let key = DeviceKey::generate().public();
        let device = Device::new("atlas".into(), DeviceKind::Computer, key);
        state.devices.insert(gateway, device);
        let shared = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
                organization: None,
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
            target: self.bench.project.into(),
            profile,
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            content: said(text),
            parent: None,
            sender: None,
            artifact: None,
            title: None,
            notes: ExtensionMetadata::new(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let (thread, gateway) = (start.id, self.gateway());
        let id = self
            .outbox
            .start(gateway, start, Written::default(), WRITTEN);
        (thread, id)
    }

    fn next(&mut self, now_ms: u64) -> Vec<Errand> {
        let gateway = self.gateway();
        self.outbox
            .next(&self.bench.index, gateway, now_ms, |_, _| false)
    }

    fn only(&mut self, now_ms: u64) -> Errand {
        let mut errands = self.next(now_ms);
        assert_eq!(errands.len(), 1, "{errands:?}");
        errands.remove(0)
    }

    fn files(&mut self) -> Vec<String> {
        self.outbox.flush();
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

fn told(owed: Owed) -> Outcome {
    let refused = None;
    Outcome::Told { owed, refused }
}

fn arrived() -> Outcome {
    Outcome::Arrived { not_reworded: None }
}

fn its_refusal(thread: ThreadId, message: MessageId) -> (ToThread, String) {
    let content = said("Two");
    let edit = EditMessage {
        thread,
        message,
        content,
        edit: None,
    };
    (
        edit.into(),
        "the agent has already taken that message".into(),
    )
}

fn not_reworded(thread: ThreadId, id: MessageId) -> Outcome {
    let not_reworded = Some(its_refusal(thread, id));
    Outcome::Arrived { not_reworded }
}

type PutsAway = fn(ThreadId) -> ToThread;

fn archive(thread: ThreadId) -> ToThread {
    ArchiveThread { thread }.into()
}

fn delete(thread: ThreadId) -> ToThread {
    DeleteThread { thread }.into()
}

#[test]
fn a_chat_from_an_older_app_shows_on_a_device_that_can_run_it() {
    let mut trial = Trial::new();
    let (_, message) = trial.start("Plan the trip");
    let room = trial.bench.chats_in(None);
    let index = &mut trial.bench.index;
    let first: DeviceId = "00000000000000000000000000".parse().unwrap();
    index.workers.insert(first, WorkerInfo::default());
    let able = index.workers.get_mut(&trial.bench.worker).unwrap();
    able.threads.knows_chats = true;
    let To::NewThread(start) = &trial.outbox.get(message).unwrap().to else {
        panic!("it's a new thread");
    };
    let mut start = start.clone();
    start.target = room.as_project().into();
    let shows = shows_on(&trial.bench.index, &start);
    assert_eq!(shows, Some(trial.bench.worker));
}

#[test]
fn a_message_and_its_picture_outlive_the_app_until_they_arrive() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Look at this");
    assert_eq!(trial.only(WRITTEN).id, id);

    trial.reopen();
    let again = trial.only(WRITTEN + MINUTE);
    assert_eq!((again.id, &*again.content), (id, &said("Look at this")));
    assert_eq!(again.seen(), Some(4), "much may have happened since");
    trial.outbox.went(id, arrived(), WRITTEN);
    assert_eq!(trial.files(), [""; 0]);
    trial.reopen();
    assert!(trial.next(WRITTEN).is_empty());
}

#[test]
fn a_new_thread_outlives_the_app_and_still_goes_where_they_picked() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let worker = trial.gateway();
    trial.reopen();
    let errand = trial.only(WRITTEN + MINUTE);
    let To::NewThread(start) = &errand.to else {
        panic!("{errand:?}");
    };
    assert_eq!((start.id, errand.id), (thread, id));
    assert_eq!(start.on, Where::Anywhere, "the gateway picks the device");
    trial.outbox.show(&mut trial.bench.index);
    assert_eq!(trial.bench.index.threads[&thread].worker, worker);
    assert_eq!(*errand.content, said("Fix the race"));
}

#[cfg(unix)]
#[test]
fn only_you_can_read_what_waits() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.outbox.flush();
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
    trial.outbox.flush();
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
    trial.outbox.flush();
    assert_eq!(trial.only(WRITTEN).id, id);
    assert_eq!(trial.outbox.couldnt_keep(), None, "it's on its way");
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    trial.outbox.flush();
    assert!(trial.outbox.couldnt_keep().is_some());
    assert_eq!(trial.outbox.couldnt_keep(), None);
    fs::remove_file(folder(&trial.home)).unwrap();
    trial.only(WRITTEN + MINUTE);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert_eq!(trial.files(), [format!("{id}.json")]);
}

#[test]
fn a_message_that_waited_says_what_was_seen_and_one_just_sent_doesnt() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    assert_eq!(trial.only(WRITTEN).seen(), None);
    assert!(trial.next(WRITTEN).is_empty(), "it's already going");
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    assert!(trial.next(WRITTEN + 1000).is_empty(), "not again at once");
    assert_eq!(trial.only(WRITTEN + 3000).seen(), Some(4));

    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Typed while the device was away");
    assert_eq!(trial.only(WRITTEN + MINUTE).seen(), Some(4));

    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Typed while the gateway was away");
    trial.outbox.is_back();
    assert_eq!(trial.only(WRITTEN).seen(), Some(4));
}

#[test]
fn a_removal_doesnt_wait_for_what_was_written_before_it() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say(thread, "First");
    let second = trial.say_at(WRITTEN + 1, thread, "Second");
    trial.reopen();
    trial.outbox.remove(second, WRITTEN);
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
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(ids(trial.next(WRITTEN)), [second]);
}

#[test]
fn it_goes_by_itself_however_long_it_waited() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.reopen();
    let month = 30 * 24 * 60 * MINUTE;
    let (gateway, later) = (trial.gateway(), WRITTEN + month);
    assert_eq!(
        trial
            .outbox
            .tidy(&trial.bench.index, &BTreeSet::new(), gateway, later),
        []
    );
    let errand = trial.only(later);
    assert_eq!((errand.id, errand.seen()), (id, Some(4)));
}

#[test]
fn what_an_older_version_gave_up_on_stays_yours_to_send() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.outbox.flush();
    let file = folder(&trial.home).join(format!("{id}.json"));
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    old["not_sent"] = "too_late".into();
    fs::write(&file, old.to_string()).unwrap();
    trial.reopen();
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(
        trial.row(thread).not_sent.as_deref(),
        Some("An older version of meh didn't send this message.")
    );
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, id);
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
    assert_eq!(errand.seen(), Some(7));

    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(id, archived, much_later);
    trial.outbox.remove(id, much_later);
    let removal = trial.only(much_later + MINUTE);
    let why = "it may have gone before the quit";
    assert_eq!(removal.owed, Some(Owed::Remove), "{why}");
}

#[test]
fn rewording_keeps_the_id_and_the_picture() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go onn");
    trial.outbox.reword(id, " Go on ", None, WRITTEN);
    trial.reopen();
    let errand = trial.only(WRITTEN);
    assert_eq!((errand.id, (*errand.content).clone()), (id, said("Go on")));
}

#[test]
fn a_no_is_told_from_no_answer() {
    let refused = |code| ClientError::Refused {
        code,
        message: "linux-01 has no room left".into(),
    };
    for (code, why) in [
        (ErrorCode::Archived, NotSent::Archived),
        (ErrorCode::Asked, NotSent::Asked),
        (ErrorCode::MovedOn, NotSent::MovedOn),
    ] {
        assert_eq!(why_not(&refused(code)), Some(why));
    }
    for no in [ErrorCode::Refused, ErrorCode::TooLarge, ErrorCode::Taken] {
        let why = why_not(&refused(no)).unwrap();
        assert_eq!(why.why(), "Linux-01 has no room left.", "{no:?}");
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
        ErrorCode::Busy,
    ] {
        assert_eq!(Outcome::from(refused(unsure)), Outcome::Unsure);
    }
    assert_eq!(Outcome::from(ClientError::Lost), Outcome::Unsure);
}

#[test]
fn a_message_goes_with_its_thread() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    trial.say(thread, "Go on");
    let (here, now) = (trial.gateway(), WRITTEN + MINUTE);
    let index = &mut trial.bench.index;
    assert_eq!(trial.outbox.tidy(index, &BTreeSet::new(), here, now), []);
    index.threads.remove(&thread);
    assert_eq!(
        trial.outbox.tidy(index, &BTreeSet::new(), here, now),
        [Gone::Thread]
    );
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
    assert_eq!(trial.outbox.tidy(index, &BTreeSet::new(), here, now), []);
    trial.outbox.went(id, Outcome::Unsure, now);
    assert_eq!(
        trial.outbox.tidy(index, &BTreeSet::new(), here, now),
        [Gone::Thread]
    );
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
    assert_eq!(
        trial
            .outbox
            .tidy(index, &BTreeSet::new(), other, WRITTEN + 6 * day),
        []
    );
    assert!(trial.next(WRITTEN).is_empty());

    trial.bench.index.threads.insert(thread, listed);
    let its = &trial.bench.index;
    let moved = trial
        .outbox
        .tidy(its, &BTreeSet::new(), other, WRITTEN + 8 * day);
    assert_eq!(moved, [], "this gateway took the thread over");
    assert_eq!(trial.files().len(), 1);
    trial.bench.index.threads.clear();
    let index = &trial.bench.index;
    let gone = trial
        .outbox
        .tidy(index, &BTreeSet::new(), other, WRITTEN + 8 * day);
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
    let gone = trial
        .outbox
        .tidy(&trial.bench.index, &BTreeSet::new(), other, later);
    assert_eq!(gone, [Gone::Gateway]);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_arrived_isnt_the_outboxs_to_change() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.only(WRITTEN);
    assert!(trial.outbox.holds(id));
    trial.outbox.went(id, arrived(), WRITTEN);
    assert!(!trial.outbox.holds(id));
    assert!(trial.row(thread).busy, "it shows until the log has it");
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(
        trial.outbox.rows(thread, &trial.bench.index, "atlas", true),
        []
    );
}

#[test]
fn a_command_that_arrived_goes_soon_since_it_may_leave_no_message() {
    for (text, still_shows) in [("/goal clear", false), ("Go on", true)] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let id = trial.say(thread, text);
        trial.only(WRITTEN);
        trial.outbox.went(id, arrived(), WRITTEN);
        assert!(trial.row(thread).busy);
        assert!(trial.next(WRITTEN + 3_000).is_empty());
        let index = &trial.bench.index;
        let rows = trial.outbox.rows(thread, index, "atlas", true);
        assert_eq!(!rows.is_empty(), still_shows, "{text}");
    }
}

#[test]
fn a_change_made_while_it_goes_follows_it_across_a_restart() {
    for reply_was_lost in [false, true] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let id = trial.say(thread, "Delete the old tests");
        assert!(!trial.only(WRITTEN).is_reworded);
        trial.outbox.reword(id, "Keep the old tests", None, WRITTEN);
        if !reply_was_lost {
            trial.outbox.went(id, arrived(), WRITTEN);
        }
        assert!(trial.outbox.holds(id), "the change has to come after it");
        trial.reopen();
        let again = trial.only(WRITTEN + 90 * MINUTE);
        assert!(again.is_reworded);
        assert_eq!(*again.content, said("Keep the old tests"));
        trial.outbox.went(id, arrived(), WRITTEN);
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
    trial.outbox.reword(id, "Two", None, WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Three", None, WRITTEN);
    let said_so = trial.outbox.went(id, not_reworded(thread, id), WRITTEN);
    assert_eq!(said_so, None, "the last one says it");
    assert_eq!(*trial.only(WRITTEN).content, said("Three"));
    trial.outbox.remove(id, WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).owed, Some(Owed::Remove));
}

#[test]
fn a_change_that_was_refused_is_told_about() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "One");
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Two", None, WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
    trial.only(WRITTEN);
    let said_so = trial.outbox.went(id, not_reworded(thread, id), WRITTEN);
    let (edit, why) = its_refusal(thread, id);
    assert_eq!(said_so, Some(Notice::NotChanged(edit, why)));
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn a_refused_first_message_to_a_space_goes_with_another_profile() {
    let mut trial = Trial::new();
    let [first, second] = [ProfileId::made_at(1), ProfileId::made_at(2)];
    trial.can_start(first);
    trial.can_start(second);
    let gateway = trial.gateway();
    let info = trial.bench.index.workers.get_mut(&gateway).unwrap();
    info.spaces.is_supported = true;
    let (space, thread) = trial.bench.space("Home");
    trial.bench.index.threads.remove(&thread);
    let its = trial.bench.index.spaces.get_mut(&space).unwrap();
    its.has_begun = false;
    trial.outbox.show(&mut trial.bench.index);
    let picks = |trial: &mut Trial, profile| {
        let index = &trial.bench.index;
        trial
            .outbox
            .change_space_start(index, space, |start| start.pick_profile(profile));
    };
    picks(&mut trial, first);
    let id = trial
        .outbox
        .say_in_space(gateway, space, said("Hi"), &trial.bench.index, WRITTEN)
        .unwrap();
    let start = |trial: &Trial| trial.outbox.space_start(&trial.bench.index, thread);
    assert_eq!(start(&trial), None, "it's on its way");

    trial.bench.index.state.profiles.remove(&first);
    let runs_it = |trial: &Trial| match &trial.outbox.all[0].to {
        To::Space { profile, .. } => *profile,
        _ => None,
    };
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    assert_eq!(runs_it(&trial), Some(first), "only you change who runs it");
    let refused = Outcome::NotSent(NotSent::Refused("that profile is gone".into()));
    trial.outbox.went(id, refused, WRITTEN);
    trial.reopen();
    trial.outbox.show(&mut trial.bench.index);
    assert_eq!(start(&trial).unwrap().1.profile, Some(second));
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    assert_eq!(runs_it(&trial), Some(second));
    assert_eq!(trial.outbox.all[0].id, id);
    assert_eq!(start(&trial), None);
}

#[test]
fn a_change_before_it_went_is_all_that_goes() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "One");
    trial.outbox.reword(id, "Two", None, WRITTEN);
    assert!(!trial.only(WRITTEN).is_reworded);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(id, archived, WRITTEN);
    trial.outbox.reword(id, "Three", None, WRITTEN);
    trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
    assert!(!trial.only(WRITTEN).is_reworded, "that one never came");
}

#[test]
fn what_you_remove_is_removed_there_too_unless_it_never_went() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.outbox.remove(id, WRITTEN);
    assert_eq!(trial.files(), [""; 0]);

    for outcome in [Some(arrived()), Some(Outcome::Unsure), None] {
        let id = trial.say(thread, "Between us");
        trial.only(WRITTEN);
        trial.outbox.remove(id, WRITTEN);
        trial.outbox.flush();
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
    trial.outbox.flush();
    trial.only(WRITTEN);
    let pid = std::process::id();
    let mut blocked: Vec<_> = (0..64)
        .map(|seq| format!(".{id}.json.{pid}.{seq}.new"))
        .collect();
    blocked.sort();
    for name in &blocked {
        fs::create_dir(folder(&trial.home).join(name)).unwrap();
    }
    trial.outbox.remove(id, WRITTEN);
    assert_eq!(trial.files(), blocked);
    assert_eq!(trial.outbox.couldnt_keep(), None);
}

#[test]
fn a_new_thread_you_put_away_is_put_away_if_it_did_start() {
    let ways: [(PutsAway, Owed); 3] = [
        (archive, Owed::Archive),
        (delete, Owed::Delete),
        (
            |thread| {
                meh_link::api::threads::DeleteThreadWithArtifacts {
                    thread,
                    disposition: meh_link::api::artifacts::ArtifactDisposition::Delete,
                    expected_artifacts: Default::default(),
                }
                .into()
            },
            Owed::Delete,
        ),
    ];
    assert_eq!(
        serde_json::from_str::<Owed>("\"delete\"").unwrap(),
        Owed::Delete
    );
    for (put_away, owed) in ways {
        let mut trial = Trial::new();
        let (thread, id) = trial.start("Fix the race");
        let real = trial.outbox.all[0].listed(&trial.bench.index).unwrap();
        trial.outbox.show(&mut trial.bench.index);
        trial.only(WRITTEN);
        let index = &trial.bench.index;
        assert!(trial.outbox.put_away(&put_away(thread), index, WRITTEN));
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
        assert_eq!(
            trial
                .outbox
                .tidy(&trial.bench.index, &BTreeSet::new(), here, later),
            []
        );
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
    let index = &trial.bench.index;
    assert!(trial.outbox.put_away(&archive(thread), index, WRITTEN));
    let here = trial.gateway();
    for (minutes, kept) in [(59, 1), (61, 0)] {
        let now = WRITTEN + minutes * MINUTE;
        let index = &trial.bench.index;
        assert_eq!(trial.outbox.tidy(index, &BTreeSet::new(), here, now), []);
        assert_eq!(trial.files().len(), kept);
    }
}

#[test]
fn a_new_thread_that_never_went_or_is_there_isnt_the_outboxs_to_put_away() {
    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed(&trial.bench.index).unwrap();
    let index = &trial.bench.index;
    assert!(
        !trial
            .outbox
            .put_away(&MarkUnread { thread }.into(), index, WRITTEN)
    );
    assert!(trial.outbox.put_away(&archive(thread), index, WRITTEN));
    assert_eq!(trial.files(), [""; 0]);

    let mut trial = Trial::new();
    let (thread, _) = trial.start("Fix the race");
    trial.only(WRITTEN);
    real.summary.seq = 2;
    trial.bench.index.threads.insert(thread, real);
    let index = &trial.bench.index;
    assert!(!trial.outbox.put_away(&archive(thread), index, WRITTEN));
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_you_change_in_a_thread_that_did_start_is_changed_there() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed(&trial.bench.index).unwrap();
    real.summary.seq = 2;
    trial.bench.index.threads.insert(thread, real);
    trial.only(WRITTEN);
    trial.outbox.reword(id, "Fix the tests", None, WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
    let edit = trial.only(WRITTEN);
    assert_eq!((edit.id, edit.is_reworded), (id, true));
}

#[test]
fn what_arrived_isnt_written_again_when_the_gateway_moves() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Between us");
    trial.only(WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
    trial
        .outbox
        .tidy(&trial.bench.index, &BTreeSet::new(), device(8), WRITTEN);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_follows_a_message_that_wasnt_sent_waits_for_you_too() {
    let mut trial = Trial::new();
    let (thread, other) = (trial.thread(), trial.thread());
    let first = trial.say(thread, "Look at branch one");
    let listed = trial.bench.index.threads[&thread].clone();
    let (gateway, later) = (trial.gateway(), WRITTEN + MINUTE);
    let content = said("Now delete it");
    let second = trial.outbox.say(gateway, thread, &listed, content, later);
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
            "An earlier message wasn't sent."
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
        trial.outbox.went(id, arrived(), WRITTEN);
    }
    assert!(trial.outbox.not_sent().is_empty());
}

#[test]
fn what_arrived_stays_gone_when_the_one_before_it_is_removed() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.went(second, arrived(), WRITTEN);
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let shown = rows.iter().find(|row| row.id == second).unwrap();
    assert_eq!(shown.not_sent, None);
    trial.outbox.remove(first, WRITTEN);
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn new_words_for_what_arrived_go_though_the_one_before_it_didnt() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    trial.outbox.reword(second, "Better", Some(edit()), WRITTEN);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.went(second, arrived(), WRITTEN);
    let errand = trial.only(WRITTEN);
    assert_eq!((errand.id, errand.is_reworded), (second, true));
}

#[test]
fn what_was_on_its_way_is_asked_about_again_though_the_one_before_it_didnt_go() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.went(second, Outcome::Unsure, WRITTEN);
    assert_eq!(trial.only(WRITTEN + MINUTE).id, second);
    trial.outbox.went(second, arrived(), WRITTEN + MINUTE);
}

#[test]
fn what_hadnt_left_when_it_quit_waits_for_the_one_before_it() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    trial.reopen();
    assert_eq!(trial.only(WRITTEN).id, first);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, first);
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, second);
}

#[test]
fn what_was_held_says_the_one_before_it_was_removed_though_another_arrived_between() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    trial.outbox.went(second, arrived(), WRITTEN);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.remove(first, WRITTEN);
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let shown = rows.iter().find(|row| row.id == third).unwrap();
    assert_eq!(shown.not_sent, Some(NotSent::Alone.why()));
}

#[test]
fn what_was_held_waits_for_the_first_though_the_second_arrived() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.went(second, arrived(), WRITTEN);
    assert!(trial.next(WRITTEN).is_empty());
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, first);
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, third);
}

#[test]
fn what_was_refused_and_sent_again_waits_for_the_one_before_it() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let refused = || Outcome::NotSent(NotSent::Asked);
    trial.outbox.went(second, refused(), WRITTEN);
    trial.outbox.send_now(second, &trial.bench.index, WRITTEN);
    trial.outbox.went(first, refused(), WRITTEN);
    assert!(trial.next(WRITTEN).is_empty());
}

#[test]
fn what_was_held_goes_past_one_that_is_being_removed() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    trial.outbox.remove(second, WRITTEN);
    trial.outbox.went(second, arrived(), WRITTEN);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    let went: Vec<_> = trial.next(WRITTEN).iter().map(|it| it.id).collect();
    assert_eq!(went, [first, second]);
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, third);
}

#[test]
fn a_start_thats_there_after_all_leaves_no_file() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    trial.outbox.show(&mut trial.bench.index);
    let mut real = trial.bench.index.threads[&thread].clone();
    real.summary.seq = 2;
    trial.only(WRITTEN);
    trial
        .outbox
        .went(id, Outcome::NotSent(NotSent::Archived), WRITTEN);
    trial.outbox.has_arrived(id, WRITTEN);
    trial.bench.index.threads.insert(thread, real);
    assert!(trial.next(WRITTEN).is_empty());
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_was_held_stays_alone_when_the_first_is_removed_while_the_second_is_on_its_way() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.remove(first, WRITTEN);
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let shown = rows.iter().find(|row| row.id == third).unwrap();
    assert_eq!(shown.not_sent, Some(NotSent::Alone.why()));
    trial.outbox.went(second, arrived(), WRITTEN);
    assert!(trial.next(WRITTEN).is_empty());
}

#[test]
fn what_was_held_is_let_go_when_the_first_arrives_while_the_second_is_on_its_way() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, first);
    trial.outbox.went(first, arrived(), WRITTEN);
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let shown = rows.iter().find(|row| row.id == third).unwrap();
    assert_eq!(shown.not_sent, None);
    trial.outbox.went(second, Outcome::Unsure, WRITTEN);
    trial.outbox.begin_edit(second, edit());
    assert_eq!(trial.only(WRITTEN).id, third);
}

#[test]
fn removing_one_on_its_way_behind_a_refused_message_keeps_the_next_held_for_the_first() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.remove(second, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, first);
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, third);
}

#[test]
fn removing_a_retried_message_still_marks_what_was_held_behind_it_alone() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    trial.only(WRITTEN);
    let archived = Outcome::NotSent(NotSent::Archived);
    trial.outbox.went(first, archived, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    trial.outbox.remove(first, WRITTEN);
    let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
    let shown = rows.iter().find(|row| row.id == second).unwrap();
    assert_eq!(shown.not_sent, Some(NotSent::Alone.why()));
}

#[test]
fn removing_a_second_refused_message_keeps_what_follows_held_for_the_first() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say_at(WRITTEN, thread, "One");
    trial.only(WRITTEN);
    trial.outbox.begin_edit(first, edit());
    let second = trial.say_at(WRITTEN + 1, thread, "Two");
    assert_eq!(trial.only(WRITTEN).id, second);
    let third = trial.say_at(WRITTEN + 2, thread, "Three");
    trial
        .outbox
        .went(second, Outcome::NotSent(NotSent::Asked), WRITTEN);
    trial
        .outbox
        .went(first, Outcome::NotSent(NotSent::Archived), WRITTEN);
    trial.outbox.remove(second, WRITTEN);
    trial.outbox.send_now(first, &trial.bench.index, WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, first);
    trial.outbox.went(first, arrived(), WRITTEN);
    assert_eq!(trial.only(WRITTEN).id, third);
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
    trial.outbox.went(first, arrived(), WRITTEN);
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
            "An earlier message was removed.",
            "An earlier message wasn't sent."
        ]
    );
    assert!(trial.next(WRITTEN).is_empty());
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
    assert_eq!(shown.status.is, State::Working);
    assert!(is_starting(shown));

    let mut real = shown.clone();
    real.summary.seq = 2;
    trial.only(WRITTEN);
    trial.outbox.went(id, arrived(), WRITTEN);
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
    let notes: ExtensionMetadata = [("issues".to_owned(), serde_json::json!(62))].into();
    (start.title, start.notes) = (Some("A race".into()), notes.clone());
    assert!(!trial.row(thread).goes_back, "a new one wouldn't have them");
    let id = trial.outbox.all[0].id;
    trial.outbox.reword(id, "Fix it", None, WRITTEN);
    trial.outbox.show(&mut trial.bench.index);
    let summary = &trial.bench.index.threads[&thread].summary;
    assert_eq!((&*summary.title, &summary.notes), ("A race", &notes));
    let errand = trial.only(WRITTEN);
    assert_eq!(*errand.content, said("Fix it"));
    let To::NewThread(went) = errand.to else {
        panic!()
    };
    assert_eq!((went.title.as_deref(), went.notes), (Some("A race"), notes));
}

#[test]
fn a_row_says_whom_it_waits_for() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    let waits = |trial: &Trial, is_online| {
        let index = &trial.bench.index;
        let rows = trial.outbox.rows(thread, index, "atlas", is_online);
        rows[0].waits_for.clone()
    };
    trial.only(WRITTEN);
    assert_eq!(waits(&trial, true), None, "it's only just been sent");
    let row = trial.row(thread);
    assert_eq!((row.handed_to, row.is_only_here), (None, true));
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    let atlas = Some("atlas".to_owned());
    assert_eq!(waits(&trial, true), atlas);
    assert_eq!(waits(&trial, false), atlas);
    let archived = NotSent::Archived;
    trial.outbox.went(id, Outcome::NotSent(archived), WRITTEN);
    assert_eq!(waits(&trial, false), None);
}

fn slow_start() -> (Trial, ThreadId, MessageId, Listed) {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let mut real = trial.outbox.all[0].listed(&trial.bench.index).unwrap();
    real.summary.seq = 2;
    trial.only(WRITTEN);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN + MINUTE);
    let late = WRITTEN + 11 * MINUTE;
    trial.only(late);
    trial.outbox.went(id, Outcome::Unsure, late);
    (trial, thread, id, real)
}

#[test]
fn a_new_thread_that_takes_long_to_start_still_waits() {
    let (mut trial, thread, id, _) = slow_start();
    assert_eq!(trial.row(thread).not_sent, None);
    let errand = trial.only(WRITTEN + 40 * MINUTE);
    assert_eq!(errand.id, id);
}

#[test]
fn removing_a_start_that_takes_long_still_counts_if_it_starts() {
    let (mut trial, thread, id, real) = slow_start();
    trial.outbox.remove(id, WRITTEN + 11 * MINUTE);
    trial.bench.index.threads.insert(thread, real);
    let errand = trial.only(WRITTEN + 12 * MINUTE);
    assert_eq!(
        errand.owed,
        Some(Owed::Archive),
        "it runs although it was removed"
    );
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
    trial.outbox.reword(second, "Keep it", None, WRITTEN + 2000);
    trial
        .outbox
        .send_now(second, &trial.bench.index, WRITTEN + 2000);
    let errand = trial.only(WRITTEN + 3000);
    assert_eq!((errand.id, errand.is_reworded), (second, true));
    assert_eq!(
        errand.seen(),
        Some(9),
        "what was seen when they pressed Send"
    );
}

#[test]
fn a_removal_isnt_undone_by_a_second_quit_or_a_move() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Delete it");
    trial.only(WRITTEN);
    trial.outbox.remove(id, WRITTEN);
    let new = device(8);
    trial
        .outbox
        .tidy(&trial.bench.index, &BTreeSet::new(), new, WRITTEN);
    trial.reopen();
    trial.reopen();
    let later = WRITTEN + MINUTE;
    assert!(trial.next(later).is_empty(), "it's for the new gateway");
    let index = &trial.bench.index;
    let mut errands = trial.outbox.next(index, new, later, |_, _| false);
    let errand = errands.pop().unwrap();
    assert_eq!(
        (errand.owed, &*errand.content),
        (Some(Owed::Remove), &vec![])
    );
}

fn no() -> Outcome {
    Outcome::NotSent(NotSent::Refused("the disk is full".into()))
}

#[test]
fn a_refusal_says_nothing_about_an_earlier_try_that_wasnt_answered() {
    for quits in [false, true] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let id = trial.say(thread, "Delete it");
        trial.only(WRITTEN);
        trial.outbox.went(id, Outcome::Unsure, WRITTEN);
        trial.only(WRITTEN + MINUTE);
        trial.outbox.went(id, no(), WRITTEN + MINUTE);
        if quits {
            trial.reopen();
        }
        trial.outbox.remove(id, WRITTEN + MINUTE);
        let errand = trial.only(WRITTEN + MINUTE);
        assert_eq!((errand.id, errand.owed), (id, Some(Owed::Remove)));
    }
}

#[test]
fn the_version_before_can_read_what_waits() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.outbox.flush();
    let file = folder(&trial.home).join(format!("{id}.json"));
    let kept: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let to = serde_json::json!({"thread": {"thread": thread, "seen": 4}});
    assert_eq!(kept["to"], to);
}

fn edit() -> EditId {
    "00000000000000000000000001".parse().unwrap()
}

#[test]
fn what_you_edit_stays_until_you_send_it_and_others_go_past_it() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let first = trial.say(thread, "First");
    let second = trial.say(thread, "Second");
    trial.outbox.begin_edit(first, edit());
    trial.reopen();
    assert!(trial.outbox.is_held(first) && !trial.outbox.is_held(second));
    assert_eq!(trial.only(WRITTEN).id, second);
    trial.outbox.went(second, arrived(), WRITTEN);
    assert!(trial.next(WRITTEN + MINUTE).is_empty());

    trial.outbox.leave_edit(first, edit());
    assert_eq!(trial.only(WRITTEN + MINUTE).id, first);
    trial.outbox.went(first, Outcome::Unsure, WRITTEN);
    trial.outbox.begin_edit(first, edit());
    assert!(trial.next(WRITTEN + 2 * MINUTE).is_empty());
    let index = &trial.bench.index;
    trial.outbox.send_now(first, index, WRITTEN + 2 * MINUTE);
    assert_eq!(trial.only(WRITTEN + 2 * MINUTE).id, first);
}

#[test]
fn what_follows_a_new_thread_waits_while_you_edit_how_it_starts() {
    let mut trial = Trial::new();
    let (thread, start) = trial.start("Fix the race");
    trial.outbox.show(&mut trial.bench.index);
    trial.outbox.begin_edit(start, edit());
    let second = trial.say(thread, "And the tests");
    assert!(trial.next(WRITTEN).is_empty());
    trial.outbox.leave_edit(start, edit());
    let went: Vec<_> = trial.next(WRITTEN).iter().map(|it| it.id).collect();
    assert_eq!(went, [start]);
    assert!(trial.outbox.holds(second));
}

#[test]
fn a_message_you_edit_that_did_arrive_is_its_threads_to_hold() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let id = trial.say(thread, "Go on");
    trial.only(WRITTEN);
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    trial.outbox.begin_edit(id, edit());
    trial.outbox.has_arrived(id, WRITTEN);
    assert!(!trial.outbox.holds(id));
    assert!(trial.next(WRITTEN + MINUTE).is_empty());
    assert_eq!(trial.files(), [""; 0]);
}

#[test]
fn what_its_thread_may_hold_is_let_go_there_once_you_send_it() {
    for new_words in [None, Some("Better")] {
        let mut trial = Trial::new();
        let thread = trial.thread();
        let id = trial.say(thread, "Go on");
        trial.only(WRITTEN);
        assert!(trial.outbox.may_be_in_its_thread(id));
        trial.outbox.begin_edit(id, edit());
        trial.outbox.send_now(id, &trial.bench.index, WRITTEN);
        if let Some(text) = new_words {
            trial.outbox.reword(id, text, Some(edit()), WRITTEN);
        }
        trial.outbox.went(id, arrived(), WRITTEN);
        let again = trial.only(WRITTEN);
        assert!(again.is_reworded, "that's what lets it go");
        assert_eq!(again.reworded_by, new_words.map(|_| edit()));
        trial.outbox.went(id, arrived(), WRITTEN);
        assert!(!trial.outbox.holds(id));
    }
}

#[test]
fn a_message_goes_to_the_gateway_while_its_threads_device_is_off() {
    let mut trial = Trial::new();
    let thread = trial.thread();
    let worker = trial.bench.index.threads[&thread].worker;
    trial.bench.index.state.devices.insert(
        worker,
        Device::new(
            "MacBookPro".into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        ),
    );
    trial.bench.index.workers.get_mut(&worker).unwrap().online = false;

    let id = trial.say(thread, "Send while worker sleeps");
    let errand = trial.only(WRITTEN);
    assert_eq!(errand.id, id);
    trial.outbox.went(id, arrived(), WRITTEN);
    assert_eq!(trial.outbox.waiting(trial.gateway()), 0);
    assert_eq!(trial.files(), [""; 0]);

    trial
        .bench
        .index
        .held_messages
        .insert(thread, vec![held(thread, id, "Send while worker sleeps")]);
    let rows = trial
        .outbox
        .rows(thread, &trial.bench.index, "maximus", true);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].waits_for.as_deref(), Some("MacBookPro"));
    assert_eq!((&rows[0].handed_to, rows[0].is_only_here), (&None, false));

    let index = &mut trial.bench.index;
    index.workers.get_mut(&worker).unwrap().online = true;
    let row = trial.row(thread);
    assert_eq!(row.handed_to.as_deref(), Some("MacBookPro"));
    let ahead = MessageId::made_at(1);
    let index = &mut trial.bench.index;
    let its = index.held_messages.get_mut(&thread).unwrap();
    its.insert(0, held(thread, ahead, "A long one"));
    let handed = |trial: &Trial| {
        let rows = trial.outbox.rows(thread, &trial.bench.index, "atlas", true);
        rows.into_iter()
            .map(|row| row.handed_to.is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        handed(&trial),
        [true, false],
        "only the first is on its way"
    );
    let index = &mut trial.bench.index;
    let its = index.held_messages.get_mut(&thread).unwrap();
    its[0].edits.insert(edit());
    assert_eq!(handed(&trial), [false, false], "yours waits for your edit");
    let index = &mut trial.bench.index;
    index.held_messages.get_mut(&thread).unwrap().remove(0);
    let index = &mut trial.bench.index;
    let its = index.held_messages.get_mut(&thread).unwrap();
    its[0].by = Some(worker);
    let device = index.state.devices.get_mut(&worker).unwrap();
    device.suspended = Some(device.suspended_at(WRITTEN));
    let rows = trial
        .outbox
        .rows(thread, &trial.bench.index, "maximus", true);
    assert_eq!(rows[0].waits_for.as_deref(), Some("MacBookPro"));
    assert!(!rows[0].busy);

    let sender = Sender {
        thread,
        title: "Parent".into(),
    };
    let index = &mut trial.bench.index;
    let its = index.held_messages.get_mut(&thread).unwrap();
    (its[0].by, its[0].asked_by) = (None, Some(worker));
    its[0].from = Some(sender.clone());
    let rows = trial
        .outbox
        .rows(thread, &trial.bench.index, "maximus", true);
    let waits_for = rows[0].waits_for.as_deref();
    assert_eq!(waits_for, Some("MacBookPro"), "its device is out");
    assert_eq!(rows[0].from, Some(sender));
}

fn held(thread: ThreadId, id: MessageId, text: &str) -> HeldMessage {
    HeldMessage {
        id,
        thread,
        at_ms: WRITTEN,
        content: vec![Block::text(text)],
        seen: None,
        edits: BTreeSet::new(),
        not_sent: None,
        by: None,
        from: None,
        artifact: None,
        asked_by: None,
        why: None,
        saw: BTreeSet::new(),
        paused_there: BTreeSet::new(),
        is_reworded: false,
        was_an_answer: false,
        reply_to: None,
    }
}

fn starting(errand: &Errand) -> Starting {
    let To::NewThread(start) = &errand.to else {
        panic!("{errand:?}");
    };
    Starting {
        start: *start.clone(),
        at_ms: WRITTEN,
        on: None,
        sent: None,
        has_begun: false,
    }
}

fn waits_on_the_gateway() -> (Trial, ThreadId, MessageId) {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let starting = starting(&trial.only(WRITTEN));
    trial.outbox.went(id, arrived(), WRITTEN);
    trial.outbox.forget_all();
    let index = &mut trial.bench.index;
    index
        .workers
        .values_mut()
        .for_each(|its| its.online = false);
    index.starting.insert(thread, starting);
    let messages = vec![held(thread, id, "Fix the race")];
    index.held_messages.insert(thread, messages);
    trial.outbox.show(index);
    (trial, thread, id)
}

#[test]
fn a_thread_the_gateway_keeps_until_it_can_start_is_listed_in_every_app() {
    let (mut trial, thread, id) = waits_on_the_gateway();
    let shown = trial.bench.index.threads[&thread].clone();
    assert!(is_starting(&shown));
    assert_eq!(shown.summary.title, "Fix the race");
    let row = trial.row(thread);
    assert_eq!((row.id, row.busy, row.goes_back), (id, false, false));
    assert_eq!(row.waits_for.as_deref(), Some("a device"));

    let here = trial.gateway();
    let named = Where::Computer { id: here };
    for (on, placed_on) in [(named, None), (Where::Anywhere, Some(here))] {
        let its = trial.bench.index.starting.get_mut(&thread).unwrap();
        (its.start.on, its.on) = (on, placed_on);
        let waits_for = trial.row(thread).waits_for;
        assert_eq!(waits_for.as_deref(), Some("atlas"));
    }

    let messages = trial.bench.index.held_messages.get_mut(&thread).unwrap();
    messages[0].why = Some(NotSent::Refused("It has no room".into()));
    trial.outbox.show(&mut trial.bench.index);
    let shown = &trial.bench.index.threads[&thread];
    assert_ne!(shown.status.is, State::Working, "it won't start by itself");

    trial.bench.index.held_messages.clear();
    trial.outbox.show(&mut trial.bench.index);
    let shown = &trial.bench.index.threads[&thread];
    assert_eq!(shown.summary.title, "New thread", "its words can't be read");

    trial.bench.index.starting.clear();
    trial.outbox.show(&mut trial.bench.index);
    assert!(trial.bench.index.threads.is_empty(), "it was removed");
}

#[test]
fn what_you_write_to_a_thread_the_gateway_keeps_goes_there_at_once() {
    let (mut trial, thread, _) = waits_on_the_gateway();
    let second = trial.say(thread, "Then test it");
    trial.bench.index.threads.clear();
    let (here, index) = (trial.gateway(), &trial.bench.index);
    let gone = trial.outbox.tidy(index, &BTreeSet::new(), here, WRITTEN);
    assert_eq!(gone, [], "the app just hasn't listed it again yet");
    assert_eq!(trial.only(WRITTEN).id, second);
}

#[test]
fn putting_away_a_start_whose_reply_was_lost_reaches_the_gateway_that_keeps_it() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Fix the race");
    let starting = starting(&trial.only(WRITTEN));
    trial.outbox.went(id, Outcome::Unsure, WRITTEN);
    let index = &mut trial.bench.index;
    assert!(trial.outbox.put_away(&archive(thread), index, WRITTEN));
    index.starting.insert(thread, starting);
    let errand = trial.only(WRITTEN + MINUTE);
    assert_eq!((errand.id, errand.owed), (id, Some(Owed::Archive)));
}

#[test]
fn preparing_attachments_keeps_order_survives_edits_and_retries_missing_files() {
    use crate::drafts::{Brings, Drafts, Of};

    let mut trial = Trial::new();
    let thread = trial.thread();
    let listed = trial.bench.index.threads[&thread].clone();
    let gateway = trial.gateway();
    let mut drafts = Drafts::open(
        &crate::drafts::folder(&trial.home),
        || Ok(vec![]),
        None,
        WRITTEN,
    )
    .unwrap();
    let of = Of::Thread(thread);
    let arrived = drafts
        .keeper()
        .keep(
            "shot.png",
            Brings::Bytes(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x00\x10\0\0\x00\x08".to_vec()),
            WRITTEN,
        )
        .unwrap();
    let file_id = arrived.file.id;
    let file_path = arrived.file.path().unwrap().to_path_buf();
    drafts.attaches(&of, arrived, WRITTEN);
    drafts.types(&of, "First words", WRITTEN);

    let written = drafts.written(&of, "First words", &[file_id]).unwrap();
    let first = trial.outbox.say(gateway, thread, &listed, written, WRITTEN);
    let second = trial.say_at(WRITTEN + 1, thread, "Second message");
    assert!(trial.outbox.is_preparing(first));
    assert!(
        trial.next(WRITTEN + 2).is_empty(),
        "second waits behind preparing first"
    );
    trial.outbox.reword(first, "", None, WRITTEN + 2);
    assert!(
        trial.outbox.holds(first),
        "clearing text keeps pending attachments"
    );
    trial
        .outbox
        .reword(first, "Updated words", None, WRITTEN + 3);
    trial.outbox.begin_edit(first, edit());

    trial.outbox.flush();
    assert!(!trial.outbox.is_preparing(first));
    assert!(trial.outbox.is_held(first));
    trial.reopen();
    assert!(trial.outbox.is_held(first));
    let unsent = trial.outbox.get(first).unwrap();
    assert_eq!(unsent.content.len(), 2);
    assert_eq!(unsent.content[1], Block::text("Updated words"));
    trial.outbox.leave_edit(first, edit());
    let errands = trial.next(WRITTEN + 4);
    assert_eq!(errands.len(), 1);
    assert_eq!(errands[0].id, first);
    assert!(trial.outbox.holds(second));

    let missing_file = drafts
        .keeper()
        .keep(
            "gone.bmp",
            Brings::Bytes(b"BM\x00\x00\x00\x00".to_vec()),
            WRITTEN + 5,
        )
        .unwrap();
    let missing_id = missing_file.file.id;
    let missing_path = missing_file.file.path().unwrap().to_path_buf();
    drafts.attaches(&of, missing_file, WRITTEN + 5);
    let written = drafts.written(&of, "Retry me", &[missing_id]).unwrap();
    fs::remove_file(&missing_path).unwrap();
    let third = trial
        .outbox
        .say(gateway, thread, &listed, written, WRITTEN + 6);
    let notices = trial.outbox.flush();
    assert!(
        matches!(notices.as_slice(), [Notice::NotSent(t, NotSent::Refused(_))] if *t == thread)
    );
    assert!(trial.outbox.get(third).unwrap().not_sent.is_some());
    assert!(!trial.outbox.is_kept(third));
    trial
        .outbox
        .reword(third, "Edited while refused", None, WRITTEN + 6);
    trial.outbox.flush();
    assert!(!trial.outbox.is_kept(third));
    assert!(!trial.files().contains(&format!("{third}.json")));

    fs::copy(&file_path, &missing_path).unwrap();
    trial
        .outbox
        .send_now(third, &trial.bench.index, WRITTEN + 7);
    assert!(trial.outbox.is_preparing(third));
    let notices = trial.outbox.flush();
    assert!(notices.is_empty());
    assert!(trial.outbox.is_kept(third));
    let unsent = trial.outbox.get(third).unwrap();
    assert_eq!(unsent.content.len(), 2);
    assert_eq!(unsent.content[1], Block::text("Edited while refused"));
}

#[test]
fn an_offline_chat_survives_an_upgrade_and_only_moves_with_its_room() {
    let mut trial = Trial::new();
    let (thread, id) = trial.start("Plan the trip");
    trial.reopen();
    let project = trial.bench.project;
    let chat = meh_proto::id::ChatId::from_project(project);
    let index = &mut trial.bench.index;
    index.state.projects.clear();
    let other = device(8);
    let none = BTreeSet::new();
    let now = WRITTEN + MINUTE;
    index
        .state
        .chats
        .insert(meh_proto::id::ChatId::made_at(9), Default::default());
    assert_eq!(trial.outbox.tidy(index, &none, other, now), []);
    assert_eq!(trial.outbox.waiting(other), 0);
    assert!(
        trial
            .outbox
            .next(index, other, now, |_, _| false)
            .is_empty()
    );
    index.state.chats.insert(chat, Default::default());
    assert_eq!(trial.outbox.tidy(index, &none, trial.bench.worker, now), []);
    let file = folder(&trial.home).join(format!("{id}.json"));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let legacy: StartThread = serde_json::from_value(saved["to"]["new_thread"].clone()).unwrap();
    assert_eq!(legacy.target, project.into());
    trial.reopen();
    let known = trial.outbox.get(id).unwrap().starts().unwrap();
    assert_eq!(known.target, chat.into());
    let mut unrelated = Index::default();
    unrelated.state.projects.insert(project, Default::default());
    assert_eq!(trial.outbox.tidy(&unrelated, &none, other, now), []);
    assert_eq!(trial.outbox.waiting(other), 0);
    assert!(
        trial
            .outbox
            .next(&unrelated, other, now, |_, _| false)
            .is_empty()
    );
    let index = &mut trial.bench.index;
    trial.outbox.show(index);
    assert_eq!(index.threads[&thread].target, chat.into());
    assert_eq!(trial.outbox.tidy(index, &none, other, now), []);
    assert_eq!(trial.outbox.waiting(other), 1);
    trial.reopen();
    let restored = trial.outbox.get(id).unwrap().starts().unwrap();
    assert_eq!(restored.target, chat.into());
    let index = &trial.bench.index;
    assert_eq!(trial.outbox.tidy(index, &none, other, now), []);
    let sent = trial.outbox.next(index, other, now, |_, _| false);
    let [errand] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    let To::NewThread(start) = &errand.to else {
        panic!()
    };
    assert_eq!(
        (start.id, start.target, errand.id),
        (thread, chat.into(), id)
    );
    assert_eq!(*errand.content, said("Plan the trip"));
}

#[test]
fn a_cached_chat_cannot_rewrite_another_gateways_project_start_or_restore_a_delivered_start() {
    let mut trial = Trial::new();
    let (_, id) = trial.start("Plan the trip");
    let project = trial.bench.project;
    let chat = meh_proto::id::ChatId::from_project(project);
    let mut index = Index::default();
    index.state.chats.insert(chat, Default::default());
    trial.outbox.resolve_starts(&index.state, device(8));
    assert_eq!(
        trial.outbox.get(id).unwrap().starts().unwrap().target,
        project.into()
    );
    trial.reopen();
    assert_eq!(
        trial.outbox.get(id).unwrap().starts().unwrap().target,
        project.into()
    );
    trial.outbox.has_arrived(id, WRITTEN);
    let gateway = trial.gateway();
    trial.outbox.resolve_starts(&index.state, gateway);
    trial
        .outbox
        .tidy(&index, &BTreeSet::new(), gateway, WRITTEN);
    trial.reopen();
    assert!(!trial.outbox.holds(id));
}
