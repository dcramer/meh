use super::{
    MINUTE_MS,
    question::{Open, Unanswered},
};
use crate::{
    harness::on_device,
    now_ms,
    store::inbox::{Body, GoesOn, Item, Kept},
    worker::suggestions,
};
use meh_automations::events::describe_thread_events;
use meh_daemon_common::formatting::format_question;
use meh_link::api::{Asks, Finished};
use meh_proto::{
    event::{CutOff, Offer, Sender, SubthreadEnd},
    formatting,
    id::ThreadId,
    profile::Harness,
};

const EMPTIED: &str = "This chat was archived so long ago that meh deleted what was in \
its folder. The folder is there again, but it's empty.";
pub(super) const MAY_ALREADY_BE_KNOWN: &str =
    "(You may already have heard this. Look before you do it again.)";

impl Item {
    pub(super) fn format_prompt(&self, harness: Option<Harness>) -> String {
        match &self.body {
            Body::Over { finished, work } => {
                let work = work.iter().map(|work| format!("\n{work}"));
                format!(
                    "{}{}",
                    format_subthread_update(finished),
                    work.collect::<String>()
                )
            }
            Body::WaitOver { detail, .. } => detail.clone(),
            Body::WaitCancelled { text } => {
                format!("The person doesn't want you to wait for {text} anymore.")
            }
            Body::Goal { text } => text.clone(),
            Body::Message { .. } | Body::Past { .. } => String::new(),
            Body::Answer {
                asked,
                offer,
                answer,
                from,
                ..
            } => match (offer, from) {
                (Some(offer), _) => suggestions::answered(offer, answer),
                (None, Some(Sender { title, .. })) => format!(
                    "The thread \"{title}\", not the person, answered your question \"{asked}\": \
                     {answer}"
                ),
                (None, None) => {
                    format!("The person answered your question \"{asked}\": {answer}")
                }
            },
            Body::Secret {
                name,
                kept: Some(Kept { path, until_ms }),
                ..
            } => match until_ms.saturating_sub(now_ms()).div_ceil(MINUTE_MS) {
                0 => format!(
                    "The person gave you {name}, but its time was over before you heard of it, so \
                     meh deleted it. Ask again if you need it."
                ),
                minutes => format!(
                    "The person gave you {name}. It's in {path}. meh deletes it after {minutes} \
                     minutes, or once this thread is archived. Ask again if you need it later. Let \
                     your commands read it from there. Don't print it or copy it anywhere: what a \
                     command prints is kept in this conversation."
                ),
            },
            Body::Secret {
                name, kept: None, ..
            } => format!(
                "The person doesn't want to give you {name} now. Go on without it, or say what \
                 you can't do."
            ),
            Body::PullRequest(news) => news.words(),
            Body::Events {
                connector,
                event,
                outcome,
                ..
            } => describe_thread_events(event, connector, outcome),
            Body::GoOn { why, steps } => format_resume_prompt(*why, steps),
            Body::Lost {
                by,
                background,
                plans,
            } => {
                let ran =
                    (!background.is_empty()).then(|| format_lost_background_tasks(*by, background));
                let planned = plans
                    .as_deref()
                    .map(|plans| format_lost_wake_ups(plans, harness));
                let all: Vec<_> = ran.into_iter().chain(planned).collect();
                all.join("\n\n")
            }
            Body::Setup { error } => format!("The project's setup script failed:\n{error}"),
            Body::Emptied => EMPTIED.to_owned(),
            Body::App { name, text } => {
                format!("From {name}'s app, and not from the person:\n{text}")
            }
            Body::Note { text, .. } => text.clone(),
        }
    }
}

impl Body {
    pub(super) fn user_summary(&self) -> Option<&str> {
        match self {
            Self::WaitOver { note, .. } => Some(note),
            Self::PullRequest(news) => Some(&news.news),
            Self::Over { .. }
            | Self::Events { .. }
            | Self::WaitCancelled { .. }
            | Self::Goal { .. }
            | Self::Message { .. }
            | Self::Answer { .. }
            | Self::Secret { .. }
            | Self::GoOn { .. }
            | Self::Lost { .. }
            | Self::Setup { .. }
            | Self::Emptied
            | Self::App { .. }
            | Self::Note { .. }
            | Self::Past { .. } => None,
        }
    }

    pub(super) fn sender(&self) -> Option<&Sender> {
        match self {
            Self::Message { from, .. } | Self::Answer { from, .. } => from.as_ref(),
            Self::Over { .. }
            | Self::Events { .. }
            | Self::WaitOver { .. }
            | Self::WaitCancelled { .. }
            | Self::Goal { .. }
            | Self::Secret { .. }
            | Self::PullRequest(_)
            | Self::GoOn { .. }
            | Self::Lost { .. }
            | Self::Setup { .. }
            | Self::Emptied
            | Self::App { .. }
            | Self::Note { .. }
            | Self::Past { .. } => None,
        }
    }
}

pub(super) fn format_withdrawn(its: &Unanswered) -> String {
    let why = match its.was_shown {
        true => "This message came without an answer to it",
        false => "The person wrote this message before they could see it",
    };
    match &its.open {
        Open::Secret(secret) => format!(
            "What you asked for, {}, is withdrawn. {why}. If you still need it, call user_secret \
             again.",
            secret.name
        ),
        Open::Question {
            offer: Some(offer), ..
        } => {
            let place = match offer.subthread {
                true => "as a subthread",
                false => "in its own thread",
            };
            format!(
                "Your offer to start \"{}\" {place} is withdrawn. {why}. If it's still a \
                 separate task, call thread_suggest with ask: true again.",
                offer.title
            )
        }
        Open::Question { text, .. } => format!(
            "Your question \"{text}\" is withdrawn. {why}. If you still need an answer, ask again."
        ),
    }
}

pub(super) fn format_dismissed(asked: &str, offer: Option<&Offer>) -> String {
    match offer {
        Some(Offer {
            title, subthread, ..
        }) => {
            let place = match subthread {
                true => "as a subthread",
                false => "in its own thread",
            };
            format!(
                "The person dismissed your offer to start \"{title}\" {place}. That's neither a \
                 yes nor a no. Don't start on it or offer it again, unless they bring it up."
            )
        }
        None => format!(
            "The person dismissed your question \"{asked}\" without answering it. That's no yes to \
             any choice. Don't ask it again, unless you can't go on without an answer."
        ),
    }
}

fn format_resume_prompt(why: GoesOn, steps: &[String]) -> String {
    let (what_happened, what_ran) = match why {
        GoesOn::LimitIsOver => return resume_after("Your usage limit has reset."),
        GoesOn::LimitMayBeOver => return resume_after("Your usage limit may have reset."),
        GoesOn::SignedIn => return resume_after("You're signed in again."),
        GoesOn::AgentStopped => (
            "You stopped unexpectedly while you were working.",
            "What you were running may have stopped too.",
        ),
        GoesOn::MehRestarted => (
            "meh restarted while you were working, which cut you off.",
            "What you were running has stopped too.",
        ),
    };
    let mut words = format!(
        "{what_happened} Nobody stopped you, even if it looks that way. Carry on where you left \
         off. {what_ran} Look how far it got before you do it again, above all if others can see \
         it, such as a push, a pull request or a deploy."
    );
    if !steps.is_empty() {
        words.push_str(&format!(
            " You were in the middle of: {}.",
            steps.join("; ")
        ));
    }
    words
}

fn resume_after(what: &str) -> String {
    format!("{what} Carry on where you left off.")
}

fn format_lost_background_tasks(by: CutOff, tasks: &[String]) -> String {
    let when = match by {
        CutOff::Agent => "you stopped unexpectedly",
        CutOff::Meh | CutOff::Unknown => "meh restarted",
    };
    format!(
        "This ran in the background and stopped when {when}: {}. Start it again if you still need \
         it.",
        formatting::all(tasks)
    )
}

fn format_lost_wake_ups(plans: &[String], harness: Option<Harness>) -> String {
    let texts: Vec<_> = plans.iter().map(|text| format!("\"{text}\"")).collect();
    let what = if texts.is_empty() {
        String::new()
    } else {
        format!(": {}", formatting::all(&texts))
    };
    let with = harness.and_then(|of| on_device(of).shows_plans_with());
    let with = with.map(|tool| format!(" with {tool}")).unwrap_or_default();
    format!(
        "You had planned to go on by yourself later{what}. You were stopped since, so that may be \
         gone. Look{with} what's still planned, and plan again what you still need."
    )
}

pub(super) fn format_subthread_update(finished: &Finished) -> String {
    let Finished {
        title,
        summary,
        end,
        waits_for_you,
        question,
        thread,
        shown,
        ..
    } = finished;
    if let Some(asks) = question {
        return format_subthread_question(title, *thread, asks);
    }
    match end {
        _ if *waits_for_you => format!("Your subthread \"{title}\" needs the person. {summary}"),
        SubthreadEnd::Finished => match shown {
            Some(shown) => format!(
                "Your subthread \"{title}\" finished: {summary} It showed {}.",
                shown.title
            ),
            None => format!("Your subthread \"{title}\" finished: {summary}"),
        },
        SubthreadEnd::Stopped => format!("Your subthread \"{title}\" was stopped."),
        SubthreadEnd::Failed => {
            format!("Your subthread \"{title}\" didn't finish. {summary}")
        }
    }
}

fn format_subthread_question(title: &str, thread: ThreadId, asks: &Asks) -> String {
    let asked = format_question(asks);
    let who_answers = match asks.only_the_person {
        true => "Only the person can answer it.".to_owned(),
        false => format!(
            "The person was asked too. If you know the answer from your task or conversation, give \
             it with thread_answer: thread {thread}, question {}. Otherwise leave it for them.",
            asks.id
        ),
    };
    format!("Your subthread \"{title}\" needs the person. It asks: {asked}\n\n{who_answers}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agent_that_has_a_tool_for_its_plans_is_told_to_use_it() {
        let told = |harness| format_lost_wake_ups(&["Look again".to_owned()], harness);
        assert!(
            told(Some(Harness::ClaudeCode)).contains("Look with CronList what's still planned")
        );
        for harness in [None, Some(Harness::Codex), Some(Harness::Antigravity)] {
            let told = told(harness);
            assert!(told.contains("Look what's still planned"), "{told}");
        }
    }
}
