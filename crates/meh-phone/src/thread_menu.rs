use crate::commands::Does;
use meh_client::thread_menu::{self, Action, MenuContext};
use meh_link::api::Index;
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Opens {
    Archive,
    Rename,
    SetGoal,
    SpaceForm,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Command(Does),
    Opens(Opens),
}

#[derive(Debug, Serialize)]
pub struct Item {
    name: &'static str,
    icon: &'static str,
    #[serde(flatten)]
    step: Step,
}

fn step_of(action: Action, is_space: bool) -> Option<Step> {
    let step = match action {
        Action::Stop => Step::Command(Does::Stop),
        Action::Pin => Step::Command(Does::Pin { pinned: true }),
        Action::Unpin => Step::Command(Does::Pin { pinned: false }),
        Action::MarkRead => Step::Command(Does::Read),
        Action::MarkUnread => Step::Command(Does::Unread),
        Action::Detach => Step::Command(Does::Detach),
        Action::Restore => Step::Command(Does::Restore),
        Action::Archive => Step::Opens(Opens::Archive),
        Action::Rename if is_space => return None,
        Action::Rename => Step::Opens(Opens::Rename),
        Action::SetGoal => Step::Opens(Opens::SetGoal),
        Action::PromoteToSpace => Step::Opens(Opens::SpaceForm),
        Action::ShowSummary
        | Action::ShowTranscript
        | Action::SpaceSettings
        | Action::CopyLink
        | Action::OpenInNewWindow
        | Action::CloseTab
        | Action::Delete => return None,
    };
    Some(step)
}

pub fn groups(
    index: &Index,
    thread: ThreadId,
    asks_to_archive: bool,
    can_operate: bool,
) -> Vec<Vec<Item>> {
    let context = MenuContext {
        can_operate,
        asks_to_archive,
        ..MenuContext::default()
    };
    let listed = index.threads.get(&thread);
    let is_space = listed.is_some_and(|listed| listed.target.space().is_some());
    let item = |its: thread_menu::MenuItem| {
        Some(Item {
            name: its.name,
            icon: its.icon,
            step: step_of(its.action, is_space)?,
        })
    };
    let groups = thread_menu::groups(index, thread, context).into_iter();
    let groups = groups.map(|group| group.into_iter().filter_map(item).collect());
    groups.filter(|group: &Vec<_>| !group.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn a_line_is_a_command_the_app_sends_back_or_a_step_it_opens() {
        let item = |step| Item {
            name: "Pin",
            icon: "pin",
            step,
        };
        let pin = json!(item(Step::Command(Does::Pin { pinned: true })));
        let command = json!({"do": "pin", "pinned": true});
        assert_eq!(
            pin,
            json!({"name": "Pin", "icon": "pin", "command": command})
        );
        let read = serde_json::from_value::<Does>(command);
        assert!(matches!(read, Ok(Does::Pin { pinned: true })));
        assert_eq!(
            json!(item(Step::Opens(Opens::SetGoal)))["opens"],
            "set_goal"
        );
    }

    #[test]
    fn both_apps_open_each_step() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
        let menus = [
            "ios/Meh/ThreadMenu.swift",
            "android/app/src/main/java/tools/meh/phone/ThreadMenu.kt",
        ];
        for menu in menus {
            let source = std::fs::read_to_string(root.join(menu)).unwrap();
            for opens in [
                Opens::Archive,
                Opens::Rename,
                Opens::SetGoal,
                Opens::SpaceForm,
            ] {
                let name = json!(opens).to_string();
                assert!(source.contains(&name), "{menu} doesn't open {name}");
            }
        }
    }

    #[test]
    fn the_phone_has_the_icon_of_each_line() {
        for action in Action::ALL {
            if step_of(action, false).is_some() {
                crate::tests::assert_drawing(action.item(MenuContext::default()).icon);
            }
        }
    }
}
