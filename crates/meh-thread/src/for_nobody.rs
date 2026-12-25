use meh_proto::{
    content::Block,
    event::{Event, EventKind, WaitEnd},
};

pub const NOTHING_FOR_YOU: &str = "Nothing for you.";
pub const NOBODY_ASKED: &str = "The person didn't ask for this turn. If there's nothing in it for them, \
     end with only \"Nothing for you.\"";

#[must_use]
pub fn had_nothing_for_you(turn: &[Event]) -> bool {
    let mut answer = None;
    let (mut has_begun, mut has_news) = (false, false);
    for event in turn {
        match &event.kind {
            EventKind::UserMessage { queued: false, .. }
            | EventKind::Delivered { .. }
            | EventKind::Asked { .. }
            | EventKind::Answered { queued: false, .. }
            | EventKind::SecretAsked(_)
            | EventKind::SecretGiven { .. }
            | EventKind::SecretDeclined { .. }
            | EventKind::GoalStuck { .. }
            | EventKind::GoalOver { .. }
            | EventKind::Replied { .. } => return false,
            EventKind::AgentMessage { content, .. } => answer = Some(content),
            EventKind::TurnStarted => has_begun = true,
            kind => has_news |= !has_begun && is_news(kind),
        }
    }
    answer.map_or(has_news, |content| says_nothing(content))
}

fn is_news(kind: &EventKind) -> bool {
    match kind {
        EventKind::WaitOver { end, .. } => *end != WaitEnd::Cancelled,
        EventKind::PrChanged { note, .. } => !note.is_empty(),
        EventKind::SubthreadFinished { .. } => true,
        _ => false,
    }
}

fn says_nothing(content: &[Block]) -> bool {
    let letters = |text: &str| {
        let text = text.trim_matches(|c: char| !c.is_alphanumeric());
        text.to_lowercase()
    };
    match content {
        [Block::Text { text }] => letters(text) == letters(NOTHING_FOR_YOU),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
