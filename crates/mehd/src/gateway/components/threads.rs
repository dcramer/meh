mod answers;
mod archiving;
mod changing;
mod copies;
mod deleting;
mod files;
mod following;
mod held;
mod listing;
mod owed;
mod reading;
mod requests;
mod screens;
mod starts;
mod store;
mod terminals;
mod trails;
mod waited_for;
mod waiting_starts;

pub use answers::{
    answer_is_over, answer_was_refused, has_answers, hold_answer, is_as_said, may_go,
    waiting_answers, was_last_said,
};
pub use archiving::{Wanted, has_done, is_wanted, wanted_on, wants};
pub use changing::{
    Changed, changes, changes_after, changes_on, did_change, forget_notes, is_taken_back,
    is_too_late, still_changes, waits_with,
};
pub use deleting::{
    Due, delete, deletes_there, each_with_all_below, forget_start, has_deleted, has_to_delete,
    is_to_delete, levels_above, levels_below, with_all_below,
};
#[cfg(test)]
pub use files::get_blob;
pub use files::{described, enclosed};
#[cfg(test)]
pub use following::follow_thread;
pub use following::has_news;
pub use held::{
    Written, Wrote, attached, begin_edit, edit, forget_writers, has_ahead, has_to_change_first,
    held, hold, is_as_wanted, is_paused, leave_edit, next_to_go, next_to_pause, remove,
    seen_by_now, send_paused, was_refused, with_held,
};
pub use listing::{
    Left, Listing, Said, device_is, folders_are, folders_on, forget, is_listed, is_read, is_seen,
    join, left, owed_reads, owes_no_read, threads_of, whats_new, when_device_is, who_took_over,
    with_news_of_their_pull_request,
};
pub use owed::{has_no_such_thread, hears_it, runs, tells_each, wakes};
#[cfg(test)]
pub use reading::read_trail;
pub use reading::{PAGE, drop_old_trails, keeps_trail, list_events};
pub use requests::routes;
pub use starts::{Starts, are_deleted, didnt_start, goes_to};
pub use store::{
    DELETIONS_BY_WORKER, HELD_FOR_STARTS_TOO, HELD_MESSAGES, TRAILS, WHY_NOT_SENT,
    has_its_own_folder, held_answers, held_messages, keeps_held_files_apart, kept_starting,
};
pub use terminals::has_output;
pub use trails::{OpenPage, Trails, load_trails, refresh_trails};
pub use waited_for::{are_being_listed, has_heard_from_all, tells_of_others};
pub use waiting_starts::{
    all_starting, begun_on, has_begun, holds_start, is_starting, next_to_start, start_goes,
    start_never_went, starting,
};

use crate::{
    gateway::{Result, Step, View, base::Tx},
    media::Media,
    one_at_a_time::OneAtATime,
};
use copies::Copies;
use following::Followed;
use meh_proto::id::{DeviceId, MessageId};
use meh_thread::SteadyClock;
use std::{collections::BTreeSet, sync::Arc};
use terminals::Terminals;
use waited_for::Told;

#[derive(Default)]
pub struct State {
    pub starts: Starts,
    are_being_listed: bool,
    pub sending: OneAtATime<MessageId>,
    pub listing: Listing,
    took_over: BTreeSet<DeviceId>,
    followed: Followed,
    terminals: Terminals,
    told_of_others: Told,
    pub clock: SteadyClock,
    pub media: Arc<Media>,
    pub trails: Trails,
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        starts: starts::load(tx)?,
        listing: listing::load(tx)?,
        ..State::default()
    })
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<Vec<Left>> {
    starts::forget_device(step, device)?;
    waiting_starts::forget_device(step, device)?;
    listing::forget_device(step, device)
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    starts::replace_device(step, old, new)?;
    waiting_starts::replace_device(step, old, new)?;
    held::replace_writer(step, old, new)?;
    answers::replace_who_answered(step, old, new)?;
    listing::replace_device(step, old, new)
}

pub fn follow(view: &mut View) {
    following::follow(view);
}

pub fn says_whats_there(view: &mut View, device: DeviceId) {
    following::says_whats_there(view, device);
    terminals::is_back(view, device);
}

pub fn disconnected(view: &View, device: DeviceId) {
    following::disconnected(view, device);
    terminals::disconnected(view, device);
}
