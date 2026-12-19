use crate::gateway::{
    Components, View,
    components::{connectors, skills},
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

pub fn settings(view: &mut View) {
    let state = Box::new(view.index().state.clone());
    for worker in view.linked() {
        let state = state.clone();
        view.send(worker, order::State { state });
    }
    view.devices().have_changed();
    skills::follow(view);
}

pub fn follow(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        skills: _,
        usage: _,
    } = view.parts();
    connectors::follow(view);
}
