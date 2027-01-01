use crate::{
    compose, icons, parent,
    sidebar::{Marks, archiving_stops, can_pin},
    spaces,
};
use meh_link::api::Index;
use meh_proto::id::ThreadId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Stop,
    Pin,
    Unpin,
    MarkRead,
    MarkUnread,
    ShowSummary,
    ShowTranscript,
    Rename,
    SetGoal,
    SpaceSettings,
    CopyLink,
    OpenInNewWindow,
    CloseTab,
    PromoteToSpace,
    Detach,
    Archive,
    Restore,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub action: Action,
    pub name: &'static str,
    pub icon: &'static str,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MenuContext {
    pub can_operate: bool,
    pub can_admin: bool,
    pub asks_to_archive: bool,
    pub is_in_tab: bool,
    pub shows_transcript: bool,
}

impl MenuContext {
    pub fn of(index: &Index, thread: ThreadId) -> Self {
        Self {
            asks_to_archive: archiving_stops(index, thread).is_some(),
            ..Self::default()
        }
    }
}

impl Action {
    pub const ALL: [Self; 18] = [
        Self::Stop,
        Self::Pin,
        Self::Unpin,
        Self::MarkRead,
        Self::MarkUnread,
        Self::ShowSummary,
        Self::ShowTranscript,
        Self::Rename,
        Self::SetGoal,
        Self::SpaceSettings,
        Self::CopyLink,
        Self::OpenInNewWindow,
        Self::CloseTab,
        Self::PromoteToSpace,
        Self::Detach,
        Self::Archive,
        Self::Restore,
        Self::Delete,
    ];

    pub fn item(self, context: MenuContext) -> MenuItem {
        let (name, icon) = match self {
            Self::Stop => ("Stop", "stop"),
            Self::Pin => ("Pin", "pin"),
            Self::Unpin => ("Unpin", "pin-off"),
            Self::MarkRead => (Marks::Read.words(), "check-check"),
            Self::MarkUnread => (Marks::Unread.words(), "circle-dot"),
            Self::ShowSummary => ("Show summary", "view-summary"),
            Self::ShowTranscript => ("Show transcript", "view-transcript"),
            Self::Rename => ("Rename", "pencil"),
            Self::SetGoal => ("Set a goal", "target"),
            Self::SpaceSettings => ("Settings", icons::SETTINGS),
            Self::CopyLink => ("Copy link", "link"),
            Self::OpenInNewWindow => ("Open in new window", "external-link"),
            Self::CloseTab => ("Close tab", "x"),
            Self::PromoteToSpace => ("Promote to Space…", icons::SPACE),
            Self::Detach => ("Make top-level", "corner-left-up"),
            Self::Archive if context.asks_to_archive => ("Archive…", "archive"),
            Self::Archive => ("Archive", "archive"),
            Self::Restore => ("Restore", "archive-restore"),
            Self::Delete => ("Delete…", "trash"),
        };
        MenuItem {
            action: self,
            name,
            icon,
        }
    }
}

pub fn groups(index: &Index, thread: ThreadId, context: MenuContext) -> Vec<Vec<MenuItem>> {
    let Some(listed) = index.threads.get(&thread) else {
        return vec![];
    };
    let summary = &listed.summary;
    let space = spaces::of_thread(index, thread);
    let is_space = listed.target.space().is_some();
    let is_subthread = parent(index, thread).is_some();
    let can_archive =
        !summary.has_expired() && space.is_none_or(|(_, its)| spaces::can_archive(index, its));
    let pin = match summary.pinned {
        true => Action::Unpin,
        false => Action::Pin,
    };
    let view = match context.shows_transcript {
        true => Action::ShowSummary,
        false => Action::ShowTranscript,
    };
    let marks = Marks::of(listed).map(|marks| match marks {
        Marks::Read => Action::MarkRead,
        Marks::Unread => Action::MarkUnread,
    });
    let away = match summary.archived {
        Some(_) => Action::Restore,
        None => Action::Archive,
    };
    let when = |is_there: bool, action: Action| is_there.then_some(action);
    let MenuContext {
        can_operate,
        can_admin,
        ..
    } = context;
    let can_rename = match is_space {
        true => can_admin,
        false => can_operate,
    };
    let can_pin = !is_space && (summary.pinned || can_pin(index, thread));
    let groups = [
        vec![
            when(can_operate && listed.status.can_stop, Action::Stop),
            when(can_operate && can_pin, pin),
            marks.filter(|_| can_operate),
            when(is_space, view),
            when(can_rename, Action::Rename),
            when(
                can_operate && compose::can_set_a_goal(index, listed),
                Action::SetGoal,
            ),
            when(is_space, Action::SpaceSettings),
        ],
        vec![
            Some(Action::CopyLink),
            Some(Action::OpenInNewWindow),
            when(context.is_in_tab, Action::CloseTab),
        ],
        vec![
            when(
                can_operate && spaces::can_promote_to_space(index, thread),
                Action::PromoteToSpace,
            ),
            when(
                can_operate && is_subthread && !summary.has_expired(),
                Action::Detach,
            ),
        ],
        vec![
            when(can_operate && can_archive, away),
            when(can_admin, Action::Delete),
        ],
    ];
    let items = |group: Vec<Option<Action>>| {
        let actions = group.into_iter().flatten();
        actions.map(|action| action.item(context)).collect()
    };
    groups.into_iter().map(items).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::event::Archived;

    fn names(bench: &Bench, thread: ThreadId) -> Vec<Vec<&'static str>> {
        let context = MenuContext {
            can_operate: true,
            can_admin: true,
            ..MenuContext::of(&bench.index, thread)
        };
        names_for(bench, thread, context)
    }

    fn names_for(bench: &Bench, thread: ThreadId, context: MenuContext) -> Vec<Vec<&'static str>> {
        let groups = groups(&bench.index, thread, context).into_iter();
        let groups = groups.map(|group| group.into_iter().map(|item| item.name).collect());
        groups.filter(|group: &Vec<_>| !group.is_empty()).collect()
    }

    const LINKS: [&str; 2] = ["Copy link", "Open in new window"];

    #[test]
    fn a_thread_offers_what_fits_its_state() {
        let mut bench = Bench::new();
        let open = bench.thread("Fix the race", |_| {});
        let below = bench.thread("Write the test", |summary| summary.parent = Some(open));
        let archived = bench.thread("Fix the login", |summary| {
            summary.pinned = true;
            summary.archived = Some(Archived::Merged);
        });
        assert_eq!(names(&bench, open)[0][..2], ["Pin", "Mark as unread"]);
        assert_eq!(names(&bench, open).last().unwrap(), &["Archive", "Delete…"]);
        assert_eq!(
            names(&bench, below),
            [
                vec!["Rename"],
                LINKS.to_vec(),
                vec!["Make top-level"],
                vec!["Archive", "Delete…"]
            ]
        );
        assert_eq!(
            names(&bench, archived),
            [
                vec!["Unpin", "Rename"],
                LINKS.to_vec(),
                vec!["Restore", "Delete…"]
            ]
        );
        bench.index.threads.get_mut(&below).unwrap().summary.pinned = true;
        assert_eq!(names(&bench, below)[0], ["Unpin", "Rename"]);
        let gone = ThreadId::made_at(9_999);
        assert!(names(&bench, gone).is_empty());
    }

    #[test]
    fn it_only_offers_what_the_device_may_do() {
        let mut bench = Bench::new();
        let (_, space) = bench.space("Home");
        let thread = bench.thread("Fix the race", |_| {});
        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.status.can_stop = true;
        let reads = MenuContext::default();
        assert_eq!(names_for(&bench, thread, reads), [LINKS.to_vec()]);
        let operates = MenuContext {
            can_operate: true,
            ..reads
        };
        let its = names_for(&bench, thread, operates).concat();
        for name in ["Stop", "Pin", "Rename", "Archive"] {
            assert!(its.contains(&name), "{name} in {its:?}");
        }
        assert!(!its.contains(&"Delete…"));
        let its = names_for(&bench, space, operates).concat();
        assert!(!its.contains(&"Rename"), "a space's name needs an admin");
    }

    #[test]
    fn a_working_thread_stops_and_asks_before_it_is_archived() {
        let mut bench = Bench::new();
        let above = bench.thread("Fix the race", |_| {});
        let working = bench.thread("Write the test", |summary| {
            summary.parent = Some(above);
        });
        let listed = bench.index.threads.get_mut(&working).unwrap();
        (listed.status.can_stop, listed.status.is_running) = (true, true);
        assert_eq!(names(&bench, working)[0][0], "Stop");
        assert_eq!(names(&bench, working).last().unwrap()[0], "Archive…");
        assert_ne!(names(&bench, above)[0][0], "Stop");
        assert_eq!(names(&bench, above).last().unwrap()[0], "Archive…");
    }

    #[test]
    fn a_space_has_its_own_actions_and_its_subthreads_are_like_any_other() {
        let mut bench = Bench::new();
        let (space, thread) = bench.space("Home");
        let below = bench.thread("Nightly check", |s| s.parent = Some(thread));
        let its = names(&bench, thread).concat();
        for name in ["Show transcript", "Rename", "Settings", "Delete…"] {
            assert!(its.contains(&name), "{name} in {its:?}");
        }
        assert!(!its.contains(&"Pin"), "a space is always at the top");
        let its = names(&bench, below).concat();
        for name in ["Rename", "Make top-level", "Archive", "Delete…"] {
            assert!(its.contains(&name), "{name} in {its:?}");
        }
        for name in ["Pin", "Show transcript", "Settings"] {
            assert!(!its.contains(&name), "{name} in {its:?}");
        }
        bench.index.spaces.get_mut(&space).unwrap().has_begun = false;
        assert_eq!(names(&bench, thread).last().unwrap(), &["Delete…"]);
    }

    #[test]
    fn only_a_tab_closes_and_the_view_says_what_it_switches_to() {
        let mut bench = Bench::new();
        let (_, thread) = bench.space("Home");
        let context = MenuContext {
            is_in_tab: true,
            shows_transcript: true,
            ..MenuContext::default()
        };
        let its = groups(&bench.index, thread, context).concat();
        let has = |name| its.iter().any(|item| item.name == name);
        assert!(has("Close tab") && has("Show summary"));
    }
}
