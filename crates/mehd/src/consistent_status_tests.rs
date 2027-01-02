use crate::{
    cli::devices::say,
    tools::{self, devices::State},
};
use meh_client::{devices, notifications::unread, sidebar, subthreads};
use meh_daemon_common::formatting::relative_time;
use meh_gateway::whats_news;
use meh_link::{
    api::{
        Index, Line, Listed, WorkerInfo, notifications::Notification, worker_rpc::KnownComputer,
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    placement,
    shared::{Device as Shared, Project},
};
use meh_proto::{
    event::{
        Archived, Awaited, BackgroundTask, Checks, CutOff, PrState, PrStatus, PullRequest, Wait,
    },
    id::{DeviceId, ProfileId, ProjectId, QuestionId, ThreadId, WaitId},
    thread::{Needs, Summary, WaitsForYou},
};
use meh_testing::PatchSummary as _;

type Change = fn(&mut Summary);

const UNREAD: Change = |it| it.unread = Some(1);
const FAILED: Change = |it| it.patch("failed", true);
const RUNS: Change = |it| it.patch("running", true);
const DUE: Change = |it| it.patch("due", true);
const ASKS: Change = |it| it.question = Some(QuestionId::made_at(1));
const SIGNED_OUT: Change = |it| it.sign_in = Some("Sign in".into());
const STAYS_PAUSED: Change = |it| it.patch("paused_until_ms", 1);
const CUT_OFF: Change = |it| {
    STAYS_PAUSED(it);
    it.patch("auto_resume", true);
    it.patch("cut_off", CutOff::Meh);
};
const WAITS: Change = |it| {
    it.waits = vec![Wait {
        id: WaitId::made_at(1),
        what: Awaited::Checks { pr: None },
        text: "checks".into(),
        until_ms: 1,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    }];
};
const RUNS_BEHIND: Change = |it| {
    it.background = vec![BackgroundTask {
        id: "b".into(),
        subject: "Run the tests".into(),
        since_ms: None,
        is_left: false,
        helper: None,
    }];
};
const MERGED: Change = |it| has_pr(it, PrState::Merged, Checks::Passing);
const CHECKS_FAIL: Change = |it| has_pr(it, PrState::Open, Checks::Failing);
const GAVE_UP: Change = |it| it.unread_because = Some("Checks still fail on #482.".into());
const OUT_OF_TURNS: Change = |it| it.waits_for_you = Some(WaitsForYou::OutOfTurns);
const YOU_STOPPED_IT: Change = |it| it.waits_for_you = Some(WaitsForYou::YouStoppedIt);
const NO_ROOM: Change = |it| it.waits_for_you = Some(WaitsForYou::NoRoom);
const ARCHIVED: Change = |it| it.archived = Some(Archived::ByHand);

fn has_pr(it: &mut Summary, state: PrState, checks: Checks) {
    it.pr = Some(PullRequest {
        node: String::new(),
        title: String::new(),
        number: 482,
        url: String::new(),
        state,
        checks,
        changes_requested: false,
        status: PrStatus::of(state, checks, false),
    });
}

fn thread(parent: Option<ThreadId>) -> Summary {
    let mut summary = meh_testing::thread_summary("t", ProfileId::made_at(1), 0);
    summary.parent = parent;
    summary
}

#[derive(Clone, Copy)]
enum Device {
    Here,
    Full,
    Gone,
}

#[derive(Debug, PartialEq)]
struct Says {
    sidebar: &'static str,
    detail: String,
    bell: String,
    agents: &'static str,
}

fn all_say(device: Device, changes: &[Change]) -> Says {
    let (parent, child, solo) = (
        ThreadId::made_at(1),
        ThreadId::made_at(2),
        ThreadId::made_at(3),
    );
    let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
    let mut info = WorkerInfo {
        online: !matches!(device, Device::Gone),
        ..WorkerInfo::default()
    };
    info.threads.line = matches!(device, Device::Full).then(|| Line {
        most: 1,
        threads: vec![child, solo],
    });
    let mut index = Index::default();
    index.state.projects.insert(project, Project::default());
    for (id, parent) in [(parent, None), (child, Some(parent)), (solo, None)] {
        let mut summary = thread(parent);
        if id == child || id == solo {
            changes.iter().for_each(|change| change(&mut summary));
        }
        let listed = Listed::new(worker, project, summary).on(id, Some(&info));
        index.threads.insert(id, listed);
    }
    index.workers.insert(worker, info);
    let news = whats_news(solo, &index.threads[&solo]);
    let news = news.map(|what| Notification {
        id: String::new(),
        thread: solo,
        at_ms: 0,
        came_ms: 0,
        read_ms: None,
        what,
    });
    index.notifications.unread = news.into_iter().map(|is| (solo, is)).collect();
    let bell = unread(&index, 0).pop();

    let showing = sidebar::Showing {
        open: Some(solo),
        other_expanded: true,
        ..sidebar::Showing::default()
    };
    let row = sidebar::sections(&index, &showing, 0)
        .into_iter()
        .flat_map(|section| section.rows)
        .find(|row| row.thread == solo)
        .unwrap();
    let on_the_page = subthreads::of(&index, parent).remove(&child).unwrap();
    let expected_child_state = match row.state {
        meh_proto::thread::State::Unread | meh_proto::thread::State::Failed => {
            meh_proto::thread::State::Quiet
        }
        other => other,
    };
    assert_eq!(on_the_page.state, expected_child_state);
    assert!(!index.threads[&child].status.is_unread);
    let child_news = whats_news(child, &index.threads[&child]);
    let child_is_an_account = index.threads[&child].status.needs == Some(Needs::SignIn);
    assert_eq!(
        child_news.is_some(),
        on_the_page.state == meh_proto::thread::State::NeedsYou && !child_is_an_account,
        "subthreads only notify when they need you: {:?}",
        child_news
    );
    assert_eq!(on_the_page.is_working, index.threads[&child].status.moves());
    if on_the_page.state == meh_proto::thread::State::Working {
        assert!(on_the_page.is_working);
    } else if on_the_page.state != meh_proto::thread::State::NeedsYou {
        assert!(!on_the_page.is_working);
    }
    if let Some(bell) = &bell {
        assert_eq!(bell.state, row.state, "{}: {}", bell.what, row.says);
    }
    let is_an_account = index.threads[&solo].status.needs == Some(Needs::SignIn);
    let rings = row.state.is_for_you() && !is_an_account;
    assert_eq!(rings, bell.is_some(), "{}", row.says);
    Says {
        sidebar: row.says,
        detail: row.detail,
        bell: bell.map(|bell| bell.what).unwrap_or_default(),
        agents: tools::state(&index.threads[&solo]),
    }
}

#[test]
fn the_sidebar_the_bell_the_page_and_the_agents_say_the_same_of_a_thread() {
    use Device::{Full, Gone, Here};
    type Row<'a> = (Device, &'a [Change], [&'a str; 4]);
    let pr = "pull request needs a fix";
    let fix = "Pull request needs a fix";
    let its_pr = "finished, and its pull request needs a fix";
    let starts = "about to start";
    let later = "waiting for something, and then it carries on";
    let queued = "waiting for another thread";
    let queued = [queued, "queued", "", "waiting for another thread to finish"];
    let gone = "running when its device went offline";
    let stays = "out of usage, until someone sends a message";
    let behind = "running in the background";
    let signs_in = "held until the person signs in again";
    let used_up = "used up its turns, and waits for the person";
    let stopped = "stopped by the person, and waits for them";
    let table: &[Row] = &[
        (Here, &[], ["", "", "", "finished"]),
        (Here, &[UNREAD], ["unread", "", "Finished", "finished"]),
        (Here, &[MERGED], ["merged", "", "", "merged"]),
        (Here, &[FAILED], ["failed", "", "", "failed"]),
        (
            Here,
            &[FAILED, UNREAD],
            ["failed, unread", "", "Failed", "failed"],
        ),
        (Here, &[CHECKS_FAIL], [pr, "", "", its_pr]),
        (
            Here,
            &[CHECKS_FAIL, UNREAD, GAVE_UP],
            ["pull request needs a fix, unread", "", fix, its_pr],
        ),
        (Here, &[RUNS, MERGED], ["running", "", "", "running"]),
        (
            Here,
            &[RUNS_BEHIND],
            [behind, "", "", "running something in the background"],
        ),
        (Here, &[UNREAD, DUE], [starts, "", "", starts]),
        (Here, &[FAILED, DUE], [starts, "", "", starts]),
        (Here, &[WAITS, DUE], [starts, "", "", starts]),
        (Here, &[WAITS], ["waiting", "", "", later]),
        (Here, &[WAITS, MERGED, UNREAD], ["waiting", "", "", later]),
        (Here, &[WAITS, FAILED], ["failed", "", "", "failed"]),
        (
            Here,
            &[STAYS_PAUSED, WAITS, DUE],
            ["paused", "paused", "", stays],
        ),
        (
            Here,
            &[CUT_OFF],
            ["paused", "", "", "cut off, and it carries on by itself"],
        ),
        (Full, &[DUE], queued),
        (Full, &[FAILED, UNREAD, DUE], queued),
        (Full, &[RUNS_BEHIND, WAITS, DUE], queued),
        (Gone, &[RUNS], ["offline", "offline", "", gone]),
        (Gone, &[RUNS_BEHIND], ["offline", "offline", "", gone]),
        (
            Gone,
            &[DUE],
            [
                "offline",
                "offline",
                "",
                "about to start, once its device is back online",
            ],
        ),
        (Gone, &[UNREAD], ["unread", "", "Finished", "finished"]),
        (
            Here,
            &[ASKS],
            ["needs you", "", "Needs you", "waiting for the person"],
        ),
        (
            Here,
            &[ASKS, RUNS],
            [
                "needs you, still running",
                "",
                "Needs you",
                "waiting for the person",
            ],
        ),
        (Here, &[SIGNED_OUT, ASKS], ["needs you", "", "", signs_in]),
        (
            Here,
            &[OUT_OF_TURNS],
            ["needs you", "", "Needs you", used_up],
        ),
        (
            Here,
            &[OUT_OF_TURNS, UNREAD, FAILED],
            ["needs you", "", "Needs you", used_up],
        ),
        (Here, &[YOU_STOPPED_IT], ["", "", "", stopped]),
        (
            Here,
            &[NO_ROOM, UNREAD, GAVE_UP],
            [
                "unread",
                "",
                "Waiting for a message",
                "held until someone writes to it",
            ],
        ),
    ];
    for (at, (device, changes, [sidebar, detail, bell, agents])) in table.iter().enumerate() {
        let expected = Says {
            sidebar,
            detail: (*detail).to_owned(),
            bell: (*bell).to_owned(),
            agents,
        };
        assert_eq!(all_say(*device, changes), expected, "row {at}");
    }
}

#[test]
fn an_archived_thread_is_that_and_nothing_else() {
    let agents = |changes: &[Change]| {
        let mut summary = thread(None);
        changes.iter().for_each(|change| change(&mut summary));
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        tools::state(&listed)
    };
    assert_eq!(agents(&[ARCHIVED, DUE]), "archived");
    assert_eq!(agents(&[ARCHIVED, DUE, MERGED]), "merged and archived");
}

#[test]
fn the_apps_the_command_and_the_agents_say_the_same_of_a_device() {
    let (id, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
    let since = relative_time(1_000, 2_000);
    let gone = format!("offline since {since}");
    let table = [
        ((true, false), ["Online", "online"], State::Online),
        (
            (false, true),
            ["Updating", "updating, and back soon"],
            State::Updating,
        ),
        ((false, false), ["Offline", &gone], State::Offline),
    ];
    for ((online, is_restarting), expected, agents) in table {
        let mut index = Index::default();
        let key = DeviceKey::generate().public();
        let device = Shared::new("gpu-01".into(), DeviceKind::Computer, key);
        index.state.devices.insert(id, device);
        let remote = Some("git@github.com:acme/api.git".to_owned());
        let shared = Project {
            remote,
            ..Project::default()
        };
        index.state.projects.insert(project, shared);
        let mut info = WorkerInfo {
            online,
            gone_ms: (!online).then_some(1_000),
            ..WorkerInfo::default()
        };
        info.update.is_restarting = is_restarting;
        index.workers.insert(id, info);
        let its = index.device(id);
        let known = KnownComputer {
            its: placement::computers(&index, project).remove(0),
            gone_ms: its.seen_ms,
            streams_files: false,
            starts_in_others: false,
        };
        assert_eq!(tools::devices::Device::of(&known).state, agents);
        let said = [devices::in_a_word(its.is), &say(&its, 2_000)];
        assert_eq!(said, expected);
        let mut runs = thread(None);
        RUNS(&mut runs);
        let info = index.workers.get(&id);
        let listed = Listed::new(id, project, runs).on(ThreadId::made_at(1), info);
        assert_eq!(listed.status.is_away, !its.is_there());
    }
}
