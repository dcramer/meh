use super::{Mark, Summary};
use crate::event::{Checks, PrState, PullRequest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Now {
    pub needs: Option<Need>,
    pub doing: Doing,
    pub failed: bool,
    #[serde(skip)]
    has_background: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Need {
    SignIn,
    Answer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "is", content = "how", rename_all = "snake_case")]
pub enum Doing {
    Working(Work),
    Starting,
    Later(Later),
    Over,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Work {
    Turn,
    HeldUp,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Later {
    AfterYou,
    Held(HeldBy),
    Paused(Pause),
    Waiting { first_ms: Option<u64> },
    WakeUp { first_ms: Option<u64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    Update,
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Pause {
    pub until_ms: u64,
    pub why: PausedBy,
    pub goes_on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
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

    pub fn is_working(self) -> bool {
        matches!(self.doing, Doing::Working(Work::Turn | Work::Background))
    }

    pub fn is_working_or_about_to(self) -> bool {
        self.is_running() || self.is_about_to_start()
    }

    fn is_about_to_start(self) -> bool {
        matches!(self.doing, Doing::Starting | Doing::Later(Later::Held(_)))
    }
}

impl Summary {
    pub fn now(&self) -> Now {
        let needs = match self.sign_in {
            _ if self.archived.is_some() => None,
            Some(_) => Some(Need::SignIn),
            None => self.question.map(|_| Need::Answer),
        };
        Now {
            needs,
            doing: self.doing(needs),
            failed: self.failed,
            has_background: self.archived.is_none() && !self.background.is_empty(),
        }
    }

    fn doing(&self, needs: Option<Need>) -> Doing {
        let has_background = !self.background.is_empty();
        if self.archived.is_some() {
            return Doing::Archived;
        }
        if self.running {
            let is_held_up = self.blocked && !has_background;
            return Doing::Working(if is_held_up { Work::HeldUp } else { Work::Turn });
        }
        match self.between_turns(needs) {
            held @ Doing::Later(Later::Held(_)) => held,
            _ if has_background => Doing::Working(Work::Background),
            doing => doing,
        }
    }

    fn between_turns(&self, needs: Option<Need>) -> Doing {
        if needs == Some(Need::SignIn) {
            return Doing::Later(Later::AfterYou);
        }
        if let Some(pause) = self.pause() {
            return Doing::Later(Later::Paused(pause));
        }
        if let Some(by) = self.held {
            return Doing::Later(Later::Held(by));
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
            Doing::Starting | Doing::Later(Later::Held(_) | Later::Waiting { .. }) => true,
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

    pub fn mark(&self) -> Mark {
        let now = self.now();
        match now.doing {
            _ if now.needs.is_some() => Mark::NeedsYou,
            Doing::Working(_) | Doing::Starting => Mark::Running,
            Doing::Later(Later::Paused(_)) => Mark::Paused,
            Doing::Later(Later::Held(_)) => Mark::Waiting,
            Doing::Later(_) if now.failed => Mark::Failed,
            Doing::Later(_) => Mark::Waiting,
            Doing::Over | Doing::Archived => match &self.pr {
                Some(pr) if pr.state == PrState::Merged => Mark::Done,
                _ if now.failed => Mark::Failed,
                Some(pr) if needs_work(pr) => Mark::Failed,
                _ => Mark::Idle,
            },
        }
    }

    pub fn is_unread(&self) -> bool {
        self.unread.is_some() && matches!(self.mark(), Mark::Idle | Mark::Done | Mark::Failed)
    }
}

fn needs_work(pr: &PullRequest) -> bool {
    pr.state != PrState::Closed && (pr.checks == Checks::Failing || pr.changes_requested)
}

#[cfg(test)]
mod tests;
