mod answering;
mod archiving;
mod changing;
mod deleting;
mod delivering;
mod disabled_policy;
pub mod expiring;
mod panel_actions;
mod read_state;
mod reading;
pub(crate) mod reparent;
mod searching;
pub mod sending;
mod starting;
#[cfg(test)]
mod tests;
mod worker_reports;

pub use answering::answer_question;
pub use archiving::{archive_thread, restore_thread, stays_open_at_the_gateway};
pub use changing::{
    cancel_wait, choose_model, clear_goal, dismiss_question, dont_resume, edit_goal, keep_note,
    mark_unread, pin_thread, rename_thread, resume_goal, suggest_title,
};
pub use deleting::{
    delete_thread, delete_thread_with_artifacts, delete_threads, delete_threads_with_artifacts,
    delete_with, delete_with_before,
};
pub use delivering::starts_what_waits;
pub use disabled_policy::refuses_what_waits;
pub use expiring::{auto_expire::count_expiring, expire_threads};
pub use panel_actions::{TOO_MUCH, does_whats_clicked};
pub use read_state::{Unheard, hear, read, read_thread, see_in_panel};
pub use reading::{follow_thread, list_events, list_turns};
pub use reparent::{adopt_thread, detach_thread, detaches};
#[cfg(test)]
pub use searching::searches;
pub use searching::{search_threads, searches_in_group};
pub use sending::{
    GIVES_UP_AFTER, Sent, begin_edit, check_reply, edit_message, leave_edit, passes,
    passes_once_its_back, remove_message, send_message, send_or_queue, send_paused,
    starts_in_others, use_panel,
};
pub use starting::{is_below_another_project, start_thread, starts, waits_for_a_check};
pub use worker_reports::{
    folders_are, follow_their_pull_requests, happened, is_gone, left_a_trail, says, says_hello,
};

use super::{permissions, spaces};
use crate::{
    Result, Step, View,
    components::{
        artifacts, notifications,
        permissions::thread_is_gone,
        threads::{self, Left},
    },
    shared::{api::Routes, threads::Turned},
};
use meh_link::api::threads::{FollowThread, SearchThreads};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeSet;

pub fn routes() -> Routes {
    Routes::default()
        .on(list_events)
        .on(list_turns)
        .live::<FollowThread, _, _, _>(follow_thread)
        .on(start_thread)
        .on(send_message)
        .on(answer_question)
        .on(edit_message)
        .on(begin_edit)
        .on(leave_edit)
        .on(send_paused)
        .on(remove_message)
        .on(use_panel)
        .on(read_thread)
        .on(see_in_panel)
        .on(pin_thread)
        .on(cancel_wait)
        .on(edit_goal)
        .on(resume_goal)
        .on(clear_goal)
        .on(dismiss_question)
        .on(dont_resume)
        .on(keep_note)
        .on(rename_thread)
        .on(suggest_title)
        .on(detach_thread)
        .on(reparent::move_below)
        .on(choose_model)
        .on(mark_unread)
        .on(archive_thread)
        .on(restore_thread)
        .on(delete_thread)
        .on(delete_thread_with_artifacts)
        .on(delete_threads)
        .on(delete_threads_with_artifacts)
        .on(expire_threads)
        .on(count_expiring)
        .live::<SearchThreads, _, _, _>(search_threads)
}

pub fn threads_changed(step: &mut Step, turned: &[Turned]) -> Result<()> {
    let settled = permissions::threads_changed(step, turned)?;
    notifications::threads_changed(step, settled.as_deref().unwrap_or(turned))
}

fn is_forgotten(step: &mut Step, thread: ThreadId) -> Result<BTreeSet<DeviceId>> {
    thread_is_gone(step, thread)?;
    notifications::forget(step, thread)?;
    let mut artifact_devices = BTreeSet::new();
    let is_live_space_thread = step
        .index()
        .spaces
        .values()
        .any(|space| space.thread_id == thread);
    if !is_live_space_thread {
        let root = meh_link::api::artifacts::root_of(step.index(), thread);
        let root_survives = root != thread
            && (meh_link::api::artifacts::space_for_owner(step.index(), root).is_some()
                || step.index().threads.contains_key(&root));
        if root_survives {
            artifact_devices = artifacts::rehome_for_thread(step, thread, root)?;
        } else {
            artifact_devices = artifacts::delete_for_thread(step, thread)?;
        }
    }
    crate::components::automations::thread_is_gone(step, thread)?;
    crate::components::events::thread_is_gone(step, thread)?;
    Ok(artifact_devices)
}

fn catches_up(view: &mut View, device: DeviceId) {
    match threads::changes_on(view, device).is_empty() {
        true => archiving::archives_there(view, device),
        false => changing::changes_there(view, device),
    }
    read_state::hears_what_it_missed(view, device);
    delivering::delivers_there(view, device);
    spaces::deletes_there(view, device);
    super::artifacts::reconcile_device(view, device);
    permissions::delivers_there(view, device);
    super::automations::worker_online(view);
    super::events::device_is_back(view, device);
}

pub fn follow(view: &mut View) {
    threads::follow(view);
    for device in threads::who_took_over(view) {
        catches_up(view, device);
    }
    delivering::follow(view);
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    for left in threads::forget_device(step, device)? {
        let _ = was_left(step, &left)?;
    }
    Ok(())
}

fn was_left(step: &mut Step, left: &Left) -> Result<BTreeSet<DeviceId>> {
    let Left {
        thread,
        before,
        now,
    } = left;
    match now {
        Some(now) => {
            let turned = Turned {
                thread: *thread,
                before: Some(before.clone()),
                now: now.clone(),
            };
            threads_changed(step, &[turned])?;
            Ok(BTreeSet::new())
        }
        None => is_forgotten(step, *thread),
    }
}
