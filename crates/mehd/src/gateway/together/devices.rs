use crate::gateway::{View, components::skills};
use meh_proto::id::DeviceId;

pub fn connected(view: &mut View, worker: DeviceId) {
    skills::connected(view, worker);
}

pub fn apps_are_open(view: &mut View, are: bool) {
    view.work(|work| work.apps_are_open(are));
}

pub fn github_changed(view: &mut View) {
    skills::github_changed(view);
}
