use super::{super::follow, delivering::Queue, *};

fn part(home: &Home, threads: &[(ThreadId, Summary)]) -> Report {
    let its = threads.iter().cloned();
    let its = its.map(|(id, its)| (id, (home.start.project.into(), its)));
    Report::Threads {
        threads: its.collect(),
        there: Default::default(),
    }
}

fn last(home: &Home, threads: &[(ThreadId, Summary)], came: usize) -> Report {
    let index = home.gateway.index();
    let its = threads.iter().cloned();
    let its = its.map(|(id, its)| (id, (home.start.project.into(), its)));
    Report::Hello {
        info: index.workers[&home.near.id].clone(),
        threads: its.collect(),
        projects: Default::default(),
        profiles: Default::default(),
        there: Default::default(),
        parts: came,
    }
}

fn listed(home: &Home) -> Vec<ThreadId> {
    home.gateway.index().threads.into_keys().collect()
}

fn three(home: &Home) -> [(ThreadId, Summary); 3] {
    [1, 2, 3].map(|at| (ThreadId::made_at(at), home.its()))
}

#[test]
fn threads_in_parts_are_listed_together_once_all_came() {
    let home = Home::new();
    let all = three(&home);
    home.near.reports(&home.gateway, part(&home, &all[..1]));
    home.near.reports(&home.gateway, part(&home, &all[1..2]));
    assert_eq!(listed(&home), []);
    home.near.reports(&home.gateway, last(&home, &all[2..], 2));
    assert_eq!(listed(&home), all.clone().map(|(id, _)| id));
    home.near.reports(&home.gateway, last(&home, &all[..1], 0));
    assert_eq!(listed(&home), [all[0].0], "a part counts for one hello");
}

#[test]
fn nothing_is_gone_because_a_part_never_came() {
    let mut home = Home::new();
    let all = three(&home);
    home.has(&home.near, &all);
    let known = all.clone().map(|(id, _)| id);
    home.near.reports(&home.gateway, part(&home, &all[..1]));
    home.near.reports(&home.gateway, last(&home, &all[1..2], 2));
    assert_eq!(listed(&home), known);
    let is_linked = home.gateway.is_linked(home.near.id);
    assert!(!is_linked, "it links again, and then says all it has");

    home.near.comes_back(&home.gateway);
    home.near.reports(&home.gateway, part(&home, &all[..1]));
    home.near.comes_back(&home.gateway);
    assert_eq!(listed(&home), known);
    home.near.reports(&home.gateway, last(&home, &all[1..], 0));
    assert_eq!(listed(&home), known[1..], "the last link's part is gone");
}

#[tokio::test]
async fn what_waits_goes_once_its_device_said_all_it_has() {
    let mut queue = Queue::while_its_off();
    queue.writes(queue.laptop(), 10, "First", None).await;
    let thread = (queue.home.start.id, queue.home.its());
    let gateway = queue.home.gateway.clone();
    queue.home.near.comes_back(&gateway);
    let first = part(&queue.home, &[thread]);
    queue.home.near.reports(&gateway, first);
    gateway.with(|core| follow(&mut core.view()));
    queue.writes(queue.laptop(), 11, "Second", None).await;
    queue.nothing_comes().await;
    assert_eq!(queue.held().len(), 2);
    let hello = last(&queue.home, &[], 1);
    queue.home.near.reports(&gateway, hello);
    queue.comes().await;
}
