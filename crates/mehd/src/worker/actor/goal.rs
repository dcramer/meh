use super::{Actor, delivery::DeliveryBatch};
use crate::{
    adapter::new_uuid,
    store::{
        Change, Local, SavedToolCall,
        inbox::{Body, GOAL, GOAL_TURN, Id, Item, ItemChange, NewItem},
    },
    worker::{Result, WorkerError},
};
use meh_daemon_common::thread_validation::{ThreadValidationError, validate_goal};
use meh_link::api::ThreadCommand;
use meh_proto::{
    event::{EventKind, TurnEnd},
    goal::{self, Goal, GoalAction, GoalEnd, Stuck, StuckBy},
    id::MessageId,
};
use meh_thread::{goes_on_for_its_goal, is_after_its_goal};

const HOW_IT_ENDS: &str = "It's met once everything it asks for is true now, not a smaller version \
of it. Match each part to evidence: a test result, a command's output or the file itself. Reuse a \
check if nothing it covers has changed since, and don't check what the goal doesn't ask for. Then call \
goal_update with status met and that evidence. If only the person can get you further, call it with \
status blocked and what you need. Until then, meh starts another turn whenever yours ends, unless \
your subthreads are still running or you used wait.";

fn goes_on(goal: &Goal) -> String {
    format!(
        "The person gave you a goal, and it's still open. Its name is {}:\n\n{}\n\nGo on with it. \
         Look at how things are now, not at what you said before. {HOW_IT_ENDS}",
        goal.name(),
        goal.text
    )
}

fn is_set(goal: &Goal) -> String {
    let what = match goal.edits {
        0 => "The person made this message your goal.".to_owned(),
        _ => format!(
            "The person made this message your goal, and changed it since. It's now:\n\n{}\n\n",
            goal.text
        ),
    };
    let name = goal.name();
    format!("{what} Its name is {name}. {HOW_IT_ENDS}")
}

fn is_edited(goal: &Goal) -> String {
    format!(
        "The person changed your goal. Its name is now {}:\n\n{}\n\nThis replaces what it was. Keep \
         only the work that still helps. {HOW_IT_ENDS}",
        goal.name(),
        goal.text
    )
}

fn is_resumed(goal: &Goal) -> String {
    format!(
        "The person wants you to go on with your goal.\n\n{}",
        goes_on(goal)
    )
}

fn is_paused(goal: &Goal) -> String {
    format!(
        "The person paused your goal {}, so meh starts no more turns for it. Don't go on toward it \
         until they resume it, also when they write about something else. If you're in the middle of \
         something for it, leave that in order. The goal is:\n\n{}",
        goal.name(),
        goal.text
    )
}

fn is_cleared(goal: &Goal) -> String {
    format!(
        "The person cleared the goal {}, so meh starts no more turns for it. Don't go on toward it. \
         If you're in the middle of something for it, leave that in order. It was:\n\n{}",
        goal.name(),
        goal.text
    )
}

fn sets(item: &Item) -> Option<Goal> {
    let Body::Message {
        message,
        content,
        from_a_person: true,
        ..
    } = &item.body
    else {
        return None;
    };
    let text = goal::set_by(content)?;
    Some(Goal::new(*message, text.to_owned(), 0))
}

impl Item {
    fn for_the_goal(goal: &Goal) -> Self {
        Self {
            id: format!("{GOAL_TURN}:{}", new_uuid()),
            place: u64::MAX,
            body: Body::Goal {
                text: goes_on(goal),
            },
            starts: true,
            is_doubtful: false,
            event: None,
        }
    }

    pub(super) fn is_for_the_goal(&self) -> bool {
        self.id.starts_with(GOAL_TURN)
    }
}

impl DeliveryBatch {
    pub(super) fn is_for_the_goal(&self) -> bool {
        self.primary().iter().any(Item::is_for_the_goal)
    }

    pub(super) fn puts_the_goal_in(&self) -> impl Iterator<Item = ItemChange> {
        let its = self.primary().iter().filter(|item| item.is_for_the_goal());
        its.map(|item| ItemChange::Put {
            item: NewItem {
                id: Id::Is(item.id.clone()),
                body: item.body.clone(),
                starts: true,
            },
            shown_by: None,
        })
    }
}

impl Actor {
    pub(super) fn goes_on_for_its_goal(&self, local: &Local, waiting: &[Item]) -> bool {
        if self.summary.goal.is_none() {
            return false;
        }
        let waiting = self.to_thread_items(waiting);
        let goes_on = |store: &mut crate::store::Store| {
            store.goes_on_for_its_goal(self.thread, &self.summary, local, &waiting)
        };
        let known = self.shared.store.with(goes_on);
        known.unwrap_or_else(|error| {
            self.report(&error);
            false
        })
    }

    pub(super) fn starts_for_its_goal(&self) -> Option<Item> {
        self.summary.goal.as_ref().map(Item::for_the_goal)
    }

    fn goal_of(&self, item: &Item) -> Option<Goal> {
        let goal = sets(item)?;
        if self.summary.has_the_goal(goal.id) {
            return self.summary.goal.clone();
        }
        let store = &self.shared.store;
        let had_it = store.with(|store| store.had_the_goal(self.thread, goal.id));
        let had_it = had_it.unwrap_or_else(|error| {
            self.report(&error);
            false
        });
        (!had_it).then_some(goal)
    }

    pub(super) fn sets_or_resumes_goals(&self, heard: &[Item]) -> Vec<EventKind> {
        let new = heard.iter().filter_map(|item| self.goal_of(item));
        let new = new.filter(|goal| !self.summary.has_the_goal(goal.id));
        let set = new.map(|Goal { id, text, .. }| EventKind::GoalSet { id, text });
        let set: Vec<_> = set.collect();
        let is_from_a_person = |item: &Item| item.what(&[]).is_from_a_person();
        let stuck = self.summary.goal.as_ref();
        let stuck = stuck.filter(|_| self.summary.stuck().is_some());
        let resumed = stuck.filter(|_| set.is_empty() && heard.iter().any(is_from_a_person));
        let resumed = resumed.map(|goal| EventKind::GoalResumed { id: goal.id });
        set.into_iter().chain(resumed).collect()
    }

    pub(super) fn says_its_a_goal(&self, batch: &DeliveryBatch) -> Option<String> {
        let mut goals = batch.primary().iter().filter_map(|item| self.goal_of(item));
        goals.next_back().as_ref().map(is_set)
    }

    pub(super) fn its_open_goal(&self, batch: &DeliveryBatch) -> Option<String> {
        let goal = self.summary.goal.as_ref()?;
        let says_so = batch.is_for_the_goal() || self.says_its_a_goal(batch).is_some();
        match goal.stuck {
            _ if says_so => None,
            None => Some(goes_on(goal)),
            Some(_) => goal.is_paused().then(|| is_paused(goal)),
        }
    }

    pub(super) fn gets_stuck(&self, local: &Local, end: &TurnEnd) -> Option<EventKind> {
        if matches!(end, TurnEnd::Failed { .. }) {
            return self.fails_its_goal(local);
        }
        let why = local.goal_turns.stuck_by()?;
        let would_go_on = goes_on_for_its_goal(&self.summary, false);
        self.is_stuck(local, why).filter(|_| would_go_on)
    }

    pub(super) fn fails_its_goal(&self, local: &Local) -> Option<EventKind> {
        let is_after_it = is_after_its_goal(&self.summary);
        self.is_stuck(local, StuckBy::Failed)
            .filter(|_| is_after_it)
    }

    fn is_stuck(&self, local: &Local, why: StuckBy) -> Option<EventKind> {
        let is_held = local.hold.why().is_some() || local.hold.is_stopping();
        let goal = self.summary.goal.as_ref().filter(|_| !is_held)?;
        Some(EventKind::GoalStuck {
            id: goal.id,
            why,
            note: String::new(),
        })
    }

    pub(super) fn act_on_goal(&mut self, by: Option<MessageId>, action: GoalAction) -> Result<()> {
        self.write_unsaved()?;
        let goal = self.summary.goal.as_ref();
        let goal = goal.ok_or(ThreadValidationError::NoGoalTo(action))?;
        let id = goal.id;
        let is_held = goal.stuck.is_some() || self.next_local().hold.why().is_some();
        let kind = match action {
            GoalAction::Clear => EventKind::GoalOver {
                id,
                end: GoalEnd::Cleared,
                note: String::new(),
            },
            GoalAction::Pause if goal.is_paused() => {
                return Err(ThreadValidationError::AlreadyPaused.into());
            }
            GoalAction::Pause => EventKind::GoalStuck {
                id,
                why: StuckBy::Paused,
                note: Stuck::PAUSED.to_owned(),
            },
            GoalAction::Resume if !is_held => return Err(ThreadValidationError::NotStuck.into()),
            GoalAction::Resume => EventKind::GoalResumed { id },
        };
        self.write_goal_change(kind, by)
    }

    pub(super) fn change_goal(&mut self, asked: &ThreadCommand) -> Result<()> {
        self.write_unsaved()?;
        if let ThreadCommand::EditGoal { text, .. } = asked {
            validate_goal(text)?;
        }
        match asked.changes(&self.summary) {
            Some(kind) => self.write_goal_change(kind, None),
            None => Ok(()),
        }
    }

    fn write_goal_change(&mut self, kind: EventKind, by: Option<MessageId>) -> Result<()> {
        let Some(mut goal) = self.summary.goal.clone() else {
            return Ok(());
        };
        let mut local = self.next_local();
        if let EventKind::GoalEdited { text, .. } = &kind {
            goal.text.clone_from(text);
            goal.edits += 1;
        }
        let (text, starts) = match &kind {
            EventKind::GoalEdited { .. } if goal.is_paused() => (is_paused(&goal), false),
            EventKind::GoalEdited { .. } => (is_edited(&goal), true),
            EventKind::GoalResumed { .. } => {
                local.hold.hears(true);
                (is_resumed(&goal), true)
            }
            EventKind::GoalStuck { .. } => (is_paused(&goal), false),
            _ => (is_cleared(&goal), false),
        };
        if starts {
            local.is_free_again();
            local.goal_turns = local.goal_turns.was_changed();
        }
        let item = NewItem {
            id: Id::NextOf(GOAL.to_owned()),
            body: Body::Goal { text },
            starts,
        };
        let put = ItemChange::Put {
            item,
            shown_by: Some(0),
        };
        self.commit(Change {
            events: vec![kind],
            items: by
                .map(ItemChange::TakeBack)
                .into_iter()
                .chain([put])
                .collect(),
            local: Some(local),
            ..Change::default()
        })
    }

    pub(super) fn update_goal(
        &mut self,
        name: &str,
        end: Option<GoalEnd>,
        note: String,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.write_unsaved()?;
        let goal = self.summary.goal.clone().ok_or(WorkerError::NoGoal)?;
        if goal.name() != name {
            return Err(WorkerError::AnotherGoal {
                name: goal.name(),
                text: goal.text,
            });
        }
        if end.is_none() && goal.is_paused() {
            return Err(WorkerError::GoalIsPaused);
        }
        let asked_for = self.next_local().goal_turns.heard_a_person_since();
        if end == Some(GoalEnd::Dropped) && !asked_for {
            return Err(WorkerError::NobodyDroppedIt);
        }
        let id = goal.id;
        let why = StuckBy::Blocked;
        let kind = match end {
            None => EventKind::GoalStuck { id, why, note },
            Some(end) => EventKind::GoalOver { id, end, note },
        };
        self.commit(Change {
            events: vec![kind],
            items: vec![ItemChange::WithdrawAll(GOAL)],
            tool_calls: tool_call.into_iter().collect(),
            ..Change::default()
        })
    }
}
