use meh_link::shared::{Op, State};

pub(super) fn is_fixed(op: &Op, state: &State) -> bool {
    match op {
        Op::ProjectForChats { .. } => true,
        Op::Project { id, .. }
        | Op::ProjectGone { id }
        | Op::ProjectRemote { id, .. }
        | Op::ProjectGroup { id, .. }
        | Op::ProjectSetup { id, .. }
        | Op::ProjectLimits { id, .. }
        | Op::ProjectServer { id, .. } => state.is_for_chats(*id),
        _ => false,
    }
}
