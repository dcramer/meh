use crate::gateway::{
    Components, View,
    components::{agents, connectors, extensions, github, projects, skills},
    shared::{access::is_in, devices::was_before},
};
use meh_link::api::{News, WorkerInfo, order};
use meh_proto::id::DeviceId;

pub fn who_is_out(view: &mut View) -> Vec<DeviceId> {
    view.ends_for_who_is_out();
    let mut linked = view.linked();
    linked.retain(|worker| !is_in(&view.index().state, *worker));
    linked
}

pub fn for_workers(view: &View) -> order::State {
    let state = Box::new(extensions::with_files(view, view.index().state.clone()));
    order::State { state }
}

pub fn settings(view: &mut View) {
    let state = for_workers(view);
    for worker in view.linked() {
        view.send(worker, state.clone());
    }
    view.devices().have_changed();
    skills::follow(view);
}

pub fn who_they_were(view: &mut View) {
    let index = view.index();
    let workers = index.workers.iter();
    let changed = workers.filter_map(|(worker, info)| {
        let was = was_before(index, *worker, info);
        let info = Box::new(WorkerInfo {
            was,
            ..info.clone()
        });
        (info.was != index.workers[worker].was).then_some((*worker, info))
    });
    for (worker, info) in changed.collect::<Vec<_>>() {
        view.show(News::Worker { worker, info });
    }
}

pub fn follow(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        extensions: _,
        github: _,
        members: _,
        projects: _,
        skills: _,
        threads: _,
        usage: _,
    } = view.parts();
    agents::follow(view);
    connectors::follow(view);
    extensions::follow(view);
    github(view);
}

pub fn github(view: &mut View) {
    github::follow(view);
    projects::follow(view);
    if github::is_news_to_others(view) {
        skills::github_changed(view);
    }
}
