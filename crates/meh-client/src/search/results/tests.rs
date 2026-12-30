use super::*;
use crate::{
    extensions::PageOfAccount,
    search::tests::{found, hit},
    sidebar::tests::Bench,
};
use meh_link::{
    api::{Threads, threads::ThreadsFound},
    search::{By, Results},
};
use meh_proto::{event::Archived, extension::ExtensionId, id::DeviceId};

const MINUTE: u64 = 60_000;
const NOW: u64 = 1_797_300_000_000;

fn titles(groups: &[Group]) -> Vec<(&'static str, Vec<&str>)> {
    let each = groups.iter().map(|group| {
        let found = group.found.iter().map(|found| found.title.as_str());
        (group.name, found.collect())
    });
    each.collect()
}

#[test]
fn spaces_appear_in_jump_and_search_unless_deleting() {
    let mut bench = Bench::new();
    bench.device_is(|worker| worker.spaces.is_supported = true);
    let (space, home) = bench.space("Home");
    let child = bench.thread("Plumbing", |s| s.parent = Some(home));
    let looking = found(vec![hit(home, By::You, "repairs")]);
    for deleting in [false, true, false] {
        bench.index.spaces.get_mut(&space).unwrap().deleting = deleting;
        let shown = !deleting;
        let index = &bench.index;
        let shows = |typed, place| {
            groups(index, typed, &looking, &Pages::default(), NOW)
                .iter()
                .flat_map(|group| &group.found)
                .any(|item| item.place == place)
        };
        assert!(shows("", Place::NewSpace));
        assert!(shows("new space", Place::NewSpace));
        assert_eq!(shows("", Place::Thread(home)), shown);
        assert_eq!(shows("Home", Place::Thread(home)), shown);
        assert_eq!(shows("repairs", Place::Thread(home)), shown);
        assert!(shows("Plumbing", Place::Thread(child)));
        assert_eq!(crate::parent(index, child).is_some(), shown);
        assert_eq!(crate::tabs::root_of(index, child) == home, shown);
        let typed = Typed::read(index, "repairs");
        assert!(typed.search().unwrap().knows_spaces);
        assert!(typed.titles().unwrap().knows_spaces);
    }
}

#[test]
fn it_finds_threads_projects_and_settings() {
    let mut bench = Bench::new();
    let race = bench.thread("Fix token refresh race", |s| s.last_active_ms = 5);
    bench.thread("Refactor", |s| s.last_active_ms = 9);
    let places = |typed: &str| -> Vec<Place> {
        let groups = groups(
            &bench.index,
            typed,
            &Looking::default(),
            &Pages::default(),
            NOW,
        );
        let found = groups.into_iter().flat_map(|group| group.found);
        found.map(|found| found.place).collect()
    };
    assert_eq!(places("race tok"), [Place::Thread(race)]);
    assert_eq!(
        places("devices")[0],
        Place::Settings(sidebar::Page::Devices)
    );
    let settings = Place::ProjectSettings(bench.project);
    assert_eq!(places("api-server settings")[0], settings);
    assert_eq!(places("usage"), []);
    assert_eq!(places("zebra"), []);
    assert_eq!(places("in:api race"), [Place::Thread(race)]);
    assert_eq!(places("api race"), [Place::Thread(race)]);
    let of_the_project = [settings, Place::Project(bench.project)];
    assert_eq!(places("api"), of_the_project, "not each of its threads");
}

#[test]
fn before_you_type_its_what_you_used_last_and_where_you_can_go() {
    let mut bench = Bench::new();
    bench.thread("Old", |s| s.last_active_ms = 1);
    bench.thread("New", |s| s.last_active_ms = 2);
    bench.thread("Over", |s| {
        (s.last_active_ms, s.archived) = (3, Some(Archived::Merged));
    });
    let groups = groups(
        &bench.index,
        " ",
        &Looking::default(),
        &Pages::default(),
        NOW,
    );
    let go_to = [
        "New thread",
        "Inbox",
        "Activity",
        "Add a device",
        "Keyboard shortcuts",
    ];
    assert_eq!(
        titles(&groups),
        [("Recent", vec!["New", "Old"]), ("Go to", go_to.to_vec())]
    );
}

#[test]
fn the_best_match_is_first_and_what_was_said_is_last() {
    let mut bench = Bench::new();
    bench.thread("Pair two devices", |_| {});
    let said = bench.thread("Fix the login", |_| {});
    let looking = found(vec![hit(said, By::You, "on both devices")]);
    let groups_for = |typed| groups(&bench.index, typed, &looking, &Pages::default(), NOW);
    let threads = ("Threads", vec!["Pair two devices"]);
    let go_to = ("Go to", vec!["Devices settings"]);
    let in_the_conversation = ("In the conversation", vec!["Fix the login"]);
    assert_eq!(
        titles(&groups_for("devices")),
        [go_to, threads.clone(), in_the_conversation.clone()]
    );
    assert_eq!(titles(&groups_for("two")), [threads, in_the_conversation]);
}

#[test]
fn a_thread_is_in_the_list_once() {
    let mut bench = Bench::new();
    let named = bench.thread("Fix the token", |_| {});
    let looking = found(vec![hit(named, By::You, "Fix the token, then test it")]);
    let groups = groups(&bench.index, "token", &looking, &Pages::default(), NOW);
    assert_eq!(titles(&groups), [("Threads", vec!["Fix the token"])]);
}

#[test]
fn an_archived_thread_says_so_and_still_how_old_it_is() {
    let mut bench = Bench::new();
    bench.thread("Fix the token", |s| {
        (s.last_active_ms, s.archived) = (NOW - 5 * MINUTE, Some(Archived::ByHand));
    });
    bench.thread("Rotate the token", |s| s.last_active_ms = NOW - 9 * MINUTE);
    for (typed, expected) in [
        ("token", vec!["Rotate the token", "Fix the token"]),
        ("archived", vec!["Fix the token"]),
    ] {
        let groups = groups(
            &bench.index,
            typed,
            &Looking::default(),
            &Pages::default(),
            NOW,
        );
        assert_eq!(titles(&groups), [("Threads", expected)]);
        let last = groups[0].found.last().unwrap();
        assert_eq!(last.icon.as_deref(), Some("archive"));
        let Is::Thread(its) = &last.is else {
            unreachable!()
        };
        assert_eq!((its.is_archived, its.age.as_str()), (true, "5m"));
    }
}

#[test]
fn what_was_said_is_by_the_thread_that_was_busy_last() {
    let mut bench = Bench::new();
    let old = bench.thread("Old", |s| s.last_active_ms = NOW - 9 * MINUTE);
    let new = bench.thread("New", |s| s.last_active_ms = NOW);
    let looking = found(vec![
        hit(old, By::You, "sqlx"),
        hit(new, By::Ran, "add sqlx"),
    ]);
    let groups = groups(&bench.index, "sqlx", &looking, &Pages::default(), NOW);
    assert_eq!(
        titles(&groups),
        [("In the conversation", vec!["New", "Old"])]
    );
    let command = |at: usize| {
        let Is::Thread(its) = &groups[0].found[at].is else {
            unreachable!()
        };
        let said = its.said.as_ref().unwrap();
        (said.by.clone(), said.icon)
    };
    assert_eq!(command(0), ("Command".into(), Some("square-terminal")));
    assert_eq!(command(1), ("You".into(), None));
}

#[test]
fn a_subthread_names_its_parent_and_is_still_found_by_its_project() {
    let mut bench = Bench::new();
    let top = bench.thread("Clear the backlog", |_| {});
    bench.thread("Fix the token", |s| s.parent = Some(top));
    let groups = groups(
        &bench.index,
        "api token",
        &Looking::default(),
        &Pages::default(),
        NOW,
    );
    let Is::Thread(its) = &groups[0].found[0].is else {
        unreachable!()
    };
    assert_eq!(its.within, "Clear the backlog");
}

#[test]
fn a_page_is_found_once_for_each_project_and_yours_is_first() {
    let mut bench = Bench::new();
    let (api, web) = (bench.project, bench.another_project("web"));
    bench.chats_in(None);
    bench.thread("Fix the race", |s| s.last_active_ms = NOW);
    let graph = Page {
        extension: "graph".parse().unwrap(),
        page: None,
        name: "Graph".into(),
        icon: "network".into(),
    };
    let place = |project| Place::Extension(project, graph.extension, None);
    let found = |typed: &str, here| -> Vec<Place> {
        let all = vec![graph.clone()];
        let pages = Pages {
            all,
            here,
            ..Pages::default()
        };
        let groups = groups(&bench.index, typed, &Looking::default(), &pages, NOW);
        let go_to = groups.into_iter().filter(|group| group.name == "Go to");
        let found = go_to.flat_map(|group| group.found);
        let found = found.map(|found| found.place);
        found
            .filter(|it| matches!(it, Place::Extension(..)))
            .collect()
    };
    assert_eq!(found("graph", None), [place(api), place(web)], "used last");
    assert_eq!(found("graph", Some(web)), [place(web), place(api)]);
    assert_eq!(found("graph web", Some(api)), [place(web)]);
    assert_eq!(found("graph in:web", Some(api)), [place(web)]);
    assert_eq!(found("", Some(web)), [place(web)]);
    assert_eq!(found("", None), []);
}

#[test]
fn a_page_of_an_account_is_found_once_however_many_projects_there_are() {
    let mut bench = Bench::new();
    bench.another_project("web");
    let id: ExtensionId = "sentry".parse().unwrap();
    let page = PageOfAccount {
        id,
        page: None,
        by: "Sentry".into(),
        name: "Over time".into(),
        icon: "chart-line".into(),
    };
    let pages = Pages {
        of_accounts: vec![page],
        ..Pages::default()
    };
    let found = |typed: &str| {
        let groups = groups(&bench.index, typed, &Looking::default(), &pages, NOW);
        let found = groups.into_iter().flat_map(|group| group.found);
        let its = |found: &Found| found.place == Place::PageOfAccount(id, None);
        found.filter(its).collect::<Vec<_>>()
    };
    for typed in ["", "over time", "sentry"] {
        let [found] = &found(typed)[..] else {
            panic!("{typed}")
        };
        let kind = "Sentry".to_owned();
        assert_eq!(
            (&*found.title, &found.is),
            ("Over time", &Is::Elsewhere { kind })
        );
    }
    assert!(found("over time in:web").is_empty(), "it's of no project");
}

#[test]
fn a_thread_thats_not_on_the_list_is_found_as_if_it_were() {
    let mut bench = Bench::new();
    let old = bench.thread("Fix the login", |s| {
        (s.last_active_ms, s.archived) = (NOW - 5 * MINUTE, Some(Archived::ByHand));
    });
    let below = bench.thread("Review the login", |s| {
        s.parent = Some(old);
        s.archived = Some(Archived::WithParent);
    });
    bench.thread("Ship the login", |_| {});
    let shown = |bench: &Bench, typed, looking: &Looking| {
        groups(&bench.index, typed, looking, &Pages::default(), NOW)
    };
    let whole = shown(&bench, "login", &Looking::default());
    let threads: Threads = [old, below]
        .into_iter()
        .filter_map(|id| bench.index.threads.remove_entry(&id))
        .collect();
    let own = shown(&bench, "login", &Looking::default());
    assert_eq!(titles(&own), [("Threads", vec!["Ship the login"])]);

    let mut looking = Looking::default();
    looking.start("login");
    looking.found_titles(ThreadsFound {
        threads: threads.clone(),
    });
    assert_eq!(shown(&bench, "login", &looking), whole);
    let Is::Thread(its) = &shown(&bench, "review", &looking)[0].found[0].is else {
        unreachable!()
    };
    assert_eq!(its.within, "Fix the login");
    assert_eq!(shown(&bench, "zebra", &looking), []);

    let mut looking = Looking::default();
    looking.start("cookie");
    looking.take(Results::Hits {
        worker: DeviceId::made_at(1),
        hits: vec![hit(old, By::You, "the cookie")],
        threads,
    });
    let said = shown(&bench, "cookie", &looking);
    assert_eq!(
        titles(&said),
        [("In the conversation", vec!["Fix the login"])]
    );
}
