use meh_client::thread_menu::{self, Action, MenuContext};
use meh_link::api::Index;
use meh_phone_api::{ThreadMenuAction, ThreadMenuItem};
use meh_proto::id::ThreadId;

fn action_of(action: Action, is_space: bool) -> Option<ThreadMenuAction> {
    Some(match action {
        Action::Stop => ThreadMenuAction::Stop,
        Action::Pin => ThreadMenuAction::Pin { pinned: true },
        Action::Unpin => ThreadMenuAction::Pin { pinned: false },
        Action::MarkRead => ThreadMenuAction::MarkRead,
        Action::MarkUnread => ThreadMenuAction::MarkUnread,
        Action::Detach => ThreadMenuAction::Detach,
        Action::Restore => ThreadMenuAction::Restore,
        Action::Archive => ThreadMenuAction::Archive,
        Action::Rename if is_space => return None,
        Action::Rename => ThreadMenuAction::Rename,
        Action::SetGoal => ThreadMenuAction::SetGoal,
        Action::PromoteToSpace => ThreadMenuAction::PromoteToSpace,
        Action::ShowSummary
        | Action::ShowTranscript
        | Action::SpaceSettings
        | Action::CopyLink
        | Action::OpenInNewWindow
        | Action::CloseTab
        | Action::Delete => return None,
    })
}

pub fn groups(
    index: &Index,
    thread: ThreadId,
    asks_to_archive: bool,
    can_operate: bool,
) -> Vec<Vec<ThreadMenuItem>> {
    let context = MenuContext {
        can_operate,
        asks_to_archive,
        ..MenuContext::default()
    };
    let listed = index.threads.get(&thread);
    let is_space = listed.is_some_and(|listed| listed.target.space().is_some());
    let item = |its: thread_menu::MenuItem| {
        Some(ThreadMenuItem {
            name: its.name.to_owned(),
            icon: its.icon.to_owned(),
            action: action_of(its.action, is_space)?,
        })
    };
    let groups = thread_menu::groups(index, thread, context).into_iter();
    let groups = groups.map(|group| group.into_iter().filter_map(item).collect());
    groups.filter(|group: &Vec<_>| !group.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phone_has_the_icon_of_each_line() {
        for action in Action::ALL {
            if action_of(action, false).is_some() {
                crate::tests::assert_drawing(action.item(MenuContext::default()).icon);
            }
        }
    }
}
