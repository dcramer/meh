use super::{Mark, Summary};
use crate::event::EventKind;
use crate::event::PrState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub needs: Option<Need>,
    pub doing: Doing,
    pub failed: bool,
    has_background: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    SignIn,
    Answer,
    Goal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Working(Work),
    Starting,
    Later(Later),
    Over,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Turn,
    HeldUp,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Later {
    AfterYou,
    Paused(Pause),
    Waiting { first_ms: Option<u64> },
    WakeUp { first_ms: Option<u64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub until_ms: u64,
    pub why: PausedBy,
    pub goes_on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PausedBy {
    CutOff,
    Limit,
    LimitWithoutATime,
}

impl Pause {
    pub fn holds_your_message(self) -> bool {
        self.goes_on && self.why == PausedBy::Limit
    }
}

impl Now {
    pub fn is_in_a_turn(self) -> bool {
        matches!(self.doing, Doing::Working(Work::Turn | Work::HeldUp))
    }

    pub fn work(self) -> Option<Work> {
        match self.doing {
            Doing::Working(work) => Some(work),
            _ => None,
        }
    }

    pub fn is_running(self) -> bool {
        self.work().is_some() || self.has_background
    }
}

impl Summary {
    pub fn now(&self) -> Now {
        let needs = match self.sign_in {
            _ if self.archived.is_some() => None,
            Some(_) => Some(Need::SignIn),
            None if self.asks_something() => Some(Need::Answer),
            None if self.running || self.failed => None,
            None => self.stuck().map(|_| Need::Goal),
        };
        Now {
            needs,
            doing: self.doing(needs),
            failed: self.failed,
            has_background: self.archived.is_none() && self.waits_for_its_background(),
        }
    }

    pub fn waits_for_its_background(&self) -> bool {
        self.background.iter().any(|task| !task.is_left)
    }

    fn doing(&self, needs: Option<Need>) -> Doing {
        let has_background = self.waits_for_its_background();
        if self.archived.is_some() {
            return Doing::Archived;
        }
        if self.running {
            let is_held_up = self.blocked && !has_background;
            return Doing::Working(if is_held_up { Work::HeldUp } else { Work::Turn });
        }
        if has_background {
            return Doing::Working(Work::Background);
        }
        self.between_turns(needs)
    }

    fn between_turns(&self, needs: Option<Need>) -> Doing {
        if needs == Some(Need::SignIn) {
            return Doing::Later(Later::AfterYou);
        }
        if let Some(pause) = self.pause() {
            return Doing::Later(Later::Paused(pause));
        }
        if self.due {
            return Doing::Starting;
        }
        let first_ms = self.goes_on_at_ms();
        if !self.waits.is_empty() {
            return Doing::Later(Later::Waiting { first_ms });
        }
        if !self.wake_ups.is_empty() {
            return Doing::Later(Later::WakeUp { first_ms });
        }
        match needs {
            Some(_) => Doing::Later(Later::AfterYou),
            None => Doing::Over,
        }
    }

    pub fn is_over(&self) -> bool {
        self.now().doing == Doing::Over && !self.has_a_paused_goal()
    }

    pub fn goes_on_by_itself(&self) -> bool {
        let now = self.now();
        let doing = match now.doing {
            Doing::Working(Work::Background) if now.failed || now.needs.is_some() => {
                self.between_turns(now.needs)
            }
            doing => doing,
        };
        match doing {
            Doing::Working(_) => !(self.running && self.blocked),
            Doing::Starting | Doing::Later(Later::Waiting { .. }) => true,
            Doing::Later(Later::Paused(pause)) => pause.goes_on,
            Doing::Later(Later::WakeUp { .. }) => !now.failed,
            Doing::Later(Later::AfterYou) | Doing::Over | Doing::Archived => false,
        }
    }

    pub fn pause(&self) -> Option<Pause> {
        Some(Pause {
            until_ms: self.paused_until_ms?,
            why: match self.cut_off {
                Some(_) => PausedBy::CutOff,
                None if self.tries_again => PausedBy::LimitWithoutATime,
                None => PausedBy::Limit,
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
            Doing::Working(_) | Doing::Starting => Mark::Running,
            Doing::Later(Later::Paused(_)) => Mark::Paused,
            Doing::Later(_) if now.failed => Mark::Failed,
            Doing::Later(_) => Mark::Waiting,
            Doing::Over | Doing::Archived => match &self.pr {
                Some(pr) if pr.state == PrState::Merged => Mark::Done,
                _ if now.doing == Doing::Archived => Mark::Idle,
                _ if now.failed => Mark::Failed,
                Some(pr) if pr.status.needs_a_fix() => Mark::Failed,
                _ => Mark::Idle,
            },
        }
    }

    pub fn is_unread(&self) -> bool {
        let is_news = self.unread.is_some() && self.archived.is_none();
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
