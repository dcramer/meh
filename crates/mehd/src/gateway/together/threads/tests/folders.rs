use super::*;
use meh_link::api::{News, Pushed};

fn on_branch(branch: &str) -> There {
    There {
        branch: Some(branch.into()),
        pushed: Some(Pushed {
            commit: "a1".into(),
            turn: 3,
        }),
        ..There::default()
    }
}

impl Home {
    fn has_folder(&self, on: &Worker, there: There) {
        let thread = self.start.id;
        on.reports(&self.gateway, Report::There { thread, there });
    }

    fn says_what_it_has(&self, on: &Worker, there: Option<There>) {
        let thread = self.start.id;
        let hello = Report::Hello {
            info: self.gateway.index().workers[&on.id].clone(),
            threads: [(thread, (self.start.project, self.its()))].into(),
            projects: Default::default(),
            profiles: Default::default(),
            there: there.map(|there| (thread, there)).into_iter().collect(),
            parts: 0,
        };
        on.reports(&self.gateway, hello);
    }
}

#[tokio::test]
async fn a_branch_or_a_push_is_told_of_its_thread_alone_and_stays_with_it() {
    let mut home = Home::new();
    home.lists();
    let (_, mut news) = home.gateway.news();
    let its = on_branch("meh/fix-it");
    home.has_folder(&home.near, its.clone());
    home.has_folder(&home.near, its.clone());
    let told: Vec<_> = std::iter::from_fn(|| news.try_recv().ok()).collect();
    assert!(matches!(&told[..], [(_, News::Thread { .. })]), "{told:?}");

    let mut summary = home.its();
    summary.archived = Some(Archived::ByHand);
    let report = Report::Thread {
        thread: home.start.id,
        project: home.start.project,
        summary: Box::new(summary),
    };
    home.near.reports(&home.gateway, report);
    assert_eq!(home.listed().there, its);
    home.restarts();
    assert_eq!(home.listed().there.branch, its.branch);
    assert_eq!(home.listed().there.pushed, its.pushed);
}

#[tokio::test]
async fn a_device_that_comes_back_says_which_folders_it_has() {
    let mut home = Home::new();
    home.lists();
    let stale = There {
        is_stale: true,
        ..on_branch("meh/fix-it")
    };
    home.says_what_it_has(&home.near, Some(stale.clone()));
    assert_eq!(home.listed().there, stale);
    home.is_off();
    let away = home.listed().there;
    assert_eq!((away.is_stale, away.branch), (false, stale.branch.clone()));

    home.near.comes_back(&home.gateway);
    home.says_what_it_has(&home.near, Some(stale.clone()));
    assert_eq!(home.listed().there, stale);
    home.says_what_it_has(&home.near, None);
    assert!(home.listed().there.is_plain());
}

#[tokio::test]
async fn an_older_device_says_it_all_in_one_and_its_threads_get_it() {
    let mut home = Home::new();
    home.is_not_updated();
    let (thread, its) = (home.start.id, on_branch("meh/fix-it"));
    let mut info = home.gateway.index().workers[&home.near.id].clone();
    let both = [(thread, "meh/fix-it"), (ThreadId::made_at(9), "meh/gone")];
    let in_one = &mut info.threads.in_one;
    in_one.branches = both.map(|(id, name)| (id, name.to_owned())).into();
    in_one.pushed = [(thread, its.pushed.clone().unwrap())].into();
    in_one.stale.insert(thread);
    let shown = || home.gateway.index().workers[&home.near.id].threads.clone();
    let now = There {
        is_stale: true,
        ..its
    };
    let says = |info: &WorkerInfo| {
        let info = info.clone();
        home.near.reports(&home.gateway, Report::Info { info });
    };
    says(&info);
    assert_eq!(home.listed().there, now);
    assert_eq!(shown().in_one, Default::default());

    let hello = |info: &WorkerInfo| {
        let hello = Report::Hello {
            info: info.clone(),
            threads: [(thread, (home.start.project, home.its()))].into(),
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        };
        home.near.reports(&home.gateway, hello);
    };
    hello(&info);
    assert_eq!(home.listed().there, now);
    assert_eq!(shown().in_one, Default::default());
    let saved = home.bench.opened_again().index();
    assert_eq!(
        saved.workers[&home.near.id].threads.in_one,
        Default::default()
    );
    assert_eq!(saved.threads[&thread].there.branch, now.branch);

    info.threads.in_one = Default::default();
    says(&info);
    assert!(home.listed().there.is_plain());
}

#[tokio::test]
async fn each_device_that_has_a_thread_has_a_folder_of_its_own() {
    let home = Home::new();
    home.lists();
    home.has_folder(&home.near, on_branch("meh/near"));
    home.says_what_it_has(&home.far, Some(on_branch("meh/far")));
    assert_eq!(home.listed().there, on_branch("meh/near"));
    home.has_folder(&home.far, on_branch("meh/far-later"));
    let report = Report::Thread {
        thread: home.start.id,
        project: home.start.project,
        summary: Box::new(home.its()),
    };
    home.far.reports(&home.gateway, report);
    assert_eq!(home.listed().there, on_branch("meh/near"));

    home.has(&home.near, &[]);
    assert_eq!(home.listed().worker, home.far.id);
    assert_eq!(home.listed().there, on_branch("meh/far-later"));
}

#[tokio::test]
async fn a_copy_thats_all_there_is_left_is_listed_with_its_folder() {
    let home = Home::new();
    home.lists();
    home.says_what_it_has(&home.far, Some(on_branch("meh/far")));
    let thread = home.start.id;
    home.near
        .reports(&home.gateway, Report::ThreadGone { thread });
    let report = Report::Thread {
        thread,
        project: home.start.project,
        summary: Box::new(home.its()),
    };
    home.far.reports(&home.gateway, report);
    assert_eq!(home.listed().worker, home.far.id);
    assert_eq!(home.listed().there, on_branch("meh/far"));
}
