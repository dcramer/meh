use super::{
    Core, Gateway, Result,
    base::secrets,
    chatgpt,
    save::Step,
    shared::settings,
    sign_in,
    store::{self, Gone},
    suspending::suspended,
};
use crate::secrets::{is_chatgpt, is_sign_in};
use meh_link::shared::State;
use meh_proto::{id::DeviceId, profile::Harness};
use std::collections::BTreeSet;

pub(super) fn fit(step: &mut Step) -> Result<()> {
    let gone = Gone::of(step.index(), step.settings());
    Ok(store::forget(step.tx(), &gone)?)
}

fn has_new_connectors(before: &State, now: &State) -> bool {
    let its = |state: &State, id| state.connectors.get(id).map(|it| it.server.clone());
    let mut all = now.connectors.keys();
    all.any(|id| its(before, id) != its(now, id))
}

pub(super) struct Went {
    are_new_settings: bool,
    has_new_connectors: bool,
    gone: Gone,
    had_agents: Vec<(DeviceId, Harness)>,
    were_suspended: BTreeSet<DeviceId>,
    forgotten: Vec<(String, secrets::Secret)>,
}

impl Went {
    pub(super) fn from(
        core: &Core,
        settings: Option<&settings::Changed>,
        forgotten: Vec<(String, secrets::Secret)>,
    ) -> Self {
        let before = core.settings.state();
        let next = settings.map_or(before, |changed| &changed.state);
        let gone = Gone::of(&core.index, next);
        Self {
            are_new_settings: settings.is_some(),
            has_new_connectors: has_new_connectors(before, next),
            had_agents: core.agents_of(&gone.profiles),
            gone,
            were_suspended: suspended(before),
            forgotten,
        }
    }

    pub(super) fn are_new_settings(&self) -> bool {
        self.are_new_settings
    }
}

impl Gateway {
    pub(super) fn shut_out_who_went(&self, core: &mut Core, went: &Went) {
        if !went.are_new_settings {
            return;
        }
        core.note_leftover(went.had_agents.clone());
        for profile in &went.gone.profiles {
            core.index.index_mut().quotas.remove(profile);
        }
        for device in &went.gone.devices {
            self.cut_off(core, *device);
        }
        for thread in &went.gone.threads {
            self.unlist(core, *thread);
        }
        self.follow_suspensions(core, &went.were_suspended);
    }

    pub(super) fn follow_whats_not_redone(&self, core: &mut Core, went: Went) {
        if went.are_new_settings {
            for worker in core.leftover.keys().copied().collect::<Vec<_>>() {
                self.remove_leftover(core, worker);
            }
            self.0.builds_changed.notify_one();
            self.0.agents_wanted.notify_one();
        }
        if went.has_new_connectors {
            self.look_for_added_icons(core);
        }
        core.keep_new_keys();
        core.forget_unused_keys();
        core.forget_unused_sign_outs();
        core.forget_removed_that_were_open();
        core.lend();
        for (name, kept) in went.forgotten {
            if is_chatgpt(&name)
                && let Some(session) = chatgpt::Session::read(kept.reveal())
            {
                self.revoke(session);
            }
            if is_sign_in(&name)
                && let Some(session) = sign_in::Session::read(kept.reveal())
            {
                let connector = core.connector_signed_in_as(&name);
                let left = core.leave_open(connector, &session);
                self.end_sign_in(session, left);
            }
        }
        self.show_sign_ins(core);
        self.show_icons(core);
    }
}
