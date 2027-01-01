use super::{
    ActiveWork, Activity, IdleReason, Mark, PauseReason, Summary, UserAction, WaitsForYou,
};
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[cfg_attr(
    feature = "typescript",
    derive(ts_rs::TS),
    ts(rename = "SubthreadState")
)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "RowState")
)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NeedsYou,
    Failed,
    Unread,
    Working,
    Later,
    #[default]
    #[serde(other)]
    Quiet,
}

impl State {
    pub fn is_for_you(self) -> bool {
        matches!(self, Self::NeedsYou | Self::Failed | Self::Unread)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    Turn,
    HeldUp,
    Background,
    Starting,
    InLine,
    Paused,
    CutOff,
    Waits,
    Archived,
    #[default]
    #[serde(other)]
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    Answer,
    SignIn,
    #[serde(other)]
    Message,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Went {
    Failed,
    NeedsAFix,
    Merged,
    #[default]
    #[serde(other)]
    Fine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnItsDevice {
    pub is_in_line: bool,
    pub is_away: bool,
    pub has_left_something: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsksPermission {
    Waiting { since_ms: u64 },
    Answered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    #[serde(skip_serializing_if = "is_usual")]
    pub is: State,
    #[serde(skip_serializing_if = "is_usual")]
    pub does: Does,
    #[serde(skip_serializing_if = "is_usual")]
    pub went: Went,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<Needs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_since_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<WaitsForYou>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_unread: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_running: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_away: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_stop: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goes_on_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub your_message_goes_out_ms: Option<u64>,
}

pub(super) fn is_usual<T: Default + PartialEq>(it: &T) -> bool {
    *it == T::default()
}

impl Status {
    pub fn is_plain(&self) -> bool {
        is_usual(self)
    }

    pub fn of(summary: &Summary, there: OnItsDevice) -> Self {
        let (now, mark) = (summary.now(), summary.mark());
        let is_open = summary.archived.is_none();
        let held = summary.waits_for_you.filter(|_| is_open);
        let needs = match now.needs {
            Some(UserAction::SignIn) => Some(Needs::SignIn),
            Some(UserAction::Answer) => Some(Needs::Answer),
            Some(UserAction::Goal) => Some(Needs::Message),
            None => held
                .filter(|why| why.is_news_to_you())
                .map(|_| Needs::Message),
        };
        let takes_a_place = matches!(
            now.doing,
            Activity::Starting
                | Activity::Over
                | Activity::Working(ActiveWork::Background)
                | Activity::Later(IdleReason::Waiting { .. } | IdleReason::WakeUp { .. })
        ) || (now.doing == Activity::Later(IdleReason::AfterYou)
            && now.needs == Some(UserAction::Answer));
        let is_paused = summary.pause().is_some();
        let is_signed_out = now.needs == Some(UserAction::SignIn);
        let is_in_line = there.is_in_line && takes_a_place && !is_paused && !is_signed_out;
        let does = match now.doing {
            _ if is_in_line => Does::InLine,
            Activity::Working(ActiveWork::Turn) => Does::Turn,
            Activity::Working(ActiveWork::HeldUp) => Does::HeldUp,
            Activity::Working(ActiveWork::Background) => Does::Background,
            Activity::Starting if summary.goes_on => Does::Turn,
            Activity::Starting => Does::Starting,
            Activity::Later(IdleReason::Paused(pause)) if pause.why == PauseReason::CutOff => {
                Does::CutOff
            }
            Activity::Later(IdleReason::Paused(_)) => Does::Paused,
            Activity::Later(IdleReason::Waiting { .. } | IdleReason::WakeUp { .. }) => Does::Waits,
            Activity::Later(IdleReason::AfterYou) | Activity::Over => Does::Nothing,
            Activity::Archived => Does::Archived,
        };
        let is_unread = summary.is_unread() && needs.is_none() && !is_in_line;
        let went = match mark {
            Mark::Failed if is_in_line => Went::Fine,
            Mark::Failed if now.failed => Went::Failed,
            Mark::Failed => Went::NeedsAFix,
            Mark::Done => Went::Merged,
            _ => Went::Fine,
        };
        let is_about_to = matches!(does, Does::Starting | Does::InLine);
        let is_running = now.is_running() || does == Does::Turn;
        let is_busy = is_running || is_about_to;
        let is_known = summary.seq > 0;
        let is_away = there.is_away && is_busy;
        let runs = is_running || (is_known && is_about_to);
        let has_left_something = there.has_left_something || !summary.background.is_empty();
        Self {
            is: match does {
                _ if needs.is_some() => State::NeedsYou,
                Does::Turn | Does::Background | Does::Starting if !is_away => State::Working,
                Does::Turn
                | Does::HeldUp
                | Does::Background
                | Does::Starting
                | Does::InLine
                | Does::Paused
                | Does::CutOff => State::Later,
                Does::Waits if went != Went::Failed => State::Later,
                _ if is_unread && went == Went::Failed => State::Failed,
                _ if is_unread => State::Unread,
                _ => State::Quiet,
            },
            does,
            went,
            needs,
            needs_since_ms: needs.map(|_| {
                let stuck = summary
                    .stuck()
                    .filter(|_| now.needs == Some(UserAction::Goal));
                let since = stuck
                    .map(|stuck| stuck.since_ms)
                    .or(summary.waiting_since_ms);
                since.unwrap_or(summary.last_active_ms)
            }),
            held,
            is_unread,
            is_running,
            is_away,
            can_stop: !there.is_away && (runs || (is_open && has_left_something)),
            goes_on_ms: match now.doing {
                _ if is_in_line => None,
                Activity::Later(IdleReason::Paused(pause)) => {
                    pause.goes_on.then_some(pause.until_ms)
                }
                Activity::Later(
                    IdleReason::Waiting { first_ms } | IdleReason::WakeUp { first_ms },
                ) => first_ms,
                _ => None,
            },
            your_message_goes_out_ms: summary.your_message_goes_out_at_ms(),
        }
    }

    #[must_use]
    pub fn asks_permission(self, asks: AsksPermission) -> Self {
        if self.does == Does::Archived {
            return self;
        }
        let (needs, needs_since_ms) = match asks {
            _ if self.needs.is_some() => (self.needs, self.needs_since_ms),
            AsksPermission::Waiting { since_ms } => (Some(Needs::Answer), Some(since_ms)),
            AsksPermission::Answered => (None, None),
        };
        let does = match self.does {
            Does::Nothing => Does::Waits,
            its => its,
        };
        let is = match self.is {
            _ if needs.is_some() => State::NeedsYou,
            State::Quiet | State::Unread => State::Later,
            its => its,
        };
        Self {
            is,
            does,
            needs,
            needs_since_ms,
            is_unread: false,
            ..self
        }
    }

    pub fn is_in_a_turn(&self) -> bool {
        matches!(self.does, Does::Turn | Does::HeldUp)
    }

    pub fn works(&self) -> bool {
        matches!(self.does, Does::Turn | Does::Background)
    }

    pub fn state(&self) -> State {
        match self.is {
            State::Working if self.is_away || self.does == Does::HeldUp => State::Later,
            state => state,
        }
    }

    pub fn moves(&self) -> bool {
        (self.state() == State::Working
            || matches!(self.does, Does::Turn | Does::Background | Does::Starting))
            && !self.is_away
    }

    pub fn is_about_to_start(&self) -> bool {
        matches!(self.does, Does::Starting | Does::InLine)
    }

    pub fn ends_its_pause_by_itself(&self) -> bool {
        matches!(self.does, Does::Paused | Does::CutOff) && self.goes_on_ms.is_some()
    }

    pub fn is_over(&self) -> bool {
        matches!(self.needs, None | Some(Needs::Message))
            && matches!(self.does, Does::Nothing | Does::Archived)
            && matches!(self.went, Went::Fine | Went::Merged)
    }

    pub fn is_busy(&self) -> bool {
        self.is_running || self.is_about_to_start()
    }
}

#[cfg(test)]
mod tests;
