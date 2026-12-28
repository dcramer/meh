use meh_proto::event::{Event, EventKind, WaitEnd};

#[must_use]
pub fn is_quiet_turn(turn: &[Event], is_wake_up: bool, still_waiting: bool) -> bool {
    let (mut has_answer, mut has_begun, mut has_news) = (false, false, false);
    for event in turn {
        if involves_a_person(&event.kind) {
            return false;
        }
        match &event.kind {
            EventKind::AgentMessage { .. } => has_answer = true,
            EventKind::TurnStarted => has_begun = true,
            kind => has_news |= !has_begun && is_news(kind),
        }
    }
    (has_news || is_wake_up) && (still_waiting || !has_answer)
}

fn involves_a_person(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::UserMessage { queued: false, .. }
            | EventKind::Delivered { .. }
            | EventKind::Asked { .. }
            | EventKind::Answered {
                queued: false,
                from: None,
                ..
            }
            | EventKind::SecretAsked(_)
            | EventKind::SecretGiven { .. }
            | EventKind::SecretDeclined { .. }
            | EventKind::GoalEdited { .. }
            | EventKind::GoalResumed { .. }
            | EventKind::GoalStuck { .. }
            | EventKind::GoalOver { .. }
            | EventKind::Replied { .. }
            | EventKind::Shown { .. }
            | EventKind::Suggested(_)
            | EventKind::ThreadSplitOff { .. }
    )
}

fn is_news(kind: &EventKind) -> bool {
    match kind {
        EventKind::WaitOver { end, .. } => *end != WaitEnd::Cancelled,
        EventKind::PrChanged { note, .. } => !note.is_empty(),
        EventKind::SubthreadFinished { .. } => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
