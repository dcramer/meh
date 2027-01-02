use super::delivering::{delivers, starts_what_waits};
use crate::{View, components::threads, shared::api::may_go_on};

pub fn refuses_what_waits(view: &mut View) {
    starts_what_waits(view);
    let all = threads::threads_needing_delivery(view).into_iter();
    let off: Vec<_> = all
        .filter(|thread| may_go_on(view, *thread).is_err())
        .collect();
    for thread in off {
        delivers(view, thread);
    }
}
