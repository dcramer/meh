use super::{delivery, polling};
use crate::{
    Core, Keep, Result, View, While,
    components::{
        connectors,
        events::{self, Book, MOST_AUTOMATIC, Subscribed},
    },
    now_ms,
    shared::threads::Turned,
};
use meh_daemon_common::mcp::events::canonical_json;
use meh_link::{api::Listed, shared::ToolOwner};
use meh_proto::{
    extension::{ExtensionId, ThreadEvent, ThreadEventContext, ours_in},
    id::{EventSubscriptionId, ThreadId},
};
use std::collections::{BTreeMap, BTreeSet};

type Declared = BTreeMap<ExtensionId, Vec<ThreadEvent>>;

fn declared_by_extensions(view: &View) -> Declared {
    let state = &view.index().state;
    let mut all = Declared::new();
    for (id, kept) in &state.extensions {
        let Ok(extension) = id.parse::<ExtensionId>() else {
            continue;
        };
        if kept.service.is_none() || !state.has_on(id) {
            continue;
        }
        let events = ours_in(&kept.manifest).map(|ours| ours.thread_events);
        let events = events.unwrap_or_default();
        if !events.is_empty() && !connectors::is_signed_out(view, ToolOwner::Extension(extension)) {
            all.insert(extension, events);
        }
    }
    all
}

fn is_open(listed: &Listed) -> bool {
    listed.summary.archived.is_none() && !listed.is_hidden_automation()
}

fn subscriptions_of(
    view: &View,
    declared: &Declared,
    thread: ThreadId,
    listed: &Listed,
) -> Vec<Subscribed> {
    let (state, mut all) = (&view.index().state, vec![]);
    if !is_open(listed) {
        return all;
    }
    for (extension, events) in declared {
        let owner = ToolOwner::Extension(*extension);
        if !connectors::serves_in(state, listed.target, owner) {
            continue;
        }
        let repository = state.github_repository_for(listed.target, Some(extension.as_str()));
        let context = ThreadEventContext {
            repository: repository.as_deref(),
            branch: listed.there.branch.as_deref(),
        };
        for event in events {
            let Some(arguments) = event.arguments_for(context) else {
                continue;
            };
            let subscribed = Subscribed {
                owner,
                thread: Some(thread),
                name: event.event.clone(),
                arguments: canonical_json(&arguments),
            };
            if !all.contains(&subscribed) {
                all.push(subscribed);
            }
        }
    }
    all
}

pub(super) fn is_up_to_date(view: &View, id: EventSubscriptionId) -> bool {
    let book = events::of(view);
    let Some(its) = book.subscriptions.get(&id) else {
        return true;
    };
    let thread = its.thread.filter(|_| book.is_automatic(id));
    thread.is_none_or(|thread| {
        let listed = view.index().threads.get(&thread);
        let declared = declared_by_extensions(view);
        listed.is_some_and(|listed| {
            subscriptions_of(view, &declared, thread, listed).contains(&its.asked())
        })
    })
}

fn update(
    book: &mut Book,
    thread: ThreadId,
    wanted: Vec<Subscribed>,
    withdraws: impl Fn(ToolOwner) -> bool,
    now_ms: u64,
) {
    book.stop_listening(thread, |its| wanted.contains(its), withdraws);
    for subscribed in wanted {
        book.listen(subscribed, thread, now_ms);
    }
}

fn save(core: &mut Core, book: Book) -> Result<()> {
    if book == *events::of(&core.view()) {
        return Ok(());
    }
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        events::edit(step, |its| *its = book)
    })?;
    let mut view = core.view();
    polling::follow(&mut view);
    for thread in events::of(&view).withdrawn_threads() {
        delivery::schedule(&mut view, thread);
    }
    Ok(())
}

pub(in crate::workflows) fn follow_threads(core: &mut Core) -> Result<()> {
    let view = core.view();
    let (declared, now_ms) = (declared_by_extensions(&view), now_ms());
    let mut book = events::of(&view).clone();
    let mut wanted = BTreeMap::new();
    if !declared.is_empty() {
        let mut left = MOST_AUTOMATIC;
        let undelivered = book.undelivered_threads();
        let (first, rest): (Vec<_>, Vec<_>) = view
            .index()
            .threads
            .iter()
            .rev()
            .partition(|(thread, _)| undelivered.contains(thread));
        for (thread, listed) in first.into_iter().chain(rest) {
            let its = subscriptions_of(&view, &declared, *thread, listed);
            if its.len() > left {
                tracing::warn!("too many open threads to subscribe all of them to events");
                break;
            }
            left -= its.len();
            wanted.insert(*thread, its);
        }
    }
    let threads: BTreeSet<_> = wanted.keys().copied().collect();
    for thread in book.automatic_threads().union(&threads) {
        let wanted = wanted.remove(thread).unwrap_or_default();
        let listed = view.index().threads.get(thread);
        let listed = listed.filter(|its| is_open(its));
        let withdraws = |owner| {
            let is_declared = declared
                .keys()
                .any(|its| ToolOwner::Extension(*its) == owner);
            listed.is_some_and(|its| {
                !is_declared || !connectors::serves_in(&view.index().state, its.target, owner)
            })
        };
        update(&mut book, *thread, wanted, withdraws, now_ms);
    }
    save(core, book)
}

fn is_another_context(turned: &Turned) -> bool {
    let of = |its: &Listed| {
        let branch = its.there.branch.clone();
        (is_open(its), its.target, branch)
    };
    turned.before.as_ref().map(of) != Some(of(&turned.now))
}

pub(super) fn threads_changed(core: &mut Core, all: &[Turned]) -> Result<()> {
    match all.iter().any(is_another_context) {
        true => follow_threads(core),
        false => Ok(()),
    }
}
