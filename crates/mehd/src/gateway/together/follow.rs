use super::{lending, threads as its_threads};
use crate::gateway::{
    Components, View,
    components::{agents, connectors, exports, extensions, github, skills, updates},
    shared::{access::is_in, devices::was_before, sign_ins},
};
use meh_link::{
    api::{News, WorkerInfo, order},
    place,
};
use meh_proto::id::DeviceId;
use std::collections::BTreeSet;

pub fn who_is_out(view: &mut View) -> Vec<DeviceId> {
    view.ends_for_who_is_out();
    let mut linked = view.linked();
    linked.retain(|worker| !is_in(&view.index().state, *worker));
    linked
}

pub fn tell_settings(view: &mut View, workers: Vec<DeviceId>) {
    let mut state = extensions::with_files(view, view.index().state.clone());
    state.leave_out_skills_that_need_a_sign_in(|whose| sign_ins::of(view, whose).is_some());
    let hears_it_after_hello = |view: &View, worker| {
        !view.has_said_hello(worker) && place::is_chosen_by_what_it_says(view.index(), worker)
    };
    for worker in workers {
        if hears_it_after_hello(view, worker) {
            continue;
        }
        let mut state = Box::new(state.clone());
        let its = view.links_as(worker);
        extensions::without_newer(&mut state, its.knows_extensions);
        extensions::only_the_chosen(&mut state, view.index(), worker);
        if !its.asks_for_tools {
            connectors::without_services(&mut state);
        }
        state.runs_on.clear();
        if !its.knows_mixed_choices {
            state.spell_out_where_its_used();
        }
        view.send(worker, order::State { state });
    }
}

pub fn settings(view: &mut View) {
    let linked = view.linked();
    tell_settings(view, linked.clone());
    for worker in linked {
        its_threads::stops_there(view, worker);
    }
    its_threads::refuses_what_waits(view);
    view.devices_mut().have_changed();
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
        account: _,
        agents: _,
        connectors: _,
        exports: _,
        extensions: _,
        github: _,
        members: _,
        notifications: _,
        projects: _,
        sign_ins: _,
        skills: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
    } = view.parts();
    agents::follow(view);
    sign_ins(view);
    exports::follow(view);
    extensions::follow(view);
    github(view);
    its_threads::follow(view);
    updates::follow(view);
    updates::changed(view);
    lending::lend(view);
}

pub fn sign_ins(view: &mut View) {
    let signed_in = |view: &View| -> BTreeSet<_> {
        let all = view.index().sign_ins.keys();
        all.copied().collect()
    };
    let before = signed_in(view);
    sign_ins::follow(view);
    connectors::follow(view);
    if signed_in(view) != before {
        let linked = view.linked();
        tell_settings(view, linked);
    }
}

pub fn github(view: &mut View) {
    github::follow(view);
    if github::is_news_to_others(view) {
        skills::github_changed(view);
    }
}
