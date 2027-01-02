use super::protocol::{self as wire, BackgroundSaid, Paused, Question, Used};
use meh_proto::{
    event::{BackgroundTask, WakeUp, workflow::Workflow},
    profile::Model,
};

const MOST_AT_ONCE: usize = 200;
const MOST_LISTED: usize = 5_000;
const LONGEST_NAME: usize = 200;
const LONGEST_TEXT: usize = 10_000;
const LONGEST_TAIL: usize = 64 * 1024;
const LONGEST_PAUSE_MS: u64 = 31 * 24 * 60 * 60 * 1000;

pub type Checked<T> = Result<T, String>;

fn is_a_name(text: &str) -> bool {
    (1..=LONGEST_NAME).contains(&text.len()) && !text.contains(char::is_control)
}

fn named(what: &str, name: &str) -> Checked<()> {
    match is_a_name(name) {
        true => Ok(()),
        false => Err(format!("returned an invalid name for {what}")),
    }
}

fn fits(what: &str, text: &str) -> Checked<()> {
    match text.len() <= LONGEST_TEXT {
        true => Ok(()),
        false => Err(format!("returned too much text for {what}")),
    }
}

fn few<T>(what: &str, all: &[T]) -> Checked<()> {
    at_most(MOST_AT_ONCE, what, all)
}

pub fn at_most<T>(most: usize, what: &str, all: &[T]) -> Checked<()> {
    match all.len() <= most {
        true => Ok(()),
        false => Err(format!("named too many {what}")),
    }
}

pub fn models(all: Vec<Model>) -> Checked<Vec<Model>> {
    at_most(wire::MOST_MODELS, "models", &all).map(|()| all)
}

pub fn session(its: String) -> Checked<String> {
    named("a session", &its).map(|()| its)
}

pub fn tasks(all: Vec<BackgroundTask>) -> Checked<Vec<BackgroundTask>> {
    few("background tasks", &all)?;
    for its in &all {
        named("a background task", &its.id)?;
        fits("a background task", &its.subject)?;
    }
    Ok(all)
}

pub fn wake_ups(all: Vec<WakeUp>) -> Checked<Vec<WakeUp>> {
    few("wake-ups", &all)?;
    for its in &all {
        named("a wake-up", &its.id)?;
        fits("a wake-up", &its.text)?;
    }
    Ok(all)
}

pub fn paused(its: Paused, now_ms: u64) -> Checked<Paused> {
    if !its.window.is_empty() {
        named("what it paused for", &its.window)?;
    }
    match its.until_ms <= now_ms.saturating_add(LONGEST_PAUSE_MS) {
        true => Ok(its),
        false => Err("paused for more than a month".to_owned()),
    }
}

pub fn question(its: Question) -> Checked<Question> {
    few("choices", &its.choices)?;
    match its.pick.is_none_or(|pick| pick < its.choices.len()) {
        true => Ok(its),
        false => Err("picked a choice that its question doesn't have".to_owned()),
    }
}

pub fn used(its: Used) -> Checked<Used> {
    let is_helper = its.helper.as_deref().is_none_or(is_a_name);
    match is_helper && its.began_ms <= its.ended_ms {
        true => Ok(its),
        false => Err("measured something odd".to_owned()),
    }
}

pub fn workflow(its: wire::Workflow) -> Checked<(String, Workflow)> {
    named("a background task", &its.task)?;
    few("steps of a workflow", &its.steps)?;
    let agents = its
        .steps
        .iter()
        .map(|step| step.agents.len())
        .sum::<usize>();
    if agents > MOST_LISTED {
        return Err("named too many agents of a workflow".to_owned());
    }
    let steps = its.steps.into_iter().map(|step| (step.name, step.agents));
    Ok((its.task, Workflow::new(steps)))
}

pub fn tail(its: BackgroundSaid) -> Checked<BackgroundSaid> {
    named("a background task", &its.task)?;
    fits("a background task", &its.command)?;
    let from = its.output.len().saturating_sub(LONGEST_TAIL);
    let output = its.output[its.output.ceil_char_boundary(from)..].to_owned();
    Ok(BackgroundSaid { output, ..its })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, from_value, json};

    #[test]
    fn a_pause_is_never_longer_than_a_month() {
        let until = |until_ms: u64| {
            let its = json!({"window": "week", "until_ms": until_ms, "auto_resume": true});
            paused(from_value(its).unwrap(), 1_000)
        };
        assert!(until(0).is_ok());
        assert!(until(1_000 + LONGEST_PAUSE_MS).is_ok());
        for odd in [1_001 + LONGEST_PAUSE_MS, u64::MAX] {
            assert!(until(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn a_question_only_picks_what_it_offers() {
        let asks = |pick: Value| {
            let its = json!({"question": "q", "text": "Which?", "choices": ["a"], "pick": pick});
            question(from_value(its).unwrap())
        };
        assert!(asks(json!(0)).unwrap().blocks);
        assert!(asks(Value::Null).is_ok());
        assert!(asks(json!(1)).is_err());
    }

    #[test]
    fn only_the_end_of_an_output_is_kept() {
        let output = format!("a{}", "é".repeat(LONGEST_TAIL / 2));
        let said = json!({"task": "t1", "command": "ls", "output": output});
        let kept = tail(from_value(said).unwrap()).unwrap().output;
        assert_eq!(kept.len(), LONGEST_TAIL);
        let one_more = json!({"task": "t1", "command": "ls", "output": format!("{output}b")});
        let kept = tail(from_value(one_more).unwrap()).unwrap().output;
        assert_eq!((kept.len(), kept.ends_with("éb")), (LONGEST_TAIL - 1, true));
    }

    #[test]
    fn what_has_no_name_or_no_end_is_refused() {
        let wake_up = |id: &str| WakeUp {
            id: id.to_owned(),
            text: "Look again".to_owned(),
            at_ms: None,
        };
        assert!(wake_ups(vec![wake_up("w1")]).is_ok());
        for odd in ["", "a\nb", &"a".repeat(LONGEST_NAME + 1)] {
            assert!(wake_ups(vec![wake_up(odd)]).is_err(), "{odd:?}");
            assert!(session(odd.to_owned()).is_err(), "{odd:?}");
        }
        assert!(wake_ups(vec![wake_up("w1"); MOST_AT_ONCE + 1]).is_err());
    }
}
