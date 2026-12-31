use super::{cleanup, credential_leases, install_telemetry, permissions, threads as its_threads};
use crate::{
    Components, View,
    components::{
        agents, connectors, exports, extensions, github, programs, projects, skills, spaces,
        updates,
    },
    shared::{access::is_in, devices::was_before, repositories, sign_ins},
};
use meh_link::{
    api::{News, WorkerInfo, gateway_rpc},
    placement,
};
use meh_proto::id::DeviceId;

pub fn who_is_out(view: &mut View) -> Vec<DeviceId> {
    view.ends_for_who_is_out();
    let mut linked = view.linked();
    linked.retain(|worker| !is_in(&view.index().state, *worker));
    linked
}

pub fn tell_settings(view: &mut View, workers: Vec<DeviceId>) {
    let mut state = extensions::with_files(view, view.index().state.clone());
    state.extension_facts = None;
    let hears_it_after_hello = |view: &View, worker| {
        !view.has_said_hello(worker) && placement::is_chosen_by_what_it_says(view.index(), worker)
    };
    for worker in workers {
        if hears_it_after_hello(view, worker) {
            continue;
        }
        let mut state = Box::new(state.clone());
        let its = view.links_as(worker);
        if !its.asks_for_views {
            extensions::without_those_it_has(&mut state);
        }
        extensions::without_newer_for(
            view,
            &mut state,
            its.knows_extensions,
            its.knows_provider_oauth,
        );
        extensions::show_what_needs_newer_meh(view, worker);
        extensions::only_the_chosen(&mut state, view.index(), worker);
        state.runs_on.clear();
        if !its.knows_mixed_choices {
            state.spell_out_where_its_used();
        }
        view.send(worker, gateway_rpc::State { state });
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
    spaces::follow(view);
    extensions::follow(view);
    cleanup::follow_repositories(view);
    super::views::plan_glances(view);
    permissions::follow(view);
    super::automations::follow(view);
}

pub fn who_they_were(view: &mut View) {
    let index = view.index();
    let workers = index.workers.iter();
    let changed = workers.filter_map(|(worker, info)| {
        let was = was_before(index, *worker, info);
        (info.was != was).then(|| {
            let info = info.clone();
            (*worker, Box::new(WorkerInfo { was, ..info }))
        })
    });
    for (worker, info) in changed.collect::<Vec<_>>() {
        view.show(News::Worker { worker, info });
    }
}

pub fn follow(view: &mut View) {
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
    } = view.parts();
    agents::follow(view);
    sign_ins(view);
    exports::follow(view);
    extensions::follow(view);
    github(view);
    its_threads::follow(view);
    programs::follow(view);
    projects::follow_icons(view);
    updates::changed(view);
    credential_leases::lend(view);
    install_telemetry::follow(view);
    super::views::plan_glances(view);
    permissions::follow(view);
    super::automations::follow(view);
}

pub fn sign_ins(view: &mut View) {
    sign_ins::follow(view);
    connectors::follow(view);
    skills::follow(view);
    super::views::plan_glances(view);
}

pub fn skills(view: &mut View) {
    permissions::follow(view);
}

pub fn github(view: &mut View) {
    github::follow(view);
    if github::is_news_to_others(view) {
        repositories::github_changed(view);
        skills::github_changed(view);
        extensions::github_changed(view);
    }
}
