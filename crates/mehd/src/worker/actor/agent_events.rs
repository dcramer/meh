use meh_proto::event::EventKind;

pub(super) fn is_allowed_agent_event(kind: &EventKind) -> bool {
    match kind {
        EventKind::TurnStarted
        | EventKind::TurnFinished { .. }
        | EventKind::AgentMessage { .. }
        | EventKind::Plan { .. }
        | EventKind::Compacted
        | EventKind::Step(_)
        | EventKind::Responded(_)
        | EventKind::ContextUsed(_)
        | EventKind::Blocked(_)
        | EventKind::Background { .. }
        | EventKind::WakeUps { .. }
        | EventKind::Note {
            permission: None, ..
        }
        | EventKind::Asked { .. }
        | EventKind::Paused { .. }
        | EventKind::Unknown => true,
        EventKind::Note {
            permission: Some(_),
            ..
        }
        | EventKind::Created { .. }
        | EventKind::Renamed { .. }
        | EventKind::UserMessage { .. }
        | EventKind::Delivered { .. }
        | EventKind::MessageEdited { .. }
        | EventKind::MessageRemoved { .. }
        | EventKind::MessageHeld { .. }
        | EventKind::MessageMoved { .. }
        | EventKind::Replied { .. }
        | EventKind::Waiting(_)
        | EventKind::WaitOver { .. }
        | EventKind::Shown { .. }
        | EventKind::SignInNeeded { .. }
        | EventKind::Answered { .. }
        | EventKind::ScreenUsed { .. }
        | EventKind::QuestionWithdrawn { .. }
        | EventKind::SecretAsked(_)
        | EventKind::SecretGiven { .. }
        | EventKind::SecretDeclined { .. }
        | EventKind::SecretWithdrawn { .. }
        | EventKind::Suggested(_)
        | EventKind::SuggestionOver { .. }
        | EventKind::ThreadSplitOff { .. }
        | EventKind::SubthreadStarted { .. }
        | EventKind::SubthreadAdopted { .. }
        | EventKind::ParentChanged { .. }
        | EventKind::SubthreadFinished { .. }
        | EventKind::ThreadTold { .. }
        | EventKind::ThreadRead { .. }
        | EventKind::ThreadStopped { .. }
        | EventKind::ModelChanged { .. }
        | EventKind::HandedOff { .. }
        | EventKind::Resumed
        | EventKind::GoalSet { .. }
        | EventKind::GoalEdited { .. }
        | EventKind::GoalResumed { .. }
        | EventKind::GoalStuck { .. }
        | EventKind::GoalOver { .. }
        | EventKind::PrChanged { .. }
        | EventKind::Pinned { .. }
        | EventKind::Unread { .. }
        | EventKind::Archived { .. }
        | EventKind::Trying { .. }
        | EventKind::Noted { .. }
        | EventKind::Restored
        | EventKind::Expired
        | EventKind::MemoryChanged { .. }
        | EventKind::CheckedOut(_)
        | EventKind::Skipped(_) => false,
    }
}
