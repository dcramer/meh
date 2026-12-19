use crate::gateway::{Components, View, components::skills};
use meh_link::api::order;

pub fn follow(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        skills: _,
        usage: _,
    } = view.parts();
    let state = Box::new(view.index().state.clone());
    for worker in view.linked() {
        let state = state.clone();
        view.send(worker, order::State { state });
    }
    skills::follow(view);
}
