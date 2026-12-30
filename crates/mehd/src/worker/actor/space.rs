use super::Actor;
use crate::{
    habitat::HabitatLocation,
    store::{Change, Local},
};
use meh_proto::event::EventKind;

const INSTRUCTIONS_CHANGED: &str = "What the person set for this Space changed: its name, brief or \
linked projects. meh updated `AGENTS.md` in this folder, so read it again before you go on.";
const OVERRIDDEN: &str = "This space's folder has an AGENTS.override.md, so an agent may read that \
instead of the brief. Delete or rename it if that isn't what you want.";

impl Actor {
    pub(super) async fn prepare_space(&mut self) -> std::result::Result<(), String> {
        let Some(prepare) = self.shared.space_preparer.get().cloned() else {
            return Ok(());
        };
        if self.local.lives_in != HabitatLocation::Space {
            return Ok(());
        }
        let target = self
            .shared
            .store
            .with(|store| store.target(self.thread))
            .map_err(|error| error.to_string())?;
        let Some(space) = target.space() else {
            return Ok(());
        };
        let prepared = meh_telemetry::blocking(move || prepare(space)).await;
        let prepared = prepared.map_err(|error| error.to_string())??;
        self.prepared_space = Some(prepared);
        if self.local.told_of_space.are_overridden != prepared.are_overridden {
            let mut local = self.next_local();
            local.told_of_space.are_overridden = prepared.are_overridden;
            let warning = prepared.are_overridden.then(|| EventKind::Note {
                text: OVERRIDDEN.to_owned(),
                waits_for_you: false,
                permission: None,
            });
            self.happened(Change {
                events: warning.into_iter().collect(),
                local: Some(local),
                ..Change::default()
            });
        }
        Ok(())
    }

    pub(super) fn tell_of_space(&self, local: &mut Local, is_new: bool) -> Option<&'static str> {
        let prepared = self.prepared_space?;
        let had_rev = std::mem::replace(&mut local.told_of_space.inputs_rev, prepared.inputs_rev);
        let changed = !is_new && had_rev != prepared.inputs_rev;
        changed.then_some(INSTRUCTIONS_CHANGED)
    }
}
