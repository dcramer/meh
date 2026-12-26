mod adopting;
mod answering;
mod archiving;
mod changing;
mod clicked;
mod deleting;
mod delivering;
pub mod expiring;
mod marking;
mod reported;
mod searching;
mod sending;
mod starting;
#[cfg(test)]
mod tests;
mod turned_off;

pub use adopting::{adopt_thread, detach_thread};
pub use answering::answer_question;
pub use archiving::{archive_thread, restore_thread, stays_open_at_the_gateway};
pub use changing::{
    cancel_wait, choose_model, clear_goal, dismiss_question, dont_resume, edit_goal, keep_note,
    mark_unread, pin_thread, rename_thread, resume_goal,
};
pub use clicked::{TOO_MUCH, does_whats_clicked};
pub use deleting::{delete_thread, delete_threads};
pub use delivering::starts_what_waits;
pub use expiring::{by_itself::count_expiring, expire_threads};
pub use marking::{Unheard, hear, read, read_thread, see_in_panel};
pub use reported::{
    folders_are, follow_their_pull_requests, happened, has_folders, is_gone, left_a_trail, says,
    says_hello,
};
pub use searching::{search_threads, searches};
pub use sending::{
    GIVES_UP_AFTER, Sent, begin_edit, edit_message, leave_edit, passes, remove_message,
    send_message, send_paused, sends_or_holds, starts_in_others, streams_files, use_panel,
};
pub use starting::{is_below_another_project, start_thread, starts, waits_for_a_check};
pub use turned_off::{refuses_what_waits, stops_there};

use crate::gateway::{
    Result, Step, View,
    components::{
        notifications,
        threads::{self, Left},
    },
    shared::{api::Routes, threads::Turned},
};
use meh_link::api::threads::SearchThreads;
use meh_proto::id::DeviceId;

pub fn routes() -> Routes {
    Routes::default()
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
        .on(detach_thread)
        .on(choose_model)
        .on(mark_unread)
        .on(archive_thread)
        .on(restore_thread)
        .on(delete_thread)
        .on(delete_threads)
        .on(expire_threads)
        .on(count_expiring)
        .live::<SearchThreads, _, _, _>(search_threads)
}

fn catches_up(view: &mut View, device: DeviceId) {
    turned_off::stops_there(view, device);
    match threads::changes_on(view, device).is_empty() {
        true => archiving::archives_there(view, device),
        false => changing::changes_there(view, device),
    }
    marking::hears_what_it_missed(view, device);
    delivering::delivers_there(view, device);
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
        was_left(step, &left)?;
    }
    Ok(())
}

fn was_left(step: &mut Step, left: &Left) -> Result<()> {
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
            notifications::threads_changed(step, &[turned])
        }
        None => notifications::forget(step, *thread),
    }
}
