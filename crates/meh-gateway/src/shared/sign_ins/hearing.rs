use super::{State, are_shown, held, renewing, service::Session};
use crate::{Gateway, Step, View, base::secrets::Secret, now_ms};
use meh_daemon_common::secrets::{Hears, mark_of};
use meh_link::{api::Heard, shared::ToolOwner};
use reqwest::StatusCode;
use std::{collections::BTreeSet, fmt, sync::Arc};

const RENEWS_AGAIN_AFTER_MS: u64 = 5 * 60 * 1000;
const COUNTS_FOR_MS: u64 = 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Known {
    to_renew: Option<String>,
    renewed_ms: Option<u64>,
    let_in: Option<Heard>,
    is_turned_away: bool,
    didnt_help: bool,
    wasnt_renewed: Option<String>,
    pub(super) renewal_problem: Option<String>,
}

fn is_within(since: Option<u64>, limit_ms: u64, now: u64) -> bool {
    since.is_some_and(|since| now.saturating_sub(since) < limit_ms)
}

fn is_for(mark: &str, session: &Session) -> bool {
    session.access().is_some_and(|now| mark_of(now) == mark)
}

impl Known {
    pub(super) fn is_to_renew(&self, session: &Session) -> bool {
        let mark = self.to_renew.as_ref();
        mark.is_some_and(|mark| is_for(mark, session))
    }

    fn hears(&mut self, said: &Heard, can_be_renewed: bool, now: u64) -> Then {
        let was_turned_away = self.is_turned_away;
        let at_ms = said.at_ms.min(now);
        let let_in = self.let_in.as_ref().filter(|its| its.mark == said.mark);
        let let_in_ms = let_in.map(|its| its.at_ms);
        if said.is_let_in {
            let let_in = Heard {
                at_ms: let_in_ms.map_or(at_ms, |before| before.max(at_ms)),
                ..said.clone()
            };
            (self.let_in, self.is_turned_away) = (Some(let_in), false);
            return match was_turned_away {
                true => Then::IsShown,
                false => Then::Nothing,
            };
        }
        if self.to_renew.as_ref() == Some(&said.mark) {
            return Then::Nothing;
        }
        if can_be_renewed && !is_within(self.renewed_ms, RENEWS_AGAIN_AFTER_MS, now) {
            (self.to_renew, self.renewed_ms) = (Some(said.mark.clone()), Some(now));
            return Then::IsRenewed;
        }
        if was_turned_away || is_within(let_in_ms, COUNTS_FOR_MS, at_ms) {
            return Then::Nothing;
        }
        self.is_turned_away = true;
        Then::IsShown
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Nothing,
    IsShown,
    IsRenewed,
}

#[derive(Clone)]
pub struct Listener(Arc<dyn Fn(ToolOwner, Heard) + Send + Sync>);

impl Listener {
    pub fn new(hears: impl Fn(ToolOwner, Heard) + Send + Sync + 'static) -> Self {
        Self(Arc::new(hears))
    }

    pub fn hears_of(&self, whose: ToolOwner) -> Hears {
        let Self(hears) = self.clone();
        Arc::new(move |said| hears(whose, said))
    }
}

impl fmt::Debug for Listener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Listener")
    }
}

impl PartialEq for Listener {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

pub fn is_heard_by(view: &mut View, listener: Listener) {
    view.mine_mut::<State>().listener = Some(listener);
}

pub fn hears(view: &View, whose: ToolOwner) -> Option<Hears> {
    let listener = view.mine::<State>().listener.as_ref();
    listener.map(|listener| listener.hears_of(whose))
}

pub fn answered(gateway: &Gateway, whose: ToolOwner, token: &str, status: StatusCode) {
    let is_let_in = status.is_success();
    if is_let_in || status == StatusCode::UNAUTHORIZED {
        heard(
            gateway,
            whose,
            &meh_daemon_common::secrets::heard(token, is_let_in),
        );
    }
}

pub fn heard(gateway: &Gateway, whose: ToolOwner, said: &Heard) {
    if gateway.with(|core| is_heard(&mut core.view(), whose, said)) {
        are_shown(gateway);
    }
}

pub fn is_heard(view: &mut View, whose: ToolOwner, said: &Heard) -> bool {
    let held = held(view.secrets(), whose);
    let Some((held, session)) = held.filter(|(_, session)| is_for(&said.mark, session)) else {
        return false;
    };
    let can_be_renewed = session.can_be_renewed() && !was_refused(view, whose, &held);
    let known = view.mine_mut::<State>().heard.entry(whose).or_default();
    let then = known.hears(said, can_be_renewed, now_ms());
    if then == Then::IsRenewed {
        renewing::renews_soon(view, whose);
    }
    then == Then::IsShown
}

pub(super) fn renewal_ended(gateway: &Gateway, whose: ToolOwner, problem: Option<String>) {
    gateway.with(|core| {
        let mut view = core.view();
        let heard = &mut view.mine_mut::<State>().heard;
        if problem.is_some() || heard.contains_key(&whose) {
            heard.entry(whose).or_default().renewal_problem = problem;
        }
    });
}

pub(super) fn didnt_help(gateway: &Gateway, whose: ToolOwner, access: Option<&str>) {
    let mark = access.map(mark_of);
    let is_news = gateway.with(|core| {
        let mut view = core.view();
        let known = view.mine_mut::<State>().heard.get_mut(&whose);
        let known = known.filter(|known| mark.is_some() && known.to_renew == mark);
        known.is_some_and(|known| {
            (known.to_renew, known.didnt_help) = (None, true);
            !std::mem::replace(&mut known.is_turned_away, true)
        })
    });
    if is_news {
        are_shown(gateway);
    }
}

fn is_held(view: &View, whose: ToolOwner, was: &Secret) -> bool {
    held(view.secrets(), whose).is_some_and(|(held, _)| held == *was)
}

pub(super) fn is_renewed(step: &mut Step, whose: ToolOwner) {
    step.change(move |state: &mut State| {
        if let Some(known) = state.heard.get_mut(&whose) {
            let helps_now = known.didnt_help || known.wasnt_renewed.is_some();
            known.is_turned_away &= !helps_now;
            (known.didnt_help, known.wasnt_renewed) = (false, None);
        }
    });
}

pub(super) fn wasnt_renewed(gateway: &Gateway, whose: ToolOwner, was: &Secret) {
    let mark = Some(mark_of(was.reveal()));
    let is_news = gateway.with(|core| {
        let mut view = core.view();
        if !is_held(&view, whose, was) {
            return false;
        }
        let known = view.mine_mut::<State>().heard.entry(whose).or_default();
        let is_news = known.wasnt_renewed != mark;
        known.wasnt_renewed = mark;
        is_news
    });
    if is_news {
        are_shown(gateway);
    }
}

pub(super) fn was_refused(view: &View, whose: ToolOwner, held: &Secret) -> bool {
    let known = view.mine::<State>().heard.get(&whose);
    let mark = known.and_then(|known| known.wasnt_renewed.as_ref());
    mark.is_some_and(|mark| *mark == mark_of(held.reveal()))
}

pub(super) fn starts_over(step: &mut Step, whose: ToolOwner) {
    step.change(move |state: &mut State| {
        state.heard.remove(&whose);
    });
}

pub fn turned_away(view: &View) -> BTreeSet<ToolOwner> {
    let known = view.mine::<State>().heard.iter();
    let turned_away = known.filter(|(_, known)| known.is_turned_away);
    turned_away.map(|(whose, _)| *whose).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFUSED: bool = false;

    #[test]
    fn a_tool_that_always_refuses_beside_one_that_works_renews_now_and_then_and_asks_nobody() {
        let mut known = Known::default();
        let mut renewals = 0;
        let hour = 60 * 60 * 1000;
        for now in (0..hour).step_by(10_000) {
            let mark = format!("{renewals}");
            let said = |is_let_in| Heard {
                mark: mark.clone(),
                is_let_in,
                at_ms: now,
            };
            known.hears(&said(true), true, now);
            renewals += usize::from(known.hears(&said(REFUSED), true, now) == Then::IsRenewed);
            assert!(!known.is_turned_away);
        }
        assert_eq!(renewals as u64, hour / RENEWS_AGAIN_AFTER_MS);
    }

    #[test]
    fn one_that_never_works_asks_for_a_sign_in_once_and_goes_on_asking() {
        let mut known = Known::default();
        let mut then = |mark: &str, now| {
            let mark = mark.to_owned();
            let said = Heard {
                mark,
                is_let_in: false,
                at_ms: now,
            };
            known.hears(&said, true, now)
        };
        assert_eq!(then("a", 0), Then::IsRenewed);
        assert_eq!(then("a", 1), Then::Nothing);
        assert_eq!(then("b", 2), Then::IsShown);
        assert_eq!(then("b", 3), Then::Nothing);
        assert_eq!(then("b", RENEWS_AGAIN_AFTER_MS), Then::IsRenewed);
        assert_eq!(then("c", RENEWS_AGAIN_AFTER_MS + 1), Then::Nothing);
        assert!(
            known.is_turned_away,
            "only one that's let in says otherwise"
        );
    }
}
