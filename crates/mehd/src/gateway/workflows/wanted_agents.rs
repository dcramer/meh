#[cfg(test)]
mod tests;

use crate::gateway::{Result, Step, components::extensions};
use meh_link::shared::State;
use meh_proto::{extension::InstalledExtension, profile::Harness};

pub fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state, step.settings());
    let added = now.extensions.iter().filter(|(id, kept)| {
        let was_off = before.extensions_off.contains(*id);
        let is_someones = was_off || !extensions::comes_with_meh(id);
        kept.is_an_agent() && now.has_on(id) && !before.has_on(id) && is_someones
    });
    let mut wanted = now.agents_wanted.clone();
    wanted.extend(added.map(|(id, _)| id.clone()));
    wanted.retain(|id| {
        let went = before.has_on(id) && !now.has_on(id);
        !went && !lost_its_last_profile(before, now, id)
    });
    if wanted == now.agents_wanted {
        return Ok(());
    }
    step.edit(|state| {
        state.agents_wanted = wanted;
        Ok(())
    })
}

fn lost_its_last_profile(before: &State, now: &State, id: &str) -> bool {
    let agent = |state: &State| {
        state
            .extensions
            .get(id)
            .and_then(|kept: &InstalledExtension| kept.agent(id))
    };
    let Some(agent) = agent(before) else {
        return false;
    };
    has_a_profile(before, agent) && !has_a_profile(now, agent)
}

fn has_a_profile(state: &State, agent: Harness) -> bool {
    let mut profiles = state.profiles.values();
    profiles.any(|its| its.harness == agent)
}
