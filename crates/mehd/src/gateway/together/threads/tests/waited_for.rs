use super::*;
use crate::gateway::{Keep, While, bench::Adds};
use meh_link::{
    api::members::{RemoveDevice, ReplaceDevice},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    event::{Awaited, Wait},
    id::WaitId,
};
use std::collections::BTreeMap;

const CHILD: u64 = 20;

fn thread(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn wait(at: u64) -> WaitId {
    format!("{at:026}").parse().unwrap()
}

struct Waiting {
    home: Home,
    waits: Summary,
}

type Said = (Vec<WaitId>, BTreeMap<ThreadId, Option<(DeviceId, bool)>>);

impl Waiting {
    fn on(home: Home) -> Self {
        let id = home.gateway.with(|core| core.view().own());
        let (link, orders) = home.gateway.link(id);
        home.says_hello(&Worker { id, link, orders }, false);
        let waits = home.its();
        Self { home, waits }
    }

    fn for_a_child() -> Self {
        let mut its = Self::on(Home::new());
        its.is(CHILD, true, 5);
        its.begins(1, &[CHILD]);
        its
    }

    fn begins(&mut self, id: u64, others: &[u64]) {
        self.waits.waits = vec![Wait {
            id: wait(id),
            what: Awaited::Threads {
                threads: others.iter().copied().map(thread).collect(),
            },
            text: "others".into(),
            until_ms: u64::MAX,
        }];
        let report = Report::Thread {
            thread: self.home.start.id,
            project: self.home.start.project,
            summary: Box::new(self.waits.clone()),
        };
        self.home.near.reports(&self.home.gateway, report);
    }

    fn child(&self, running: bool, seq: u64) -> Summary {
        let mut its = self.home.its();
        if running {
            let (seq, at_ms, kind) = (2, 1, EventKind::TurnStarted);
            its.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        its.seq = seq;
        its
    }

    fn says(&self, on: &Worker, at: u64, summary: Summary) {
        let report = Report::Thread {
            thread: thread(at),
            project: self.home.start.project,
            summary: Box::new(summary),
        };
        on.reports(&self.home.gateway, report);
    }

    fn is(&self, at: u64, running: bool, seq: u64) {
        self.says(&self.home.far, at, self.child(running, seq));
    }

    fn heard(&mut self) -> Vec<Said> {
        let orders = std::iter::from_fn(|| self.home.near.orders.try_recv().ok());
        let said = orders.filter_map(|order| match order.what {
            What::Others(its) => Some(its),
            _ => None,
        });
        let start = self.home.start.id;
        said.map(|its| {
            assert_eq!(its.thread, start);
            let is = |listed: Listed| (listed.worker, !listed.status.is_over());
            let are = its.are.into_iter().map(|(id, its)| (id, its.map(is)));
            (its.waits, are.collect())
        })
        .collect()
    }

    fn is_told(&mut self, id: u64, are: &[(u64, Option<(DeviceId, bool)>)]) {
        let are = are.iter().map(|(at, is)| (thread(*at), *is)).collect();
        assert_eq!(self.heard(), [(vec![wait(id)], are)]);
    }

    fn far(&self) -> DeviceId {
        self.home.far.id
    }
}

#[tokio::test]
async fn a_device_is_told_of_what_its_threads_wait_for_only_when_that_matters() {
    let mut its = Waiting::for_a_child();
    let far = its.far();
    its.is_told(1, &[(CHILD, Some((far, true)))]);

    its.is(CHILD, true, 6);
    its.is(CHILD, true, 7);
    assert_eq!(its.heard(), [], "it only goes on");

    its.is(CHILD, false, 8);
    its.is_told(1, &[(CHILD, Some((far, false)))]);
    its.is(CHILD, false, 9);
    its.is_told(1, &[(CHILD, Some((far, false)))]);

    its.begins(2, &[CHILD]);
    its.is_told(2, &[(CHILD, Some((far, false)))]);

    its.waits.waits.clear();
    its.begins(3, &[]);
    its.is(CHILD, true, 10);
    assert_eq!(its.heard(), []);
}

#[tokio::test]
async fn it_hears_of_one_that_is_gone_wherever_that_ran() {
    let mut its = Waiting::for_a_child();
    its.heard();
    let gone = Report::ThreadGone {
        thread: thread(CHILD),
    };
    its.home.far.reports(&its.home.gateway, gone);
    its.is_told(1, &[(CHILD, None)]);

    its.says(&its.home.near, 21, its.child(true, 3));
    its.begins(2, &[21]);
    assert_eq!(its.heard(), [], "it knows its own");
    let gone = Report::ThreadGone { thread: thread(21) };
    its.home.near.reports(&its.home.gateway, gone);
    its.is_told(2, &[(21, None)]);
}

#[tokio::test]
async fn it_hears_when_the_other_device_is_removed_or_replaced() {
    let mut its = Waiting::for_a_child();
    let far = its.far();
    its.heard();
    its.home.gateway.set(RemoveDevice { device: far }).unwrap();
    let last = its.heard().pop().unwrap();
    assert_eq!(last.1, [(thread(CHILD), None)].into());

    let mut its = Waiting::for_a_child();
    let (old, new) = (its.far(), Worker::joins(&its.home.gateway, 4).id);
    its.heard();
    its.home
        .gateway
        .with(|core| {
            let replaces = ReplaceDevice { device: new, old };
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.replace(&replaces)
            })
        })
        .unwrap();
    let last = its.heard().pop().unwrap();
    assert_eq!(last.1, [(thread(CHILD), Some((new, true)))].into());
}

#[tokio::test]
async fn it_hears_again_after_each_link_and_each_start_of_the_gateway() {
    let mut its = Waiting::for_a_child();
    let far = its.far();
    let waits = [(its.home.start.id, its.waits.clone())];
    let child = [(CHILD, Some((far, true)))];
    its.is_told(1, &child);

    its.home.comes_back_with(&waits);
    its.is_told(1, &child);
    its.home.is_off();
    its.is(CHILD, false, 8);
    its.home.comes_back_with(&waits);
    its.is_told(1, &[(CHILD, Some((far, false)))]);

    its.home.restarts();
    its.home.has(&its.home.near, &waits);
    its.is_told(1, &[(CHILD, Some((far, false)))]);
}

#[tokio::test]
async fn one_that_nobody_knows_is_deleted_only_once_every_device_was_heard() {
    let mut its = Waiting::on(Home::new());
    let new = DeviceId::made_at(9);
    let device = Introduction {
        id: new,
        key: DeviceKey::generate().public(),
        name: "new".into(),
        kind: DeviceKind::Computer,
    };
    its.home.gateway.set(Adds::Device { device }).unwrap();
    its.begins(1, &[CHILD]);
    assert_eq!(its.heard(), [], "the new one may have it");
    its.home.gateway.set(RemoveDevice { device: new }).unwrap();
    its.is_told(1, &[(CHILD, None)]);
}

#[tokio::test]
async fn one_on_a_device_thats_heard_for_the_first_time_isnt_deleted_before_its_listed() {
    let mut its = Waiting::on(Home::new());
    let new = Worker::joins(&its.home.gateway, 9);
    its.begins(1, &[CHILD]);
    assert_eq!(its.heard(), []);
    its.home.has(&new, &[(thread(CHILD), its.child(true, 5))]);
    its.is_told(1, &[(CHILD, Some((new.id, true)))]);
}

#[tokio::test]
async fn an_older_device_isnt_told() {
    let mut home = Home::new();
    home.is_older = true;
    home.says_hello(&home.near, true);
    let mut its = Waiting::on(home);
    its.is(CHILD, true, 5);
    its.begins(1, &[CHILD]);
    its.is(CHILD, false, 6);
    assert_eq!(its.heard(), []);
}

#[tokio::test]
async fn it_hears_of_one_in_another_project_as_long_as_that_is_in_its_group() {
    let mut its = Waiting::on(Home::new());
    let web = ProjectId::made_at(2);
    let adds = |group: Option<&str>| Project {
        group: group.map(str::to_owned),
        ..Project::default()
    };
    let has = |its: &Waiting, group| {
        let project = adds(group);
        its.home.bench.edits(|state| {
            state.projects.insert(web, project);
        })
    };
    has(&its, None).unwrap();
    let report = Report::Thread {
        thread: thread(CHILD),
        project: web,
        summary: Box::new(its.child(true, 5)),
    };
    its.home.far.reports(&its.home.gateway, report);
    its.begins(1, &[CHILD]);
    let far = its.far();
    its.is_told(1, &[(CHILD, Some((far, true)))]);
    has(&its, Some("Work")).unwrap();
    its.is_told(1, &[(CHILD, None)]);
}
