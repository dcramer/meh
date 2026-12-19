use super::Actor;
use crate::{
    now_ms, processes,
    store::{Unheard, inbox::ItemChange},
};
use meh_proto::{
    event::{CutOff, EventKind, StepStatus, TurnEnd, Usage},
    words,
};
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};
use tokio::sync::mpsc::UnboundedReceiver;

pub(in crate::worker) const MOST_CUT_OFFS: usize = 3;
const WITHIN_MS: u64 = 60 * 60 * 1000;
const WAITS: [Duration; MOST_CUT_OFFS] = if cfg!(test) {
    [Duration::ZERO; MOST_CUT_OFFS]
} else {
    [
        Duration::ZERO,
        Duration::from_secs(10),
        Duration::from_secs(60),
    ]
};
const LONGEST_STEP: usize = 200;
const MOST_STEPS: usize = 5;

pub(super) fn shows_it_heard(kind: &EventKind) -> bool {
    match kind {
        EventKind::AgentMessage { .. } | EventKind::Plan { .. } | EventKind::Asked { .. } => true,
        EventKind::Step(step) => step.status == StepStatus::Running,
        _ => false,
    }
}

fn what_ran(by: CutOff) -> &'static str {
    match by {
        CutOff::Agent => "What you were running may have stopped too.",
        CutOff::Meh | CutOff::Unknown => "What you were running has stopped too.",
    }
}

fn what_happened(by: CutOff) -> &'static str {
    match by {
        CutOff::Agent => "You stopped unexpectedly while you were working.",
        CutOff::Meh | CutOff::Unknown => "meh restarted while you were working, which cut you off.",
    }
}

impl Actor {
    pub(super) fn is_being_told(&mut self, notes: impl IntoIterator<Item = String>) {
        let unheard = self.local.unheard.get_or_insert_with(|| Unheard {
            delivered: self.local.delivered,
            notes: vec![],
            in_a_new_session: self.local.session.is_none(),
        });
        unheard.notes.extend(notes);
    }

    pub(super) fn take_back(&mut self) {
        let unheard = self.local.unheard.take();
        self.items_come_back(false);
        let notes = unheard.map_or_else(Vec::new, |unheard| unheard.notes);
        self.local.notes.splice(0..0, notes);
        self.save_with_the_next_event();
    }

    pub(super) fn items_come_back(&mut self, is_doubtful: bool) {
        if self.handover.take().is_some() {
            self.unsaved_items
                .push(ItemChange::ComeBack { is_doubtful });
        }
    }

    pub(super) fn account_is_ready(&self) -> bool {
        let shared = &self.shared;
        shared.without_account.lock().unwrap().insert(self.thread);
        let is_ready = shared.knows_accounts.load(Ordering::SeqCst)
            || shared.launcher.is_ready(self.summary.profile);
        if is_ready {
            shared.without_account.lock().unwrap().remove(&self.thread);
        }
        is_ready
    }

    fn was_working(&self) -> bool {
        let is_held = self.summary.pause().is_some() || self.summary.sign_in.is_some();
        let is_on_its_way = self.local.unheard.is_some() && !is_held;
        self.summary.archived.is_none() && (self.summary.as_stored().running || is_on_its_way)
    }

    pub(super) async fn stop_for_now(&mut self) {
        self.is_quitting = true;
        self.catch_up().await;
        if !self.was_working() {
            return;
        }
        let was_running = self.summary.as_stored().running;
        self.pause_or_stop(CutOff::Meh, Duration::ZERO);
        self.let_go(was_running).await;
        processes::stop_soon(self.thread).await;
    }

    pub(super) async fn agent_died(&mut self, error: Option<String>) {
        self.agent_was_cut_off(error);
        self.deliver().await;
    }

    pub(super) fn agent_was_cut_off(&mut self, error: Option<String>) {
        self.forget_agent();
        if self.was_working() {
            self.traced.span().in_scope(|| {
                tracing::error!(
                    "gen_ai.conversation.id" = %self.thread,
                    "an agent stopped unexpectedly"
                );
            });
        }
        self.was_cut_off(CutOff::Agent, error);
    }

    pub(super) fn agent_is_gone(&self) -> bool {
        let outputs = self.agent.as_ref().map(|(_, outputs)| outputs);
        outputs.is_some_and(UnboundedReceiver::is_closed)
    }

    pub(super) fn agent_has_last_words(&self) -> bool {
        let outputs = self.agent.as_ref().map(|(_, outputs)| outputs);
        self.agent_is_gone() && outputs.is_some_and(|outputs| !outputs.is_empty())
    }

    fn forget_agent(&mut self) {
        (self.agent, self.native) = (None, None);
        if let Some(saved) = self.counted_at_its_start.take() {
            self.local.counted = saved;
            self.save();
        }
    }

    pub(super) fn leave_agent(&mut self) {
        self.forget_agent();
        self.lose_what_it_left(CutOff::Agent, false);
    }

    pub(in crate::worker) fn was_cut_off(&mut self, by: CutOff, error: Option<String>) {
        let was_working = self.was_working();
        let has_left = !self.summary.background.is_empty() || !self.summary.wake_ups.is_empty();
        if !was_working && !has_left {
            return;
        }
        let Some(wait) = self.wait_after_another() else {
            let error = error.unwrap_or_else(|| {
                let what = match by {
                    CutOff::Agent => "The agent stopped unexpectedly",
                    CutOff::Meh | CutOff::Unknown => "This was running when meh restarted",
                };
                what.to_owned()
            });
            return self.give_up(by, &error);
        };
        self.lose_what_it_left(by, true);
        if was_working {
            self.pause_or_stop(by, wait);
        }
    }

    fn wait_after_another(&mut self) -> Option<Duration> {
        let now = now_ms();
        let cut_offs = &mut self.local.cut_offs;
        cut_offs.retain(|at_ms| now.saturating_sub(*at_ms) < WITHIN_MS);
        let wait = WAITS.get(cut_offs.len()).copied();
        if wait.is_some() {
            cut_offs.push(now);
            self.save();
        }
        wait
    }

    fn pause_or_stop(&mut self, by: CutOff, wait: Duration) {
        self.native = None;
        if self.local.is_stopping {
            return self.record(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                usage: Usage::default().into(),
            });
        }
        self.outlived = self.summary.question.is_some();
        self.record(EventKind::Paused {
            window: String::new(),
            until_ms: now_ms() + u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
            auto_resume: true,
            tries_again: false,
            cut_off: Some(by),
        });
    }

    pub(super) fn give_up(&mut self, by: CutOff, error: &str) {
        let was_working = self.was_working();
        self.lose_what_it_left(by, false);
        if !was_working {
            return;
        }
        if self.local.is_stopping {
            return self.pause_or_stop(by, Duration::ZERO);
        }
        self.put_back(by);
        let queued = self.queued().ok().flatten();
        self.hold(queued.as_ref());
        let error = error.trim_end_matches('.');
        self.fail(format!(
            "{error}. It keeps being cut off, so now it waits for you."
        ));
    }

    fn lose_what_it_left(&mut self, by: CutOff, goes_on: bool) {
        let (note, when) = match by {
            CutOff::Agent => (
                "The agent stopped while this ran in the background",
                "you stopped unexpectedly",
            ),
            CutOff::Meh | CutOff::Unknown => (
                "meh restarted while this ran in the background",
                "meh restarted",
            ),
        };
        let tasks = self.summary.background.iter();
        let what: Vec<_> = tasks.map(|task| task.subject.clone()).collect();
        let ran = (!what.is_empty()).then(|| {
            format!(
                "This ran in the background and stopped when {when}: {}. Start it again if you \
                 still need it.",
                words::all(&what)
            )
        });
        let news: Vec<_> = ran.into_iter().chain(self.no_longer_planned()).collect();
        if news.is_empty() {
            return;
        }
        let news = news.join("\n\n");
        if goes_on && !self.local.is_stopping && self.summary.archived.is_none() {
            self.nudge_once(&news.clone(), news);
            self.local.next_turn_is_free = true;
        } else if !self.local.notes.contains(&news) {
            self.local.notes.push(news);
        }
        self.save();
        self.cut_off_background(note);
    }

    fn no_longer_planned(&self) -> Option<String> {
        let wake_ups = &self.summary.wake_ups;
        let texts = wake_ups.iter().map(|wake_up| wake_up.text.as_str());
        let texts = texts.filter(|text| !text.is_empty());
        let texts: Vec<_> = texts.map(|text| format!("\"{text}\"")).collect();
        let what = if texts.is_empty() {
            String::new()
        } else {
            format!(": {}", words::all(&texts))
        };
        (!wake_ups.is_empty()).then(|| {
            format!(
                "You had planned to go on by yourself later{what}. You were stopped since, so \
                 that may be gone. Look with CronList what's still planned, and plan again what \
                 you still need."
            )
        })
    }

    pub(super) fn forget_what_it_left(&mut self) {
        if !self.summary.background.is_empty() {
            self.record(EventKind::Background { tasks: vec![] });
        }
        if let Some(news) = self.no_longer_planned() {
            self.record(EventKind::WakeUps { wake_ups: vec![] });
            let nudge = self.local.nudge.as_deref().unwrap_or_default();
            if !nudge.contains(&news) && !self.local.notes.iter().any(|note| note.contains(&news)) {
                self.local.notes.push(news);
                self.save();
            }
        }
    }

    pub(super) fn pick_up(&mut self) -> bool {
        let is_paused = self.summary.pause().is_some();
        let Some(by) = self.summary.as_stored().cut_off.filter(|_| is_paused) else {
            return false;
        };
        self.put_back(by);
        self.save();
        true
    }

    pub(super) fn put_back(&mut self, by: CutOff) {
        self.items_come_back(true);
        let unheard = self.local.unheard.take();
        let may_be_known = unheard.is_some();
        if let Some(unheard) = unheard {
            self.local.delivered = self.local.delivered.min(unheard.delivered);
            if unheard.in_a_new_session {
                self.local.leave_session();
                let told = unheard.notes.into_iter().chain(self.local.nudge.take());
                let told = told.collect::<Vec<_>>().join("\n\n");
                self.local.nudge = (!told.is_empty()).then_some(told);
                return;
            }
            self.local.notes.splice(0..0, unheard.notes);
        }
        if self.local.session.is_none() {
            return;
        }
        let words = self.how_to_go_on(by, may_be_known);
        self.nudge_once(what_happened(by), words);
    }

    fn how_to_go_on(&self, by: CutOff, may_be_known: bool) -> String {
        let mut words = vec![format!(
            "{} Nobody stopped you, even if it looks that way. Carry on where you left off. {} \
             Look how far it got before you do it again, above all if others can see it, such as \
             a push, a pull request or a deploy.",
            what_happened(by),
            what_ran(by)
        )];
        let steps = self
            .shared
            .store
            .with(|store| store.unfinished_steps(self.thread).unwrap_or_default());
        let steps: BTreeSet<_> = steps.iter().map(|step| shortened(step)).collect();
        let steps: Vec<_> = steps.into_iter().take(MOST_STEPS).collect();
        if !steps.is_empty() {
            words.push(format!("You were in the middle of: {}.", steps.join("; ")));
        }
        if may_be_known {
            words.push("You may already have had what comes with this.".to_owned());
        }
        let (asked, _) = self.shared.asked(self.thread).unwrap_or_default();
        words.extend(self.what_is_open(Some(&asked)));
        words.join(" ")
    }

    pub(super) fn what_is_open(&self, asked: Option<&str>) -> Option<String> {
        self.summary.question?;
        Some(format!(
            "Your question \"{}\" is still open. The answer comes as a message, so don't ask it \
             again.",
            asked.unwrap_or_default()
        ))
    }

    fn nudge_once(&mut self, key: &str, text: String) {
        let known = self.local.nudge.as_deref().unwrap_or_default();
        if !known.contains(key) {
            self.nudge(text);
        }
    }
}

fn shortened(step: &str) -> String {
    let line = step.lines().next().unwrap_or_default();
    let mut short: String = line.chars().take(LONGEST_STEP).collect();
    if short.len() < step.len() {
        short.push('…');
    }
    short
}
