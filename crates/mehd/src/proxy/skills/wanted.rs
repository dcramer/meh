use super::{LOOKS_WITHIN, TOOL};
use crate::{
    desk::Desk,
    mcp::{
        Refusal,
        skills::{GET, Served, are_served, isnt_there},
    },
    proxy::{At, Proxy},
};
use meh_link::{
    api::{ask::WantSkill, skills::SkillIs},
    shared::State,
};
use meh_proto::{id::ThreadId, skills::short};
use serde_json::json;
use tokio::time::timeout;

fn has_changed(name: &str) -> String {
    format!(
        "{name} changed, so it's off until the person has looked at it. They can turn it on in \
         Settings, under Connectors"
    )
}

fn nobody_knows(state: &State, name: &str) -> String {
    let short = short(name);
    let mut agreed = state.agreed_skills.values().flat_map(|its| its.values());
    match agreed.any(|its| its.name == short && !its.is_on()) {
        true => has_changed(name),
        false => format!(
            "no skill called {name} is on, and the gateway can't be asked about others right now"
        ),
    }
}

fn said(asked: &str, is: SkillIs) -> String {
    match is {
        SkillIs::On => format!("{asked} was just turned on. Get it again"),
        SkillIs::Off { name, was_asked } => {
            let person = match was_asked {
                true => "was asked before",
                false => "has been asked",
            };
            format!(
                "{name} isn't on. The person {person} to look at it. Tell them, and carry on \
                 without it if you can. Once it's on, get it again with {TOOL}"
            )
        }
        SkillIs::Changed { name } => has_changed(&name),
        SkillIs::CantBeUsed { name } => {
            format!("{name} can't be used, since its files can change at any time")
        }
        SkillIs::OneOf { names } => format!(
            "no skill called {asked} is on. If you mean one of these, ask for its whole name: {}",
            names.join(", ")
        ),
        SkillIs::WithoutItsSource { sources } => format!(
            "say which connector that address is from, such as {}:{asked}. These have skills: {}",
            sources[0],
            sources.join(", ")
        ),
        SkillIs::AskedTooOften { name } => format!(
            "{name} isn't on, and agents have asked for too many already. The person can turn it \
             on in Settings"
        ),
        SkillIs::OutOfReach { why } => format!("couldn't look for {asked}: {why}. Try again later"),
        SkillIs::SignedOut { connector } => format!(
            "{asked} can't be used until the person signs in to {connector} in Settings, under \
             Connectors. Tell them, and carry on without it if you can"
        ),
        SkillIs::NotThere | SkillIs::LookThere { .. } => {
            format!("there's no skill called {asked}")
        }
    }
}

impl Proxy {
    pub(super) async fn asks_for(&self, desk: &Desk, thread: ThreadId, skill: &str) -> String {
        let mut want = WantSkill {
            thread,
            skill: skill.to_owned(),
            was_found: false,
        };
        let mut is = desk.ask(want.clone()).await;
        if let Ok(SkillIs::LookThere {
            connector,
            leads,
            uri,
        }) = &is
        {
            let at = At {
                name: connector.clone(),
                leads: Some(leads.clone()),
            };
            is = match self.looks_up(desk, thread, &at, uri).await {
                Ok(true) => {
                    want.was_found = true;
                    desk.ask(want).await
                }
                Ok(false) => Ok(SkillIs::NotThere),
                Err(why) => Ok(SkillIs::OutOfReach { why: why.message }),
            };
        }
        match is {
            Ok(is) => said(skill, is),
            Err(_) => nobody_knows(&desk.state(), skill),
        }
    }

    async fn looks_up(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        uri: &str,
    ) -> Result<bool, Refusal> {
        let server = self.server(desk, thread, at).await?;
        if !server.reach.hello().is_some_and(are_served) {
            return Ok(false);
        }
        let asked = json!({"uri": uri});
        let asked = server.reach.request(desk, thread, at, GET, asked);
        let answer = timeout(LOOKS_WITHIN, asked).await;
        let answer = answer.map_err(|_| Refusal::took_too_long(String::new()))?;
        match server
            .heard(desk, answer)
            .and_then(|answer| Served::at(uri, answer))
        {
            Err(why) if isnt_there(&why) => return Ok(false),
            its => its?,
        };
        let learned = server.learn_with(desk, thread, Some(uri)).await?;
        Ok(learned.skills.iter().any(|its| its.uri == uri))
    }
}
