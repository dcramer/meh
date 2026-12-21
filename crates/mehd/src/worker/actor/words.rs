use super::question::Unanswered;
use crate::{
    harness::on_device,
    store::inbox::{Body, GoesOn, Item},
    worker::offers,
};
use meh_link::api::Finished;
use meh_proto::{
    event::{CutOff, Sender, SubthreadEnd},
    profile::Harness,
    words,
};

const EMPTIED: &str = "This chat was archived so long ago that meh deleted what was in \
its folder. The folder is there again, but it's empty.";
pub(super) const MAY_BE_KNOWN: &str =
    "(You may already have heard this. Look before you do it again.)";

impl Item {
    pub(super) fn words(&self, harness: Option<Harness>) -> String {
        match &self.body {
            Body::Over { finished, work } => {
                let work = work.iter().map(|work| format!("\n{work}"));
                format!("{}{}", news_of(finished), work.collect::<String>())
            }
            Body::WaitOver { detail, .. } => detail.clone(),
            Body::WaitCancelled { text } => {
                format!("The person doesn't want you to wait for {text} anymore.")
            }
            Body::Message { .. } | Body::Past { .. } => String::new(),
            Body::Answer {
                asked,
                offer,
                answer,
                ..
            } => match offer {
                Some(offer) => offers::answered(offer, answer),
                None => format!("The person answered your question \"{asked}\": {answer}"),
            },
            Body::PullRequest(news) => news.words(),
            Body::GoOn { why, steps } => how_to_go_on(*why, steps),
            Body::Lost {
                by,
                background,
                plans,
            } => {
                let ran = (!background.is_empty()).then(|| what_ran(*by, background));
                let planned = plans
                    .as_deref()
                    .map(|plans| no_longer_planned(plans, harness));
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
    pub(super) fn for_the_person(&self) -> Option<&str> {
        match self {
            Self::WaitOver { note, .. } => Some(note),
            Self::PullRequest(news) => Some(&news.news),
            Self::Over { .. }
            | Self::WaitCancelled { .. }
            | Self::Message { .. }
            | Self::Answer { .. }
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
            Self::Message { from, .. } => from.as_ref(),
            Self::Over { .. }
            | Self::WaitOver { .. }
            | Self::WaitCancelled { .. }
            | Self::Answer { .. }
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

pub(super) fn withdrawn(question: &Unanswered) -> String {
    let why = match question.was_shown {
        true => "This message came without an answer to it",
        false => "The person wrote this message before they could see it",
    };
    match &question.offer {
        Some(offer) => format!(
            "Your offer to start \"{}\" in its own thread is withdrawn. {why}. If it's still a \
             task of its own, call thread_offer again.",
            offer.title
        ),
        None => format!(
            "Your question \"{}\" is withdrawn. {why}. If you still need an answer, ask again.",
            question.text
        ),
    }
}

fn how_to_go_on(why: GoesOn, steps: &[String]) -> String {
    let (what_happened, what_ran) = match why {
        GoesOn::LimitIsOver => return go_on_after("Your usage limit has reset."),
        GoesOn::LimitMayBeOver => return go_on_after("Your usage limit may have reset."),
        GoesOn::SignedIn => return go_on_after("You're signed in again."),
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

fn go_on_after(what: &str) -> String {
    format!("{what} Carry on where you left off.")
}

fn what_ran(by: CutOff, tasks: &[String]) -> String {
    let when = match by {
        CutOff::Agent => "you stopped unexpectedly",
        CutOff::Meh | CutOff::Unknown => "meh restarted",
    };
    format!(
        "This ran in the background and stopped when {when}: {}. Start it again if you still need \
         it.",
        words::all(tasks)
    )
}

fn no_longer_planned(plans: &[String], harness: Option<Harness>) -> String {
    let texts: Vec<_> = plans.iter().map(|text| format!("\"{text}\"")).collect();
    let what = if texts.is_empty() {
        String::new()
    } else {
        format!(": {}", words::all(&texts))
    };
    let with = harness.and_then(|of| on_device(of).shows_plans_with());
    let with = with.map(|tool| format!(" with {tool}")).unwrap_or_default();
    format!(
        "You had planned to go on by yourself later{what}. You were stopped since, so that may be \
         gone. Look{with} what's still planned, and plan again what you still need."
    )
}

pub(super) fn news_of(finished: &Finished) -> String {
    let Finished {
        title,
        summary,
        end,
        waits_for_you,
        ..
    } = finished;
    match end {
        _ if *waits_for_you => format!("Your subthread \"{title}\" needs the person. {summary}"),
        SubthreadEnd::Finished => format!("Your subthread \"{title}\" finished: {summary}"),
        SubthreadEnd::Stopped => format!("Your subthread \"{title}\" was stopped."),
        SubthreadEnd::Failed => {
            format!("Your subthread \"{title}\" didn't finish. {summary}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_agent_that_has_a_tool_for_its_plans_is_told_to_use_it() {
        let told = |harness| no_longer_planned(&["Look again".to_owned()], harness);
        assert!(
            told(Some(Harness::ClaudeCode)).contains("Look with CronList what's still planned")
        );
        for harness in [None, Some(Harness::Codex), Some(Harness::Antigravity)] {
            let told = told(harness);
            assert!(told.contains("Look what's still planned"), "{told}");
        }
    }
}
