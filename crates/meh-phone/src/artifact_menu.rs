use meh_client::artifact_menu::{self, Action, Entry, MenuContext, MenuItem};
use meh_link::api::Index;
use meh_phone_api::{ArtifactMenuAction, ArtifactMenuItem};
use meh_proto::artifact::ArtifactSummary;

fn action_of(action: Action) -> ArtifactMenuAction {
    match action {
        Action::Ask => ArtifactMenuAction::Ask,
        Action::Pin => ArtifactMenuAction::Pin { pinned: true },
        Action::Unpin => ArtifactMenuAction::Pin { pinned: false },
        Action::MoveTo(thread) => ArtifactMenuAction::MoveTo { thread },
        Action::Archive => ArtifactMenuAction::Archive,
        Action::Restore => ArtifactMenuAction::Restore,
        Action::Rename => ArtifactMenuAction::Rename,
        Action::Settings => ArtifactMenuAction::Settings,
        Action::ShowHistory => ArtifactMenuAction::ShowHistory,
        Action::ViewSource => ArtifactMenuAction::ViewSource,
        Action::ExportHtml => ArtifactMenuAction::ExportHtml,
        Action::Reload => ArtifactMenuAction::Reload,
        Action::PauseInspection => ArtifactMenuAction::PauseInspection,
        Action::ResumeInspection => ArtifactMenuAction::ResumeInspection,
        Action::Delete => ArtifactMenuAction::Delete,
        Action::OpenExtension(extension_id) => ArtifactMenuAction::OpenExtension { extension_id },
        Action::OpenThread(thread) => ArtifactMenuAction::OpenThread { thread },
    }
}

fn item_of(its: MenuItem) -> ArtifactMenuItem {
    ArtifactMenuItem {
        name: its.name,
        icon: its.icon,
        is_destructive: its.action.is_destructive(),
        action: action_of(its.action),
    }
}

fn items_of(group: Vec<MenuItem>) -> Vec<ArtifactMenuItem> {
    group.into_iter().map(item_of).collect()
}

fn entry_of(entry: Entry) -> ArtifactMenuItem {
    match entry {
        Entry::Item(its) => item_of(its),
        Entry::Submenu { name, icon, groups } => ArtifactMenuItem {
            name: name.to_owned(),
            icon: icon.to_owned(),
            is_destructive: false,
            action: ArtifactMenuAction::Submenu {
                groups: groups.into_iter().map(items_of).collect(),
            },
        },
    }
}

pub fn of_page(
    index: &Index,
    summary: Option<&ArtifactSummary>,
    context: &MenuContext,
) -> Vec<Vec<ArtifactMenuItem>> {
    let groups = match summary {
        Some(summary) => artifact_menu::groups(index, summary, context),
        None => artifact_menu::page_groups(context),
    };
    let groups = groups.into_iter();
    groups
        .map(|group| group.into_iter().map(entry_of).collect())
        .collect()
}

pub fn of_row(
    index: &Index,
    summary: &ArtifactSummary,
    can_operate: bool,
) -> Vec<Vec<ArtifactMenuItem>> {
    let open = ArtifactMenuItem {
        name: "Open".to_owned(),
        icon: "arrow-up-right".to_owned(),
        is_destructive: false,
        action: ArtifactMenuAction::Open,
    };
    let groups = artifact_menu::row_groups(index, summary, can_operate).into_iter();
    [vec![open]]
        .into_iter()
        .chain(groups.map(items_of))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;

    fn every_action() -> [Action; 17] {
        let thread = ThreadId::made_at(1);
        [
            Action::Ask,
            Action::OpenExtension("own:share".to_owned()),
            Action::Pin,
            Action::Unpin,
            Action::Rename,
            Action::Settings,
            Action::OpenThread(thread),
            Action::MoveTo(thread),
            Action::ShowHistory,
            Action::ViewSource,
            Action::ExportHtml,
            Action::Reload,
            Action::PauseInspection,
            Action::ResumeInspection,
            Action::Archive,
            Action::Restore,
            Action::Delete,
        ]
    }

    #[test]
    fn the_phone_has_the_icon_of_each_line() {
        for action in every_action() {
            crate::tests::assert_drawing(&action.item().icon);
        }
        for icon in ["arrow-up-right", "code-xml", "arrow-right", "chevron-left"] {
            crate::tests::assert_drawing(icon);
        }
        crate::tests::assert_drawing(meh_client::icons::EXTENSIONS);
    }
}
