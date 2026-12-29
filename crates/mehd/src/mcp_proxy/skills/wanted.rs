use super::{LOOKS_WITHIN, TOOL};
use crate::{
    local_device::LocalDevice,
    mcp_proxy::{McpProxy, ServerTarget},
};
use meh_daemon_common::mcp::{
    Refusal,
    skills::{GET, Served, are_served, isnt_there},
};
use meh_link::api::{skills::SkillIs, worker_rpc::WantSkill};
use meh_proto::id::ThreadId;
use serde_json::json;
use tokio::time::timeout;

fn said(asked: &str, is: SkillIs) -> String {
    match is {
        SkillIs::On => format!("{asked} was just turned on. Get it again"),
        SkillIs::Coming {
            name,
            because: Some(why),
        } => format!(
            "{name} is on, but the gateway can't get its files now, since {why}. Tell the person, \
             and carry on without it if you can"
        ),
        SkillIs::Coming { name, .. } => format!(
            "{name} is on, but the gateway doesn't have its files yet. Carry on without it if you \
             can, and get it again in a few minutes. If it still isn't there then, tell the person"
        ),
        SkillIs::Off { name, was_asked } => {
            let person = match was_asked {
                true => "was asked before",
                false => "has been asked",
            };
            format!(
                "{name} isn't on. The person {person} to look at it. Tell them, and carry on \
                 without it if you can. Once it's on, get it again with {TOOL}. If they asked \
                 for it themselves, settings_read about skills says how they can turn it on right \
                 in this thread"
            )
        }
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

impl McpProxy {
    pub(super) async fn asks_for(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        skill: &str,
    ) -> String {
        let mut want = WantSkill {
            thread,
            skill: skill.to_owned(),
            was_found: false,
        };
        let mut is = local_device.ask(want.clone()).await;
        if let Ok(SkillIs::LookThere {
            connector,
            leads,
            uri,
        }) = &is
        {
            let target = ServerTarget {
                name: connector.clone(),
                route_key: Some(leads.clone()),
            };
            is = match self.looks_up(local_device, thread, &target, uri).await {
                Ok(true) => {
                    want.was_found = true;
                    local_device.ask(want).await
                }
                Ok(false) => Ok(SkillIs::NotThere),
                Err(why) => Ok(SkillIs::OutOfReach { why: why.message }),
            };
        }
        match is {
            Ok(is) => said(skill, is),
            Err(_) => format!(
                "no skill called {skill} is on, and the gateway can't be asked about others right \
                 now"
            ),
        }
    }

    async fn looks_up(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        target: &ServerTarget,
        uri: &str,
    ) -> Result<bool, Refusal> {
        let server = self.connect_server(local_device, thread, target).await?;
        if !server.connection.hello().is_some_and(are_served) {
            return Ok(false);
        }
        let asked = json!({"uri": uri});
        let asked = server
            .connection
            .request(local_device, thread, target, GET, asked);
        let answer = timeout(LOOKS_WITHIN, asked).await;
        let answer = answer.map_err(|_| Refusal::took_too_long(String::new()))?;
        match server
            .record_response(local_device, answer)
            .and_then(|answer| Served::at(uri, answer))
        {
            Err(why) if isnt_there(&why) => return Ok(false),
            its => its?,
        };
        let learned = server
            .discover_with_skill_uri(local_device, thread, Some(uri))
            .await?;
        Ok(learned.skills.iter().any(|its| its.uri == uri))
    }
}
