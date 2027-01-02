use super::{Actor, idle::AgentGone};
use crate::{
    habitat::HabitatLocation,
    store::{
        Change,
        inbox::{Body, Id, ItemChange, NewItem},
    },
};
use meh_proto::{
    event::{EventKind, ModelChoice},
    id::ProfileId,
};

const HANDOFF_NOTE: &str = "The old agent left this note in its own words:\n";

impl Actor {
    #[doc = "The caller must have checked the profile allows this account."]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the gateway will call the handoff")
    )]
    pub(super) async fn hand_off(
        &mut self,
        account: ProfileId,
        choice: ModelChoice,
        note: Option<String>,
    ) -> Result<(), String> {
        self.refuse_hand_off(account)?;
        let from = self.summary.profile;
        let from_choice = self.summary.choice.clone();
        self.session_probe = None;
        let gone = self.close_agent_for_handoff().await;
        let cleared_background = self.clear_ended_background();
        if let AgentGone::NotCertain(why) = gone {
            return Err(why);
        }
        cleared_background?;
        let note = note
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        let mut local = self.next_local();
        let mut change = if !local.accounting.is_empty() || self.summary.pace.turn.is_some() {
            self.ends_with(&mut local, None)
        } else {
            Change::default()
        };
        for handover in std::mem::take(&mut local.just_heard) {
            change.items.push(ItemChange::ComeBack {
                handover,
                is_doubtful: true,
            });
        }
        if let Some(text) = &note {
            change.items.push(ItemChange::Put {
                item: NewItem {
                    id: Id::OfItsLine("handoff-note"),
                    body: Body::Note {
                        text: format!("{HANDOFF_NOTE}{text}"),
                        answers: vec![],
                    },
                    starts: true,
                },
                shown_by: None,
            });
        }
        if note.is_some() {
            local.hold = Default::default();
        }
        local.leave_session();
        local.withdraws = None;
        local.began_with = None;
        local.tries.clear();
        local.cut_offs.clear();
        local.has_no_plans = true;
        local.must_forget_secrets = true;
        change.events.push(EventKind::HandedOff {
            from,
            from_choice,
            account,
            choice,
        });
        change.local = Some(local);
        let saved = self.commit(change);
        saved.map_err(|error| format!("couldn't save the handoff: {error}"))?;
        if self.try_forget_secrets() {
            let mut local = self.local.clone();
            local.must_forget_secrets = false;
            self.happened(Change {
                local: Some(local),
                ..Change::default()
            });
        }
        self.look_soon(false);
        Ok(())
    }

    fn refuse_hand_off(&self, account: ProfileId) -> Result<(), String> {
        if self.summary.archived.is_some() {
            return Err("the thread is archived".to_owned());
        }
        if self.summary.is_sandboxed || matches!(self.local.lives_in, HabitatLocation::Sandbox(_)) {
            return Err("a sandboxed thread can't be handed off".to_owned());
        }
        if self.summary.as_stored().running {
            return Err("the agent is working".to_owned());
        }
        if self.process.is_starting() {
            return Err("the agent is starting".to_owned());
        }
        if self.process.is_leaving() || self.local.hold.is_stopping() {
            return Err("the agent is still leaving".to_owned());
        }
        if !self.handed.is_empty() || self.local.interrupt.is_some() {
            return Err("something is on its way to the old agent".to_owned());
        }
        if self.is_behind() || self.reconciling() || self.has_to_save_first || self.out_of_room {
            return Err("the thread is still catching up".to_owned());
        }
        if let Some(runner) = self.process.runner_id()
            && self.shared.runtime.is_runner_old(runner)
        {
            return Err("the runner is too old to prove the old agent is gone".to_owned());
        }
        if self.shared.agent_is_off(account) {
            return Err("that account is off".to_owned());
        }
        if !self.shared.catalog.is_ready(account) {
            return Err("that account isn't signed in on this device".to_owned());
        }
        Ok(())
    }

    fn clear_ended_background(&mut self) -> Result<(), String> {
        let change = self.clear_background_work(None);
        if change.is_empty() {
            return Ok(());
        }
        self.commit(change)
            .map_err(|error| format!("couldn't clear what was running: {error}"))
    }
}
