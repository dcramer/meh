use super::{
    out::Out,
    reach::{self, Reach},
    service::owner,
    updates,
};
use crate::{
    config::{self, Config, Role},
    desk::Refused,
    home::Home,
    now_ms,
    problem::{Exit, Problem, Result},
    words,
};
use meh_link::{
    api::{
        Index, WorkerInfo,
        devices::DeviceState,
        updates::{Failing, Updating},
    },
    release::{Channel, VERSION, name},
};
use meh_proto::id::DeviceId;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(4);

pub async fn show(out: Out) -> Result<()> {
    if what_its_set_up_as(&config::home())?.is_some() {
        return status(out).await;
    }
    out.say(format!(
        "meh {}. This device isn't set up yet.\n",
        name(VERSION)
    ));
    out.say("  Make it your gateway       meh setup gateway");
    out.say("  Or join the one you have   meh setup join <address>\n");
    out.say("Everything else: meh --help");
    out.data(&json!({"version": VERSION, "set_up": false}));
    Ok(())
}

pub async fn status(out: Out) -> Result<()> {
    let home = config::home();
    let config = what_its_set_up_as(&home)?.ok_or_else(reach::not_set_up)?;
    let (mut data, info, ended) = match owner(&home, "status", Value::Null).await {
        Ok(mut status) => {
            say_what_runs(&status, out);
            let info = serde_json::from_value(status["agents"].take());
            let info: WorkerInfo = info.map_err(|error| error.to_string())?;
            let ended = is_connected(&status, &config);
            (status, info, ended)
        }
        Err(problem) => {
            out.say(format!("meh {} on {}.", name(VERSION), who_it_is(&config)));
            let known = json!({
                "name": config.name, "device": config.device, "release": null,
                "belongs_to": config.belongs_to(),
            });
            let ended = Err(what_that_means(problem, &home, &config));
            (known, WorkerInfo::default(), ended)
        }
    };
    let reach = ask_the_gateway(ended.is_ok(), out).await;
    let is_automatic = reach.as_ref().map(|reach| !reach.index.state.no_updates);
    say_what_it_needs(&info, is_automatic, out);
    let channel = reach.as_ref().and_then(|reach| reach.index.state.channel);
    if let Some(channel) = channel.filter(|it| *it != Channel::Production) {
        out.say(format!("Your devices are on {}.", channel.name()));
    }
    let others = reach.filter(Reach::knows_every_device);
    if let Some(why) = others
        .as_ref()
        .and_then(|reach| why_not(&reach.index, config.device))
    {
        out.say(cant_update(&config.name, &why));
    }
    let others = others.map(|reach| wrong_elsewhere(&reach, config.device, now_ms()));
    if let Some(others) = others.as_ref().filter(|others| !others.is_empty()) {
        let lines: Vec<_> = others.iter().map(Wrong::line).collect();
        out.say(format!("\n{}", lines.join("\n")));
    }
    data["set_up"] = json!(true);
    data["update"] = json!(info.update.next);
    data["automatic_updates"] = json!(is_automatic);
    data["channel"] = json!(channel);
    data["problems"] = info.all_problems().collect();
    data["others"] = json!(others);
    if let Some(data) = data.as_object_mut() {
        data.remove("agents");
    }
    out.data(&data);
    ended
}

fn what_its_set_up_as(home: &Home) -> Result<Option<Config>> {
    let reading_would_create_it = !home.0.join("meh.json").exists();
    if reading_would_create_it {
        return Ok(None);
    }
    let config = Config::load(home).map_err(|error| {
        Problem::from(format!("can't read meh's settings: {error}")).hint("meh doctor")
    })?;
    Ok(config.belongs_to().is_some().then_some(config))
}

fn who_it_is(config: &Config) -> String {
    let own = &config.name;
    match &config.role {
        Role::Worker { paired, .. } => format!("{own}, which belongs to {}", paired.gateway_name),
        _ => format!("{own}, your gateway"),
    }
}

fn say_what_runs(status: &Value, out: Out) {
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
}

fn is_connected(status: &Value, config: &Config) -> Result<()> {
    let is_cut_off = status["gateway"].is_null() && status["linked"] != true;
    if !is_cut_off {
        return Ok(());
    }
    let gateway = config.belongs_to().unwrap_or("its gateway");
    let refused: Option<Refused> =
        serde_json::from_value(status["refused"].clone()).unwrap_or_default();
    if let Some(refused) = refused {
        let said = Problem::refused(format!("{gateway} says {}", refused.message));
        return Err(match refused.way_back() {
            Some(back) => said.hint(back),
            None => said,
        });
    }
    Err(Problem::unreachable(format!("not connected to {gateway}"))
        .detail("Check that it's on, and on the same network or tailnet as this device.")
        .hint("meh doctor"))
}

fn what_that_means(problem: Problem, home: &Home, config: &Config) -> Problem {
    let isnt_running = problem.exit == Exit::Unreachable;
    if !isnt_running {
        return problem;
    }
    let why = home.last_failure().map(|why| format!("Last time: {why}"));
    let until_then = match &config.role {
        Role::Worker { .. } => "Until it runs, threads here stand still.",
        _ => "Until it runs, your apps and other devices can't connect.",
    };
    let details = why.into_iter().chain([until_then.to_owned()]);
    problem.details(details)
}

async fn ask_the_gateway(is_connected: bool, out: Out) -> Option<Reach> {
    let way = reach::way().ok()??;
    let knows_the_rest = !way.only_runs_threads;
    let would_ask_itself = way.gateway_is_here;
    if !is_connected && (would_ask_itself || !knows_the_rest) {
        return None;
    }
    let late = |_| Err(Problem::unreachable("it doesn't answer"));
    let asked = tokio::time::timeout(PATIENCE, way.reach()).await;
    match asked.unwrap_or_else(late) {
        Ok(reach) => Some(reach),
        Err(why) => {
            if is_connected && knows_the_rest {
                out.say(format!(
                    "Couldn't ask your gateway about your other devices: {}",
                    why.text
                ));
            }
            None
        }
    }
}

fn say_what_it_needs(info: &WorkerInfo, is_automatic: Option<bool>, out: Out) {
    if let Some(update) = &info.update.next {
        let is_automatic = is_automatic.unwrap_or(!update.went_wrong());
        let is = Updating::by_itself(update, is_automatic);
        if let Some(what) = updates::say(&is, |id| id.to_string(), now_ms()) {
            out.say(format!("{what}. To install it now, run: meh update"));
        }
    }
    for problem in info.all_problems() {
        out.say(format!("Problem: {problem}"));
    }
}

#[derive(Debug, PartialEq, Serialize)]
struct Wrong {
    device: DeviceId,
    name: String,
    problem: String,
    hint: Option<String>,
}

impl Wrong {
    fn line(&self) -> String {
        let hint = self.hint.as_ref();
        let hint = hint.map_or_else(String::new, |hint| format!("  {hint}"));
        format!("{}{hint}", self.problem)
    }
}

fn cant_update(name: &str, why: &str) -> String {
    format!("{name} can't update. {why}.")
}

fn why_not(index: &Index, id: DeviceId) -> Option<String> {
    let needs_someone = needs_a_word(&index.update_of(id)?.is);
    updates::why_not(index, id).filter(|_| needs_someone)
}

fn wrong_elsewhere(reach: &Reach, own: DeviceId, now: u64) -> Vec<Wrong> {
    let devices = &reach.index.state.devices;
    let is_let_in = |id| devices.get(id).is_none_or(|it| it.suspended.is_none());
    let others = reach.index.workers.iter();
    let others = others.filter(|(id, _)| **id != own && is_let_in(id));
    others
        .flat_map(|(&id, _)| {
            let update = reach.index.update_of(id).map(|update| update.is);
            let update = update.filter(needs_a_word);
            let update = update.and_then(|is| updates::say(&is, |id| reach.device_name(id), now));
            wrong_with(
                id,
                &reach.device_name(id),
                &reach.index.device(id),
                update,
                why_not(&reach.index, id),
                now,
            )
        })
        .collect()
}

fn wrong_with(
    device: DeviceId,
    name: &str,
    its: &DeviceState,
    update: Option<String>,
    why_not: Option<String>,
    now: u64,
) -> Vec<Wrong> {
    let typed = shlex::try_quote(name).map_or_else(|_| device.to_string(), Into::into);
    let wrong = |problem, hint| Wrong {
        device,
        name: name.to_owned(),
        problem,
        hint,
    };
    if !its.is_there() {
        let since = words::offline(name, None, its.seen_ms, now);
        return vec![wrong(since, Some(format!("meh doctor {typed}")))];
    }
    let problems = its.problems.iter();
    let problems = problems.map(|problem| wrong(format!("{name}: {problem}"), None));
    let update = update.map(|what| {
        wrong(
            format!("{name}: {what}."),
            Some(format!("meh update {typed}")),
        )
    });
    let why_not = why_not.map(|why| wrong(cant_update(name, &why), None));
    problems.chain(update).chain(why_not).collect()
}

fn needs_a_word(is: &Updating) -> bool {
    match is {
        Updating::Ready { .. } => true,
        Updating::Failed { how, .. } => *how != Failing::NotSent,
        Updating::Blocked { by } => by.needs_you(),
        Updating::Installs { .. }
        | Updating::Arriving { .. }
        | Updating::Waits { .. }
        | Updating::Sending { .. }
        | Updating::Restarting { .. }
        | Updating::Proving
        | Updating::Unknown => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{
        devices::DeviceIs,
        updates::{Blocked, UpdateState},
    };

    #[test]
    fn an_update_is_only_mentioned_when_somebody_has_to_do_something() {
        let version = || "0.4.3".to_owned();
        let failed = |how| Updating::Failed {
            version: version(),
            how,
            why: "no network".into(),
            again: None,
            at_ms: None,
        };
        let ready = Updating::Ready {
            version: version(),
            is_same_number: false,
        };
        assert!(needs_a_word(&ready));
        assert!(!needs_a_word(&Updating::Installs { version: version() }));
        assert!(needs_a_word(&failed(Failing::NotInstalled)));
        assert!(!needs_a_word(&failed(Failing::NotSent)), "it's tried again");
        let blocked = |by| Updating::Blocked { by };
        assert!(needs_a_word(&blocked(Blocked::NothingForIt)));
        assert!(!needs_a_word(&blocked(Blocked::WaitsForTheNext)));
    }

    #[test]
    fn whats_wrong_elsewhere_says_what_to_type_about_it() {
        let lines = |name: &str, its: &DeviceState, update: Option<&str>| {
            let update = update.map(str::to_owned);
            let wrong = wrong_with(DeviceId::made_at(1), name, its, update, None, 0);
            wrong.iter().map(Wrong::line).collect::<Vec<_>>()
        };
        let away = DeviceState {
            is: DeviceIs::Offline,
            ..DeviceState::default()
        };
        assert_eq!(
            lines("Ubuntu on desk", &away, None),
            ["Ubuntu on desk is offline.  meh doctor 'Ubuntu on desk'"]
        );
        let mut there = DeviceState {
            is: DeviceIs::Online,
            problems: vec!["git isn't installed".into()],
            ..DeviceState::default()
        };
        assert_eq!(
            lines("gpu-01", &there, None),
            ["gpu-01: git isn't installed"]
        );
        there.problems.clear();
        assert!(lines("gpu-01", &there, None).is_empty());
        there.is = DeviceIs::Restarting;
        assert!(lines("gpu-01", &there, None).is_empty(), "it's back soon");
        there.is = DeviceIs::Online;
        let is_out = "0.4.3 is out, waiting for your go-ahead";
        assert_eq!(
            lines("gpu-01", &there, Some(is_out)),
            ["gpu-01: 0.4.3 is out, waiting for your go-ahead.  meh update gpu-01"]
        );
        let blocked = |by| {
            let id = DeviceId::made_at(1);
            let state = UpdateState {
                is: Updating::Blocked { by },
                ..UpdateState::default()
            };
            let index = Index {
                updates: Some([(id, state)].into()),
                ..Index::default()
            };
            let wrong = wrong_with(id, "gpu-01", &there, None, why_not(&index, id), 0);
            wrong.iter().map(Wrong::line).collect::<Vec<_>>()
        };
        let line = "gpu-01 can't update. meh can't replace its own file there. Update it by hand.";
        assert_eq!(blocked(Blocked::CantReplaceItself), [line]);
        assert!(blocked(Blocked::WaitsForTheNext).is_empty());
    }
}
