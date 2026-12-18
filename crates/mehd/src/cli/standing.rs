use super::{
    out::Out,
    reach::{self, Reach, Way},
    setup::owner,
    threads::{self, question, waits},
    updates,
};
use crate::{
    config,
    names::{self, Named},
    now_ms,
    problem::{Problem, Result},
    words,
};
use meh_link::{
    api::{NewVersion, WorkerInfo},
    release::{VERSION, name},
};
use meh_proto::{
    event::EventKind,
    thread::{Mark, Need, Summary},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

const PATIENCE: Duration = Duration::from_secs(4);
const MOST_LISTED: usize = 12;

pub async fn show(out: Out) -> Result<()> {
    let Some(way) = reach::way()? else {
        out.say(format!(
            "meh {}. This device isn't set up yet.\n",
            name(VERSION)
        ));
        out.say("  Make it your gateway       meh setup gateway");
        out.say("  Or join the one you have   meh setup join <address>\n");
        out.say("Everything else: meh --help");
        out.data(&json!({"version": VERSION, "set_up": false}));
        return Ok(());
    };
    if way.only_runs_threads {
        out.say("To see your threads here: meh setup join <link> --script <name>\n");
        return status(out).await;
    }
    let reach = Arc::new(way.reach().await?);
    let now = now_ms();
    let all = reach.threads();
    let open: Vec<_> = all
        .iter()
        .filter(|it| it.summary().archived.is_none())
        .collect();
    let with = |fits: &dyn Fn(&Summary) -> bool| {
        let its = open.iter().filter(|it| fits(it.summary()));
        let mut its: Vec<&Named> = its.copied().collect();
        its.sort_by_key(|it| it.summary().waiting_since_ms.unwrap_or_default());
        its
    };
    let needs_you = with(&|it| it.mark() == Mark::NeedsYou);
    let unread = with(&Summary::is_unread);
    let running = with(&|it| it.mark() == Mark::Running);
    let waiting = with(&|it| matches!(it.mark(), Mark::Waiting | Mark::Paused));

    let choices = all_at_once(&reach, &needs_you, has_choices).await;
    let turns = all_at_once(&reach, &running, turn).await;

    out.say(headline(&reach));
    let name = |it: &Named| names::name(&all, it);
    if !needs_you.is_empty() {
        out.say("\nNeeds you");
        let rows = needs_you.iter().map(|it| need(it, name(it), now));
        let rows = out.aligned(&rows.collect::<Vec<_>>());
        for (at, (row, it)) in rows.iter().zip(&needs_you).enumerate() {
            out.say(row);
            let has_choices = choices.get(at).copied().unwrap_or_default();
            out.say(format!(
                "    {}",
                next_step(it.summary(), &name(it), has_choices)
            ));
        }
    }
    if !unread.is_empty() {
        out.say("\nUnread");
        let rows = unread.iter().map(|it| {
            let summary = it.summary();
            let age = words::span(now.saturating_sub(summary.last_active_ms));
            let how = match summary.mark() {
                Mark::Failed => "failed",
                _ => "finished",
            };
            vec![name(it), it.project.clone(), format!("{how} {age} ago")]
        });
        out.list(&rows.collect::<Vec<_>>());
    }
    if !running.is_empty() {
        out.say("\nRunning");
        let rows = running.iter().enumerate().map(|(at, it)| {
            let turn = turns.get(at).copied().flatten();
            let time = turn.map(|(since, _)| words::span(now.saturating_sub(since)));
            let steps = turn.filter(|(_, steps)| *steps > 0);
            vec![
                name(it),
                it.project.clone(),
                it.computer.clone(),
                time.unwrap_or_default(),
                steps.map_or_else(String::new, |(_, steps)| words::count(steps, "step")),
            ]
        });
        out.list(&rows.collect::<Vec<_>>());
    }
    if !waiting.is_empty() {
        out.say("\nWaiting");
        let rows = waiting.iter().map(|it| {
            let summary = it.summary();
            vec![name(it), it.project.clone(), waits_for(summary, now)]
        });
        out.list(&rows.collect::<Vec<_>>());
    }
    if [&needs_you, &unread, &running, &waiting]
        .iter()
        .all(|its| its.is_empty())
    {
        out.say("\nNothing needs you, and nothing is running.");
    }
    let wrong = wrong(&reach, now);
    if !wrong.is_empty() {
        out.say(format!("\n{}", wrong.join("\n")));
    }

    let json = |its: &[&Named]| its.iter().map(|it| it.as_json(&all)).collect::<Vec<_>>();
    out.data(&json!({
        "version": VERSION, "set_up": true,
        "gateway": reach.device_name(reach.gateway()),
        "needs_you": json(&needs_you), "unread": json(&unread), "running": json(&running), "waiting": json(&waiting),
        "problems": wrong,
    }));
    Ok(())
}

fn headline(reach: &Reach) -> String {
    let gateway = reach.device_name(reach.gateway());
    let all = reach.index.workers.len();
    let online = reach.index.workers.values().filter(|info| info.online);
    let own = reach.own().map(|id| reach.device_name(id));
    let place = match own {
        Some(own) if reach.gateway_is_here() => format!("on {own}, your gateway"),
        Some(own) => format!("on {own}. Your gateway is {gateway}"),
        None => format!("connected to {gateway}, your gateway"),
    };
    let computers = words::count(all, "device");
    format!(
        "meh {} {place}. {computers}, {} online.",
        name(VERSION),
        online.count()
    )
}

fn need(thread: &Named, name: String, now: u64) -> Vec<String> {
    let summary = thread.summary();
    let since = summary.waiting_since_ms.unwrap_or(summary.last_active_ms);
    let age = words::span(now.saturating_sub(since));
    let what = if let Some(sign_in) = &summary.sign_in {
        sign_in.clone()
    } else {
        format!("asked {age} ago")
    };
    vec![format!("● {name}"), thread.project.clone(), what]
}

fn next_step(summary: &Summary, name: &str, has_choices: bool) -> String {
    if summary.now().needs != Some(Need::Answer) {
        return format!("meh thread read {name}");
    }
    let answer = if has_choices { "1" } else { "\"...\"" };
    format!("meh thread answer {name} {answer}")
}

async fn all_at_once<T, F>(
    reach: &Arc<Reach>,
    threads: &[&Named],
    ask: impl Fn(Arc<Reach>, Named) -> F,
) -> Vec<T>
where
    T: Default + Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let asked = threads.iter().take(MOST_LISTED);
    let asked = asked.map(|thread| tokio::spawn(ask(reach.clone(), (*thread).clone())));
    let mut answers = vec![];
    for answer in asked.collect::<Vec<_>>() {
        answers.push(answer.await.unwrap_or_default());
    }
    answers
}

async fn has_choices(reach: Arc<Reach>, thread: Named) -> bool {
    let Some(id) = thread.summary().question else {
        return false;
    };
    let is_there = |events: &[_]| question(events, id).is_some();
    let finding = threads::newest_until(&reach, &thread, is_there);
    let events = tokio::time::timeout(PATIENCE, finding).await;
    let events = events.ok().and_then(Result::ok).unwrap_or_default();
    question(&events, id).is_some_and(|question| !question.choices.is_empty())
}

async fn turn(reach: Arc<Reach>, thread: Named) -> Option<(u64, usize)> {
    let starts = |event: &meh_proto::event::Event| matches!(event.kind, EventKind::TurnStarted);
    let is_there = |events: &[_]| events.iter().any(starts);
    let finding = threads::newest_until(&reach, &thread, is_there);
    let events = tokio::time::timeout(PATIENCE, finding).await.ok()?.ok()?;
    let at = events.iter().rposition(starts)?;
    let steps = events[at..].iter().filter_map(|event| match &event.kind {
        EventKind::Step(step) => Some(step.id.as_str()),
        _ => None,
    });
    Some((events[at].at_ms, steps.collect::<BTreeSet<_>>().len()))
}

fn wrong(reach: &Reach, now: u64) -> Vec<String> {
    let mut lines = vec![];
    let is_automatic = !reach.index.state.no_updates;
    for (&id, info) in &reach.index.workers {
        let name = reach.device_name(id);
        if !info.online {
            let since = words::offline(&name, None, info.gone_ms, now);
            lines.push(format!("{since}  meh doctor {name}"));
            continue;
        }
        for problem in info.all_problems() {
            lines.push(format!("{name}: {problem}"));
        }
        if let Some(update) = &info.update
            && needs_a_word(update, is_automatic)
        {
            let what = updates::say(update, is_automatic, now);
            lines.push(format!("{name}: {what}.  meh update {name}"));
        }
    }
    lines
}

fn needs_a_word(update: &NewVersion, is_automatic: bool) -> bool {
    update.went_wrong() || (update.by_ms.is_none() && !is_automatic)
}

pub async fn status(out: Out) -> Result<()> {
    let home = config::home();
    if !home.0.join("meh.json").exists() {
        return Err(reach::not_set_up());
    }
    let mut status = owner(&home, "status", Value::Null).await?;
    let text = |key: &str| status[key].as_str().unwrap_or("?").to_owned();
    let gateway = status["gateway"].as_array();
    let place = match gateway {
        Some(_) => "your gateway".to_owned(),
        None if status["linked"] == true => format!("connected to {}", text("belongs_to")),
        None => format!("not connected to {}", text("belongs_to")),
    };
    out.say(format!(
        "mehd {} is running on {}, {place}.",
        name(&text("release")),
        text("name")
    ));
    if let Some(addresses) = gateway {
        let addresses: Vec<_> = addresses.iter().filter_map(Value::as_str).collect();
        out.say(if addresses.is_empty() {
            "Not listening yet.".to_owned()
        } else {
            format!("Listening on {}.", addresses.join(", "))
        });
    }
    let running = status["running"].as_u64().unwrap_or_default();
    let running = usize::try_from(running).unwrap_or_default();
    out.say(if running == 0 {
        "No threads are running here.".to_owned()
    } else {
        format!("{} running here.", words::count(running, "thread"))
    });
    let info: WorkerInfo =
        serde_json::from_value(status["agents"].take()).map_err(|error| error.to_string())?;
    let is_automatic = is_automatic(reach::way()?).await;
    if let Some(update) = &info.update {
        let is_automatic = is_automatic.unwrap_or(!update.went_wrong());
        let what = updates::say(update, is_automatic, now_ms());
        out.say(format!("{what}. To install it now, run: meh update"));
    }
    for problem in info.all_problems() {
        out.say(format!("Problem: {problem}"));
    }
    status["update"] = json!(info.update);
    status["automatic_updates"] = json!(is_automatic);
    status["problems"] = info.all_problems().collect();
    if let Some(status) = status.as_object_mut() {
        status.remove("agents");
    }
    out.data(&status);
    let is_cut_off = status["gateway"].is_null() && status["linked"] != true;
    if is_cut_off {
        let why = format!(
            "not connected to {}",
            status["belongs_to"].as_str().unwrap_or("?")
        );
        return Err(Problem::unreachable(why).hint("meh doctor"));
    }
    Ok(())
}

async fn is_automatic(way: Option<Way>) -> Option<bool> {
    let reach = tokio::time::timeout(PATIENCE, way?.reach())
        .await
        .ok()?
        .ok()?;
    Some(!reach.index.state.no_updates)
}

fn waits_for(summary: &Summary, now: u64) -> String {
    match summary.mark() {
        Mark::Paused => threads::state(summary, now),
        _ => waits(summary, now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_thread_that_also_waits_says_its_paused() {
        let mut summary = json!({
            "seq": 1, "title": "t", "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
            "usage": meh_proto::event::Usage::default(),
            "waits": [{"id": meh_proto::id::WaitId::made_at(1), "for": {"what": "checks"}, "text": "checks", "until_ms": 9}],
        });
        let said = |summary: &serde_json::Value| {
            waits_for(&serde_json::from_value(summary.clone()).unwrap(), 0)
        };
        assert!(said(&summary).starts_with("checks, until "));
        summary["paused_until_ms"] = json!(9);
        assert_eq!(said(&summary), "out of usage");
    }

    #[test]
    fn an_update_is_only_mentioned_when_somebody_has_to_do_something() {
        let update = |by_ms, problem: Option<&str>| NewVersion {
            version: "0.4.3".into(),
            by_ms,
            problem: problem.map(str::to_owned),
            was_sent: false,
            sum: String::new(),
            ..NewVersion::default()
        };
        assert!(!needs_a_word(&update(Some(5), None), true));
        assert!(!needs_a_word(&update(None, None), true));
        assert!(needs_a_word(&update(None, None), false));
        assert!(needs_a_word(&update(None, Some("no network")), true));
    }
}
