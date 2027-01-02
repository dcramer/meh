use super::{
    automatic, polling,
    subscribing::{self, as_arguments},
    webhooks,
};
use crate::{
    Core, Gateway, Keep, Result, Step, View, While,
    base::work::{Did, Every, Job, Next},
    components::{
        automations, connectors,
        events::{self, Subscribed},
    },
    now_ms,
    workflows::automations::execution_target,
};
use meh_link::{
    api::{
        automations::{AutomationDetail, AutomationSchedule},
        background_jobs::{JobKey, JobKind},
    },
    rpc::RpcError,
};
use meh_proto::{
    id::{AutomationId, EventSubscriptionId},
    thread::ThreadTarget,
};
use std::{collections::BTreeMap, time::Duration};

const RUN_LIMIT: Duration = Duration::from_secs(60);
const TOO_MANY: &str = "meh already listens for 50 events. Pause another automation first";

fn subscribed_by(schedule: &AutomationSchedule) -> Option<Subscribed> {
    let AutomationSchedule::Event {
        whose,
        name,
        arguments,
    } = schedule
    else {
        return None;
    };
    Some(Subscribed {
        owner: *whose,
        thread: None,
        name: name.clone(),
        arguments: as_arguments(arguments).ok()?,
    })
}

fn has_access(view: &View, its: &AutomationDetail) -> bool {
    let AutomationSchedule::Event { whose, .. } = its.definition.schedule else {
        return true;
    };
    let state = &view.index().state;
    let target = execution_target(state, its.owner, its.definition.envelope.target_project);
    target.is_ok_and(|target| connectors::serves_in(state, target, whose))
}

pub(super) fn without_access(view: &View, id: EventSubscriptionId) -> Result<Vec<AutomationId>> {
    let mut out = vec![];
    for automation in events::of(view).automations_of(id) {
        let its = view.read(|db| automations::load_one(db, automation))?;
        if its.is_some_and(|its| !has_access(view, &its)) {
            out.push(automation);
        }
    }
    Ok(out)
}

fn as_sentence(why: &str) -> String {
    let mut letters = why.chars();
    let first = letters.next().map(|it| it.to_uppercase().to_string());
    let end = if why.ends_with('.') { "" } else { "." };
    format!("{}{}{end}", first.unwrap_or_default(), letters.as_str())
}

pub(super) fn pause(step: &mut Step, all: &[AutomationId], why: &str) -> Result<()> {
    for automation in all {
        let left = events::edit(step, |book| book.leave(*automation))?;
        let its = automations::load_one(step.tx(), *automation)?;
        let listens = |its: &AutomationDetail| {
            let subscribed = subscribed_by(&its.definition.schedule);
            its.definition.enabled && left.is_some() && subscribed == left
        };
        if let Some(its) = its.filter(listens) {
            let now_ms = step.now_ms();
            automations::pause_with_drift(step, its, now_ms, as_sentence(why))?;
        }
    }
    Ok(())
}

pub(super) fn listens(
    step: &Step,
    automation: AutomationId,
    subscribed: &Subscribed,
) -> Result<bool> {
    let its = automations::load_one(step.tx(), automation)?;
    let listens = |its: AutomationDetail| {
        its.definition.enabled
            && subscribed_by(&its.definition.schedule).as_ref() == Some(subscribed)
    };
    Ok(step.index().state.advanced.automations && its.is_some_and(listens))
}

fn that_listen(view: &View) -> Result<BTreeMap<AutomationId, Subscribed>> {
    let index = view.index();
    let mut all = BTreeMap::new();
    if !index.state.advanced.automations {
        return Ok(all);
    }
    for (id, its) in &index.automations {
        if !its.enabled || !its.schedule.is_event() {
            continue;
        }
        let its = view.read(|db| automations::load_one(db, *id))?;
        let subscribed = its.and_then(|its| subscribed_by(&its.definition.schedule));
        all.extend(subscribed.map(|subscribed| (*id, subscribed)));
    }
    Ok(all)
}

pub(in crate::workflows) fn follow_automations(core: &mut Core) -> Result<()> {
    let view = core.view();
    let (listen, now_ms) = (that_listen(&view)?, now_ms());
    let is_on = view.index().state.advanced.automations;
    let before = events::of(&view);
    let mut book = before.clone();
    for automation in before.automations.keys() {
        if !listen.contains_key(automation) {
            book.leave(*automation);
        }
    }
    for (automation, subscribed) in listen {
        book.join(subscribed, automation, now_ms);
    }
    if book == *before {
        return Ok(());
    }
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        if !is_on {
            automations::drop_events_of_all(step)?;
        }
        events::edit(step, |its| *its = book)
    })?;
    polling::follow(&mut core.view());
    Ok(())
}

async fn run(gateway: Gateway) -> Did {
    gateway.with(|core| {
        follow_automations(core)?;
        automatic::follow_threads(core)
    })?;
    Ok(Next::Never)
}

pub fn schedule_subscriptions(view: &mut View) {
    let key = JobKey::new(JobKind::EventAutomations, "");
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: RUN_LIMIT,
        is_shown: false,
    };
    view.work(|work| {
        work.want(job, |gateway, _| run(gateway));
        work.again(&key);
        work.there_is_more(&key);
    });
}

pub async fn check_event(
    gateway: &Gateway,
    target: ThreadTarget,
    schedule: &AutomationSchedule,
) -> Result<()> {
    let Some(subscribed) = subscribed_by(schedule) else {
        return Ok(());
    };
    let (is_known, is_full, connector) = gateway.with(|core| {
        let view = core.view();
        let book = events::of(&view);
        (
            book.find(&subscribed).is_some(),
            book.is_full(now_ms()),
            view.index().state.tool_owner_name(subscribed.owner),
        )
    });
    if is_known {
        return Ok(());
    }
    if is_full {
        return Err(RpcError::from(TOO_MANY).into());
    }
    let (owner, name) = (subscribed.owner, &subscribed.name);
    let listed = subscribing::listed_event(gateway, target, owner, &connector, name).await?;
    if !webhooks::needs_webhooks(&listed.event) {
        subscribing::first_poll(gateway, &subscribed, None, false).await?;
    }
    Ok(())
}
