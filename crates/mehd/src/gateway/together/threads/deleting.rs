use crate::gateway::{
    Gateway, Keep, Result, View,
    components::{github, notifications, threads},
    shared::{
        access::Caller,
        api::{where_it_runs, words},
    },
};
use meh_link::api::{
    Listed, ThreadNews, order,
    threads::{AsksAThread as _, DeleteThread},
};
use meh_proto::id::ThreadId;

pub fn went(view: &mut View, thread: ThreadId, before: &Listed) {
    threads::has_news(view, thread, ThreadNews::Gone);
    github::threads_changed(view, [(Some(&before.summary), None)]);
}

pub async fn delete_thread(gateway: Gateway, caller: Caller, asked: DeleteThread) -> Result<()> {
    let thread = asked.thread;
    gateway.with(|core| {
        let view = core.view();
        if let Some(its) = threads::starting(&view, thread) {
            let devices = core.act(&caller, Keep::ForSure, |step| {
                step.log_anyway(format!("took back new thread {thread}"));
                threads::forget_start(step, thread, its.on)
            })?;
            let mut view = core.view();
            for device in devices {
                threads::deletes_there(&mut view, device);
            }
            return Ok(());
        }
        let index = view.index();
        let what = order::Thread::new(thread, asked.command()).into();
        let words = words(index, where_it_runs(&view, thread)?, &what);
        let all = threads::with_all_below(&view, thread);
        let listed = all
            .iter()
            .filter_map(|(id, _)| index.threads.get_key_value(id));
        let listed: Vec<_> = listed.map(|(id, its)| (*id, its.clone())).collect();
        let devices = core.act(&caller, Keep::ForSure, |step| {
            for (thread, _) in &all {
                notifications::forget(step, *thread)?;
            }
            let devices = threads::delete(step, &all)?;
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            Ok(devices)
        })?;
        let mut view = core.view();
        for (thread, before) in &listed {
            went(&mut view, *thread, before);
        }
        for device in devices {
            threads::deletes_there(&mut view, device);
        }
        Ok(())
    })
}
