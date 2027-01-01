use super::{Mark, Summary};
use crate::event::EventKind;
use crate::event::PrState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadState {
    pub needs: Option<UserAction>,
    pub doing: Activity,
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserAction {
    SignIn,
    Answer,
    Goal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working(ActiveWork),
    Starting,
    Later(IdleReason),
    Over,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveWork {
    Turn,
    HeldUp,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleReason {
    AfterYou,
    Paused(Pause),
    Waiting { first_ms: Option<u64> },
    WakeUp { first_ms: Option<u64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub until_ms: u64,
    pub why: PauseReason,
    pub goes_on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    CutOff,
    Limit,
    LimitWithoutATime,
}

impl Pause {
    pub fn holds_your_message(self) -> bool {
        self.goes_on && self.why == PauseReason::Limit
    }
}

impl ThreadState {
    pub fn is_in_a_turn(self) -> bool {
        matches!(
            self.doing,
            Activity::Working(ActiveWork::Turn | ActiveWork::HeldUp)
        )
    }

    pub fn is_running(self) -> bool {
        matches!(self.doing, Activity::Working(_))
    }
}

impl Summary {
    pub fn now(&self) -> ThreadState {
        let needs = match self.sign_in {
            _ if self.archived.is_some() => None,
            Some(_) => Some(UserAction::SignIn),
            None if self.asks_something() => Some(UserAction::Answer),
            None if self.running || self.failed => None,
            None => self.stuck().map(|_| UserAction::Goal),
        };
        ThreadState {
            needs,
            doing: self.doing(needs),
            failed: self.failed,
        }
    }

    pub fn waits_for_its_background(&self) -> bool {
        self.background.iter().any(|task| !task.is_left)
    }

    pub fn blocks_move(&self) -> bool {
        let now = self.now();
        now.is_running()
            || (self.goes_on && now.doing == Activity::Starting)
            || !self.background.is_empty()
    }

    fn doing(&self, needs: Option<UserAction>) -> Activity {
        let has_background = self.waits_for_its_background();
        if self.archived.is_some() {
            return Activity::Archived;
        }
        if self.running {
            let is_held_up = self.blocked && !has_background;
            return Activity::Working(if is_held_up {
                ActiveWork::HeldUp
            } else {
                ActiveWork::Turn
            });
        }
        if has_background {
            return Activity::Working(ActiveWork::Background);
        }
        self.between_turns(needs)
    }

    fn between_turns(&self, needs: Option<UserAction>) -> Activity {
        if needs == Some(UserAction::SignIn) {
            return Activity::Later(IdleReason::AfterYou);
        }
        if let Some(pause) = self.pause() {
            return Activity::Later(IdleReason::Paused(pause));
        }
        if self.due {
            return Activity::Starting;
        }
        let first_ms = self.goes_on_at_ms();
        if !self.waits.is_empty() {
            return Activity::Later(IdleReason::Waiting { first_ms });
        }
        if !self.wake_ups.is_empty() {
            return Activity::Later(IdleReason::WakeUp { first_ms });
        }
        match needs {
            Some(_) => Activity::Later(IdleReason::AfterYou),
            None => Activity::Over,
        }
    }

    pub fn is_over(&self) -> bool {
        self.now().doing == Activity::Over && !self.has_a_paused_goal() && self.permission.is_none()
    }

    pub fn goes_on_by_itself(&self) -> bool {
        let now = self.now();
        let doing = match now.doing {
            Activity::Working(ActiveWork::Background) if now.failed || now.needs.is_some() => {
                self.between_turns(now.needs)
            }
            doing => doing,
        };
        match doing {
            Activity::Working(_) => !(self.running && self.blocked),
            Activity::Starting | Activity::Later(IdleReason::Waiting { .. }) => true,
            Activity::Later(IdleReason::Paused(pause)) => pause.goes_on,
            Activity::Later(IdleReason::WakeUp { .. }) => !now.failed,
            Activity::Later(IdleReason::AfterYou) | Activity::Over | Activity::Archived => false,
        }
    }

    pub fn pause(&self) -> Option<Pause> {
        Some(Pause {
            until_ms: self.paused_until_ms?,
            why: match self.cut_off {
                Some(_) => PauseReason::CutOff,
                None if self.tries_again => PauseReason::LimitWithoutATime,
                None => PauseReason::Limit,
            },
            goes_on: self.auto_resume,
        })
    }

    pub fn wont_resume(&self) -> Option<EventKind> {
        let until_ms = self.paused_until_ms.filter(|_| self.auto_resume)?;
        Some(EventKind::Paused {
            window: String::new(),
            until_ms,
            auto_resume: false,
            tries_again: self.tries_again,
            cut_off: self.cut_off,
        })
    }

    pub fn mark(&self) -> Mark {
        let now = self.now();
        match now.doing {
            _ if now.needs.is_some() => Mark::NeedsYou,
            Activity::Working(_) | Activity::Starting => Mark::Running,
            Activity::Later(IdleReason::Paused(_)) => Mark::Paused,
            Activity::Later(_) if now.failed => Mark::Failed,
            Activity::Later(_) => Mark::Waiting,
            Activity::Over | Activity::Archived => match &self.pr {
                Some(pr) if pr.state == PrState::Merged => Mark::Done,
                _ if now.doing == Activity::Archived => Mark::Idle,
                _ if now.failed => Mark::Failed,
                Some(pr) if pr.status.needs_a_fix() => Mark::Failed,
                _ => Mark::Idle,
            },
        }
    }

    pub fn is_unread(&self) -> bool {
        let is_news = self.parent.is_none() && self.unread.is_some() && self.archived.is_none();
        is_news
            && match self.mark() {
                Mark::Idle | Mark::Done | Mark::Failed => true,
                Mark::Waiting => self.unread_because.is_some(),
                Mark::NeedsYou | Mark::Running | Mark::Paused => false,
            }
    }
}

#[cfg(test)]
mod tests;
