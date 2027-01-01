use crate::commands::ArtifactDoes;
use meh_client::artifact_menu::{self, Action, Entry, MenuContext, MenuItem};
use meh_link::api::Index;
use meh_proto::{artifact::ArtifactSummary, id::ThreadId};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Opens {
    Artifact,
    Ask,
    Rename,
    History,
    Source,
    Export,
    Reload,
    PauseInspection,
    ResumeInspection,
    Delete,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Command(ArtifactDoes),
    Opens(Opens),
    Extension(String),
    Thread(ThreadId),
    Inside(Vec<Vec<Item>>),
}

#[derive(Debug, Serialize)]
pub struct Item {
    name: String,
    icon: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    danger: bool,
    #[serde(flatten)]
    step: Step,
}

fn step_of(action: Action) -> Step {
    match action {
        Action::Pin => Step::Command(ArtifactDoes::Pin { pinned: true }),
        Action::Unpin => Step::Command(ArtifactDoes::Pin { pinned: false }),
        Action::MoveTo(thread) => Step::Command(ArtifactDoes::Move { thread }),
        Action::Archive => Step::Command(ArtifactDoes::Archive),
        Action::Restore => Step::Command(ArtifactDoes::Restore),
        Action::Ask => Step::Opens(Opens::Ask),
        Action::Rename => Step::Opens(Opens::Rename),
        Action::ShowHistory => Step::Opens(Opens::History),
        Action::ViewSource => Step::Opens(Opens::Source),
        Action::ExportHtml => Step::Opens(Opens::Export),
        Action::Reload => Step::Opens(Opens::Reload),
        Action::PauseInspection => Step::Opens(Opens::PauseInspection),
        Action::ResumeInspection => Step::Opens(Opens::ResumeInspection),
        Action::Delete => Step::Opens(Opens::Delete),
        Action::OpenExtension(extension) => Step::Extension(extension),
        Action::OpenThread(thread) => Step::Thread(thread),
    }
}

fn item_of(its: MenuItem) -> Item {
    Item {
        name: its.name,
        icon: its.icon,
        danger: its.action.is_destructive(),
        step: step_of(its.action),
    }
}

fn items_of(group: Vec<MenuItem>) -> Vec<Item> {
    group.into_iter().map(item_of).collect()
}

fn entry_of(entry: Entry) -> Item {
    match entry {
        Entry::Item(its) => item_of(its),
        Entry::Submenu { name, icon, groups } => Item {
            name: name.to_owned(),
            icon: icon.to_owned(),
            danger: false,
            step: Step::Inside(groups.into_iter().map(items_of).collect()),
        },
    }
}

pub fn of_page(
    index: &Index,
    summary: Option<&ArtifactSummary>,
    context: &MenuContext,
) -> Vec<Vec<Item>> {
    let groups = match summary {
        Some(summary) => artifact_menu::groups(index, summary, context),
        None => artifact_menu::page_groups(context),
    };
    let groups = groups.into_iter();
    groups
        .map(|group| group.into_iter().map(entry_of).collect())
        .collect()
}

pub fn of_row(index: &Index, summary: &ArtifactSummary, can_operate: bool) -> Vec<Vec<Item>> {
    let open = Item {
        name: "Open".to_owned(),
        icon: "arrow-up-right".to_owned(),
        danger: false,
        step: Step::Opens(Opens::Artifact),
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
    use serde_json::json;
    use std::path::Path;

    fn every_action() -> [Action; 16] {
        let thread = ThreadId::made_at(1);
        [
            Action::Ask,
            Action::OpenExtension("own:share".to_owned()),
            Action::Pin,
            Action::Unpin,
            Action::Rename,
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
    fn a_line_is_a_command_the_app_sends_back_or_a_step_it_takes() {
        let thread = ThreadId::made_at(1);
        let moves = json!(item_of(Action::MoveTo(thread).item()));
        let command = json!({"do": "move", "thread": thread});
        assert_eq!(moves["command"], command);
        let read = serde_json::from_value::<ArtifactDoes>(command);
        assert!(matches!(read, Ok(ArtifactDoes::Move { .. })));
        let delete = json!(item_of(Action::Delete.item()));
        assert_eq!(delete["opens"], "delete");
        assert_eq!(delete["danger"], true);
        let share = json!(item_of(Action::OpenExtension("own:share".into()).item()));
        assert_eq!(share["extension"], "own:share");
        let submenu = Entry::Submenu {
            name: "Inspect",
            icon: "code-xml",
            groups: vec![vec![Action::Reload.item()]],
        };
        assert_eq!(
            json!(entry_of(submenu)),
            json!({
                "name": "Inspect",
                "icon": "code-xml",
                "inside": [[{"name": "Reload", "icon": "refresh-cw", "opens": "reload"}]],
            })
        );
    }

    #[test]
    fn both_apps_take_each_step() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
        let takes = |file: &str, opens: Opens| {
            let source = std::fs::read_to_string(root.join(file)).unwrap();
            let name = json!(opens).to_string();
            assert!(source.contains(&name), "{file} doesn't take {name}");
        };
        let kotlin = "android/app/src/main/java/tools/meh/phone";
        for page in [
            "ios/Meh/Panel/ArtifactPage.swift",
            &format!("{kotlin}/Panel/ArtifactPage.kt"),
        ] {
            for action in every_action() {
                if let Step::Opens(opens) = step_of(action) {
                    takes(page, opens);
                }
            }
        }
        for sidebar in ["ios/Meh/Sidebar.swift", &format!("{kotlin}/Sidebar.kt")] {
            for opens in [Opens::Artifact, Opens::Rename] {
                takes(sidebar, opens);
            }
        }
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
