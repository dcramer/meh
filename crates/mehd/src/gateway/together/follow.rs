use crate::gateway::{
    Components, View,
    components::{connectors, extensions, github, skills},
    shared::access::is_in,
};
use meh_link::api::order;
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

pub fn follow(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        extensions: _,
        github: _,
        skills: _,
        usage: _,
    } = view.parts();
    connectors::follow(view);
    extensions::follow(view);
    github(view);
}

pub fn github(view: &mut View) {
    github::follow(view);
    if github::is_news_to_others(view) {
        skills::github_changed(view);
    }
}
