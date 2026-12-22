use super::{
    changed, fetching, fleet,
    handing::{Asking, Handed},
    joining::{build_part, builds_to_join},
    newest_agents, put_handed, remember,
    sets::{drops_what_comes, offer, take_part},
};
use crate::gateway::{
    Gateway, GatewayError, Keep, Result, View,
    shared::{
        access::Caller,
        api::{Routes, asks, tells},
    },
};
use meh_link::api::{
    AskedUpdate, NewestAgent, for_worker, order,
    updates::{
        AgentNotAsked, CheckAgent, CheckAgents, LookForRelease, UpdateAgent, UpdateAgents,
        UpdateDevices, UpdateItself, UseChannel,
    },
};
use meh_link::release::name;
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const STARTS_WITHIN: Duration = Duration::from_secs(2 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(use_channel)
        .on(offer)
        .on(take_part)
        .on(builds_to_join)
        .on(build_part)
        .on(update_devices)
        .on(update_itself)
        .on(look_for_release)
        .on(check_agent)
        .on(check_agents)
        .on(update_agent)
        .on(update_agents)
}

async fn use_channel(gateway: Gateway, caller: Caller, asked: UseChannel) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            step.beyond_doubt(&caller)?;
            let before = step.settings().channel;
            step.set(&asked)?;
            match step.settings().channel == before {
                true => Ok(()),
                false => drops_what_comes(step),
            }
        })
    })
}

enum Starts {
    ByItself(AskedUpdate),
    OnceSent(AskedUpdate, Asks),
    Not(AskedUpdate),
}

struct Asks {
    of: BTreeSet<DeviceId>,
    version: String,
    said: String,
}

impl Asks {
    fn each(
        &self,
        mut ask: impl FnMut(DeviceId, &dyn Fn(&mut Handed)) -> Result<()>,
    ) -> Result<()> {
        let asked = |handed: &mut Handed| handed.asked(&self.version);
        self.of.iter().try_for_each(|id| ask(*id, &asked))
    }
}

fn ask_for(view: &View, id: DeviceId) -> Starts {
    let index = view.index();
    let info = index.workers.get(&id);
    let name_of_it = index.state.device_name(id);
    let asking = match info.is_some_and(|info| info.online) {
        true => fleet(view).ask(id),
        false => Err(GatewayError::Offline(name_of_it.to_owned()).to_string()),
    };
    let mut answer = AskedUpdate::default();
    match asking {
        Err(problem) => {
            answer.problem = Some(problem);
            Starts::Not(answer)
        }
        Ok(Asking::Start) => {
            let known = info.and_then(|info| info.update.next.as_ref());
            answer.version = known.map(|new| new.version.clone()).unwrap_or_default();
            Starts::ByItself(answer)
        }
        Ok(Asking::Hand { version, after }) => {
            let asks = Asks {
                of: [id].into_iter().chain(after).collect(),
                said: format!("asked for meh {} on {name_of_it}", name(&version)),
                version: version.clone(),
            };
            (answer.version, answer.after) = (version, after);
            Starts::OnceSent(answer, asks)
        }
    }
}

async fn update_devices(
    gateway: Gateway,
    caller: Caller,
    UpdateDevices { devices }: UpdateDevices,
) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
    let devices = BTreeSet::from_iter(devices);
    let (mut answers, mut starts) = (BTreeMap::new(), vec![]);
    let own = gateway.with(|core| {
        let view = core.view();
        let own = view.own();
        let mut all_asks = vec![];
        for id in devices {
            let answer = match ask_for(&view, id) {
                Starts::Not(answer) => answer,
                Starts::ByItself(answer) => {
                    starts.push(id);
                    answer
                }
                Starts::OnceSent(answer, asks) => {
                    all_asks.push(asks);
                    answer
                }
            };
            answers.insert(id, answer);
        }
        let saved = core.act(&caller, Keep::ForSure, |step| {
            all_asks.iter().try_for_each(|asks| {
                step.log_anyway(asks.said.clone());
                asks.each(|id, asked| put_handed(step, id, asked))
            })
        });
        let mut view = core.view();
        match saved {
            Err(GatewayError::Store(error)) => {
                meh_telemetry::report!(error, "couldn't save that an update was asked for");
                for asks in &all_asks {
                    asks.each(|id, asked| {
                        remember(&mut view, id, asked);
                        Ok(())
                    })?;
                }
            }
            saved => saved?,
        }
        fetching::try_again(&mut view);
        changed(&mut view);
        Ok::<_, GatewayError>(own)
    })?;
    starts.sort_by_key(|id| *id == own);
    for id in starts {
        let command = for_worker::Update {}.into();
        let update = order::Worker { command }.into();
        let started = tells(&gateway, &caller, id, update, STARTS_WITHIN).await;
        let answer = answers.entry(id).or_default();
        match started {
            Err(error) => answer.problem = Some(error.to_string()),
            Ok(_) => answer.now = true,
        }
    }
    Ok(answers)
}

async fn update_itself(gateway: Gateway, caller: Caller, _: UpdateItself) -> Result<AskedUpdate> {
    let own = caller.device();
    let devices = vec![own];
    let mut asked = update_devices(gateway, caller, UpdateDevices { devices }).await?;
    Ok(asked.remove(&own).unwrap_or_default())
}

async fn look_for_release(
    gateway: Gateway,
    caller: Caller,
    _: LookForRelease,
) -> Result<Option<String>> {
    let own = gateway.with(|core| core.view().own());
    let look = for_worker::LookForUpdate {};
    asks(&gateway, &caller, own, look, LONGEST_LOOK).await
}

async fn check_agent(
    gateway: Gateway,
    _: Caller,
    CheckAgent { agent }: CheckAgent,
) -> Result<NewestAgent> {
    Ok(newest_agents::check(&gateway, agent).await)
}

async fn update_agent(
    gateway: Gateway,
    caller: Caller,
    UpdateAgent { agent }: UpdateAgent,
) -> Result<BTreeMap<DeviceId, String>> {
    Ok(newest_agents::update(&gateway, &caller, agent, None).await)
}

async fn update_agents(
    gateway: Gateway,
    caller: Caller,
    UpdateAgents { on }: UpdateAgents,
) -> Result<Vec<AgentNotAsked>> {
    let mut not_asked = vec![];
    for (agent, devices) in on {
        let its = newest_agents::update(&gateway, &caller, agent, Some(&devices)).await;
        not_asked.extend(
            its.into_iter()
                .map(|(device, why)| AgentNotAsked { agent, device, why }),
        );
    }
    Ok(not_asked)
}

async fn check_agents(
    gateway: Gateway,
    _: Caller,
    _: CheckAgents,
) -> Result<BTreeMap<String, NewestAgent>> {
    Ok(newest_agents::check_all(&gateway).await)
}
