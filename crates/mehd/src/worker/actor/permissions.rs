use super::Actor;
use crate::{
    store::{
        Change, Local, Renewal, SavedOutcome,
        inbox::{self, Body, Id, ItemChange, NewItem},
    },
    worker::{AskedPermission, Result},
};
use meh_daemon_common::thread_validation::ThreadValidationError;
use meh_link::api::permissions::PermissionOutcome;
use meh_proto::{
    event::{EventKind, NotePermission},
    id::PermissionId,
};
use meh_thread::StaleReason;

pub(super) const TOOLS_COME_LATER: &str = "You don't have it yet. You get it when meh starts you \
     again, which it does after this turn, once nothing of yours runs in the background or is \
     planned for later. Then you hear from meh, so end your turn if you need it.";
const TOOLS_ARE_THERE: &str = "meh started you again since you heard that something was added. You \
     have it now, if it works on this device. Carry on with what you needed it for.";

impl SavedOutcome {
    pub fn new(permission: PermissionId, outcome: PermissionOutcome) -> Self {
        let PermissionOutcome {
            end,
            note,
            for_the_agent,
            renews_agent,
        } = outcome;
        Self {
            permission,
            end,
            note,
            for_the_agent,
            renews_agent,
        }
    }
}

fn permission_note(id: PermissionId, outcome: Option<&SavedOutcome>, text: &str) -> EventKind {
    EventKind::Note {
        text: text.to_owned(),
        waits_for_you: false,
        permission: Some(NotePermission {
            id,
            end: outcome.map(|outcome| outcome.end),
        }),
    }
}

impl Actor {
    pub(super) fn renews_its_tools(&mut self) {
        let mut local = self.next_local();
        local.renewal.is_due = !self.process.is_gone();
        self.keep(local);
    }

    pub(super) fn asked_permission(&mut self, asked: AskedPermission) -> Result<()> {
        let AskedPermission {
            permission,
            note,
            outcome,
            tool_call,
        } = asked;
        if self.summary.archived.is_some() {
            return Err(ThreadValidationError::TooLate(StaleReason::Archived).into());
        }
        let mut local = self.next_local();
        let mut change = Change {
            tool_calls: tool_call.into_iter().collect(),
            ..Change::default()
        };
        match permission {
            Some(id) if self.has_outcome(id)? => {}
            Some(id) => {
                if let Some(outcome) = outcome {
                    self.take_outcome(&mut change, &mut local, SavedOutcome::new(id, outcome));
                } else if self.summary.permission.is_none_or(|open| open < id) {
                    change.events.push(permission_note(id, None, &note));
                }
            }
            None => {
                if !note.is_empty() {
                    change.events.push(EventKind::note(note));
                }
                local.renewal.is_due |= outcome.is_some_and(|outcome| outcome.renews_agent);
            }
        }
        change.local = Some(local);
        self.commit(change)
    }

    pub(super) fn save_outcome(&mut self, outcome: SavedOutcome) -> Result<()> {
        let mut local = self.next_local();
        if self.has_outcome(outcome.permission)? {
            return Ok(());
        }
        let mut change = Change::default();
        self.take_outcome(&mut change, &mut local, outcome);
        change.local = Some(local);
        self.commit(change)
    }

    pub(super) fn finish_outcome(
        &mut self,
        permission: PermissionId,
        not_ready: &[String],
    ) -> Result<()> {
        let (thread, store) = (self.thread, &self.shared.store);
        let pending = store.with(|store| store.pending_outcome(thread, permission))?;
        let Some(mut outcome) = pending else {
            return Ok(());
        };
        let mut local = self.next_local();
        if !not_ready.is_empty() {
            let why = not_ready.join("\n");
            outcome.for_the_agent.push_str(&format!(
                "\n\nThe change was made, but this doesn't work on this device yet:\n{why}"
            ));
        }
        let mut change = Change::default();
        self.tell_outcome(&mut change, &mut local, outcome);
        change.local = Some(local);
        self.commit(change)
    }

    pub(super) fn tell_of_new_tools(&mut self) -> Result<()> {
        let mut local = self.next_local();
        let summary = &self.summary;
        let may_go_on = local.hold.why().is_none()
            && summary.pause().is_none()
            && summary.sign_in.is_none()
            && summary.archived.is_none();
        if !may_go_on
            || !self.process.is_gone()
            || self.reconciling()
            || self.needs_session_probe()
            || !self.waits_for_new_tools()?
        {
            return Ok(());
        }
        local.renewal = Renewal::default();
        let item = NewItem {
            id: Id::NextOf(inbox::RENEWED.to_owned()),
            body: Body::Note {
                text: TOOLS_ARE_THERE.to_owned(),
                answers: vec![],
            },
            starts: true,
        };
        self.commit(Change {
            items: vec![ItemChange::Put {
                item,
                shown_by: None,
            }],
            local: Some(local),
            ..Change::default()
        })
    }

    pub(super) fn waits_for_new_tools(&self) -> Result<bool> {
        let announced_by = &self.local.renewal.announced_by;
        if announced_by.is_empty() {
            return Ok(false);
        }
        let store = &self.shared.store;
        Ok(store.with(|store| store.has_heard_any(self.thread, announced_by))?)
    }

    fn has_outcome(&self, permission: PermissionId) -> Result<bool> {
        let (thread, item) = (self.thread, inbox::permission(permission));
        let store = &self.shared.store;
        Ok(store.with(|store| store.has_item(thread, &item))?)
    }

    fn take_outcome(&self, change: &mut Change, local: &mut Local, outcome: SavedOutcome) {
        if outcome.renews_agent {
            change.items.push(ItemChange::KeepOutcome(outcome));
        } else {
            self.tell_outcome(change, local, outcome);
        }
    }

    fn tell_outcome(&self, change: &mut Change, local: &mut Local, outcome: SavedOutcome) {
        let id = inbox::permission(outcome.permission);
        if outcome.renews_agent && !self.process.is_gone() {
            local.renewal.is_due = true;
            local.renewal.announced_by.push(id.clone());
        }
        let shown_by = Some(change.events.len());
        let note = permission_note(outcome.permission, Some(&outcome), &outcome.note);
        change.events.push(note);
        change.items.push(ItemChange::Put {
            item: NewItem {
                id: Id::Is(id),
                body: Body::Note {
                    text: outcome.for_the_agent,
                    answers: vec![],
                },
                starts: true,
            },
            shown_by,
        });
    }
}
