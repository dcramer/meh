use crate::{
    artifact_store::{move_targets, owner_display_name},
    icons,
    views::{needs_a_newer_gateway, places},
};
use meh_link::api::{
    Index,
    artifacts::{owner_target, root_of},
    views::Inside,
};
use meh_proto::{artifact::ArtifactSummary, id::ThreadId};

const MOST_EXTENSIONS_IN_A_ROW: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Ask,
    OpenExtension(String),
    Pin,
    Unpin,
    Rename,
    Settings,
    OpenThread(ThreadId),
    MoveTo(ThreadId),
    ShowHistory,
    ViewSource,
    ExportHtml,
    Reload,
    PauseInspection,
    ResumeInspection,
    Archive,
    Restore,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub action: Action,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(MenuItem),
    Submenu {
        name: &'static str,
        icon: &'static str,
        groups: Vec<Vec<MenuItem>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inspection {
    Allowed,
    Paused,
}

#[derive(Clone, Debug, Default)]
pub struct MenuContext {
    pub can_operate: bool,
    pub can_admin: bool,
    pub open_page: Option<Inspection>,
    pub opens_thread: bool,
    pub extension_status: Vec<(String, String)>,
}

impl MenuItem {
    fn new(action: Action, name: impl Into<String>, icon: impl Into<String>) -> Self {
        Self {
            action,
            name: name.into(),
            icon: icon.into(),
        }
    }
}

impl Action {
    pub fn item(self) -> MenuItem {
        let (name, icon) = match &self {
            Self::Ask => ("Ask about this", "message-square"),
            Self::OpenExtension(_) => ("Extension", "globe"),
            Self::Pin => ("Pin", "pin"),
            Self::Unpin => ("Unpin", "pin-off"),
            Self::Rename => ("Rename", "pencil"),
            Self::Settings => ("Settings", icons::SETTINGS),
            Self::OpenThread(_) => ("Open thread", "corner-left-up"),
            Self::MoveTo(_) => ("Move", "arrow-right"),
            Self::ShowHistory => ("Version history…", "rotate-ccw-clock"),
            Self::ViewSource => ("View source", "code-xml"),
            Self::ExportHtml => ("Export HTML…", "download"),
            Self::Reload => ("Reload", "refresh-cw"),
            Self::PauseInspection => ("Pause inspection", "eye-off"),
            Self::ResumeInspection => ("Resume inspection", "eye"),
            Self::Archive => ("Archive", "archive"),
            Self::Restore => ("Restore", "archive-restore"),
            Self::Delete => ("Delete…", "trash"),
        };
        MenuItem::new(self, name, icon)
    }

    pub fn is_destructive(&self) -> bool {
        matches!(self, Self::Delete)
    }
}

pub fn pin_action(index: &Index, summary: &ArtifactSummary) -> Option<Action> {
    let is_pinned = index.state.artifacts_pinned.get(&summary.id) == Some(&true);
    match is_pinned {
        true => Some(Action::Unpin),
        false => summary.archived_at_ms.is_none().then_some(Action::Pin),
    }
}

fn archive_action(summary: &ArtifactSummary) -> Action {
    match summary.archived_at_ms {
        Some(_) => Action::Restore,
        None => Action::Archive,
    }
}

fn extension_items(index: &Index, context: &MenuContext) -> Vec<MenuItem> {
    if needs_a_newer_gateway(index) {
        return vec![];
    }
    let item = |place: &meh_link::api::views::Place| {
        let status = context.extension_status.iter();
        let status = status.filter(|(_, says)| !says.is_empty());
        let status = status.into_iter().find(|(its, _)| *its == place.extension);
        let name = status.map_or(&place.name, |(_, says)| says);
        let icon = match place.icon.as_str() {
            "" => "globe",
            icon => icon,
        };
        MenuItem::new(Action::OpenExtension(place.extension.clone()), name, icon)
    };
    places(index, Inside::Artifact).map(item).collect()
}

fn extension_entries(index: &Index, context: &MenuContext) -> Vec<Entry> {
    let items = extension_items(index, context);
    if items.len() <= MOST_EXTENSIONS_IN_A_ROW {
        return items.into_iter().map(Entry::Item).collect();
    }
    vec![Entry::Submenu {
        name: "Extensions",
        icon: icons::EXTENSIONS,
        groups: vec![items],
    }]
}

fn move_entry(index: &Index, summary: &ArtifactSummary) -> Option<Entry> {
    let mut targets = move_targets(index, summary);
    if targets.len() == 1 {
        let only = targets.remove(0);
        let name = only.move_label();
        let item = MenuItem::new(Action::MoveTo(only.thread), name, only.icon);
        return Some(Entry::Item(item));
    }
    let item = |its: crate::artifact_store::MoveArtifactTarget| {
        MenuItem::new(Action::MoveTo(its.thread), its.name, its.icon)
    };
    let items: Vec<_> = targets.into_iter().map(item).collect();
    (!items.is_empty()).then_some(Entry::Submenu {
        name: "Move to",
        icon: "arrow-right",
        groups: vec![items],
    })
}

fn thread_entry(index: &Index, summary: &ArtifactSummary) -> Option<Entry> {
    let owner = root_of(index, summary.owner);
    owner_target(index, owner)?;
    index.threads.get(&owner)?;
    let action = Action::OpenThread(owner);
    let name = format!("Open {}", owner_display_name(index, owner));
    Some(Entry::Item(MenuItem::new(action, name, "corner-left-up")))
}

fn inspect_entry(context: &MenuContext) -> Entry {
    let files = [Action::ShowHistory, Action::ViewSource, Action::ExportHtml];
    let page = context.open_page.map(|inspection| {
        let inspection = match inspection {
            Inspection::Allowed => Action::PauseInspection,
            Inspection::Paused => Action::ResumeInspection,
        };
        vec![Action::Reload.item(), inspection.item()]
    });
    let files = files.into_iter().map(Action::item).collect();
    Entry::Submenu {
        name: "Inspect",
        icon: "code-xml",
        groups: [Some(files), page].into_iter().flatten().collect(),
    }
}

pub fn page_groups(context: &MenuContext) -> Vec<Vec<Entry>> {
    vec![vec![inspect_entry(context)]]
}

pub fn groups(index: &Index, summary: &ArtifactSummary, context: &MenuContext) -> Vec<Vec<Entry>> {
    let item = |is_there: bool, action: Option<Action>| {
        let action = action.filter(|_| is_there);
        action.map(|action| Entry::Item(action.item()))
    };
    let can_operate = context.can_operate;
    let pin = pin_action(index, summary);
    let first = item(can_operate, Some(Action::Ask));
    let middle = extension_entries(index, context);
    let last = [
        item(can_operate, pin),
        item(can_operate, Some(Action::Rename)),
        item(can_operate, Some(Action::Settings)),
    ];
    let thread = context.opens_thread.then(|| thread_entry(index, summary));
    let moves = can_operate.then(|| move_entry(index, summary));
    let groups: [Vec<Entry>; 3] = [
        first
            .into_iter()
            .chain(middle)
            .chain(last.into_iter().flatten())
            .collect(),
        [
            thread.flatten(),
            moves.flatten(),
            Some(inspect_entry(context)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        [
            item(can_operate, Some(archive_action(summary))),
            item(context.can_admin, Some(Action::Delete)),
        ]
        .into_iter()
        .flatten()
        .collect(),
    ];
    let has_any = |group: &Vec<Entry>| !group.is_empty();
    groups.into_iter().filter(has_any).collect()
}

pub fn row_groups(
    index: &Index,
    summary: &ArtifactSummary,
    can_operate: bool,
) -> Vec<Vec<MenuItem>> {
    if !can_operate {
        return vec![];
    }
    let pin = pin_action(index, summary);
    let first = pin.into_iter().chain([Action::Rename, Action::Settings]);
    vec![
        first.map(Action::item).collect(),
        vec![archive_action(summary).item()],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::api::views::Place;
    use meh_proto::{artifact::ArtifactKind, id::ArtifactId};

    fn artifact(bench: &mut Bench, owner: ThreadId) -> ArtifactId {
        let id = ArtifactId::made_at(77_001);
        let summary = ArtifactSummary {
            id,
            kind: ArtifactKind::Widget,
            owner,
            owner_device: None,
            ownership_generation: 0,
            name: "Status Board".to_owned(),
            icon: None,
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 0,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 1,
            archived_at_ms: None,
        };
        bench.index.artifacts.insert(id, summary);
        id
    }

    fn extension(bench: &mut Bench, name: &str) {
        let place = Place {
            extension: format!("own:{name}"),
            page: None,
            inside: Inside::Artifact,
            name: name.to_owned(),
            icon: String::new(),
            picture: None,
            from: "v1".to_owned(),
            opens: vec![],
        };
        bench.index.views.get_or_insert_with(Vec::new).push(place);
    }

    fn admin() -> MenuContext {
        MenuContext {
            can_operate: true,
            can_admin: true,
            ..MenuContext::default()
        }
    }

    fn name_of(entry: &Entry) -> &str {
        match entry {
            Entry::Item(item) => &item.name,
            Entry::Submenu { name, .. } => name,
        }
    }

    fn names(bench: &Bench, id: ArtifactId, context: &MenuContext) -> Vec<Vec<String>> {
        let summary = &bench.index.artifacts[&id];
        let groups = groups(&bench.index, summary, context).into_iter();
        let names = |group: Vec<Entry>| group.iter().map(|its| name_of(its).to_owned()).collect();
        groups.map(names).collect()
    }

    fn inside(bench: &Bench, id: ArtifactId, context: &MenuContext, of: &str) -> Vec<Vec<String>> {
        let summary = &bench.index.artifacts[&id];
        let entries = groups(&bench.index, summary, context).concat();
        let entry = entries.into_iter().find(|entry| name_of(entry) == of);
        let Some(Entry::Submenu { groups, .. }) = entry else {
            panic!("no submenu {of}");
        };
        let names = |group: Vec<MenuItem>| group.into_iter().map(|its| its.name).collect();
        groups.into_iter().map(names).collect()
    }

    #[test]
    fn a_menu_has_what_fits_the_artifact() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let id = artifact(&mut bench, thread);
        assert_eq!(
            names(&bench, id, &admin()),
            [
                vec!["Ask about this", "Pin", "Rename", "Settings"],
                vec!["Inspect"],
                vec!["Archive", "Delete…"]
            ]
        );
        bench.index.state.artifacts_pinned.insert(id, true);
        assert_eq!(names(&bench, id, &admin())[0][1], "Unpin");
        bench.index.state.artifacts_pinned.remove(&id);
        let summary = bench.index.artifacts.get_mut(&id).unwrap();
        summary.archived_at_ms = Some(1);
        assert_eq!(
            names(&bench, id, &admin()),
            [
                vec!["Ask about this", "Rename", "Settings"],
                vec!["Inspect"],
                vec!["Restore", "Delete…"]
            ]
        );
    }

    #[test]
    fn it_only_offers_what_the_device_may_do() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        bench.thread("Write the test", |_| {});
        let id = artifact(&mut bench, thread);
        let reads = MenuContext::default();
        assert_eq!(names(&bench, id, &reads), [vec!["Inspect"]]);
        let operates = MenuContext {
            can_operate: true,
            ..MenuContext::default()
        };
        let its = names(&bench, id, &operates).concat();
        assert!(its.iter().any(|name| name == "Archive"));
        assert!(its.iter().all(|name| name != "Delete…"));
        let summary = &bench.index.artifacts[&id];
        assert!(row_groups(&bench.index, summary, false).is_empty());
        let row = row_groups(&bench.index, summary, true).concat();
        let row: Vec<_> = row.iter().map(|its| its.name.as_str()).collect();
        assert_eq!(row, ["Pin", "Rename", "Settings", "Archive"]);
    }

    #[test]
    fn one_place_to_move_to_is_a_line_and_several_are_a_submenu() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let id = artifact(&mut bench, thread);
        bench.thread("Write the test", |_| {});
        assert_eq!(
            names(&bench, id, &admin())[1],
            ["Move to Write the test", "Inspect"]
        );
        bench.thread("Fix the login", |_| {});
        assert_eq!(names(&bench, id, &admin())[1], ["Move to", "Inspect"]);
        assert_eq!(inside(&bench, id, &admin(), "Move to")[0].len(), 2);
    }

    #[test]
    fn an_open_page_can_be_reloaded_and_its_inspection_paused() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let id = artifact(&mut bench, thread);
        assert_eq!(
            inside(&bench, id, &admin(), "Inspect"),
            [vec!["Version history…", "View source", "Export HTML…"]]
        );
        let open = |inspection| MenuContext {
            open_page: Some(inspection),
            opens_thread: true,
            ..admin()
        };
        let page = |inspection| inside(&bench, id, &open(inspection), "Inspect").remove(1);
        assert_eq!(page(Inspection::Allowed), ["Reload", "Pause inspection"]);
        assert_eq!(page(Inspection::Paused), ["Reload", "Resume inspection"]);
        let its = names(&bench, id, &open(Inspection::Allowed));
        assert_eq!(its[1][0], "Open Fix the race");
    }

    #[test]
    fn extensions_name_their_lines_and_several_share_a_submenu() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let id = artifact(&mut bench, thread);
        extension(&mut bench, "Share publicly");
        assert_eq!(names(&bench, id, &admin())[0][1], "Share publicly");
        let shared = MenuContext {
            extension_status: vec![("own:Share publicly".to_owned(), "Shared".to_owned())],
            ..admin()
        };
        assert_eq!(names(&bench, id, &shared)[0][1], "Shared");
        extension(&mut bench, "Print");
        extension(&mut bench, "Translate");
        assert_eq!(names(&bench, id, &admin())[0][1], "Extensions");
        assert_eq!(inside(&bench, id, &admin(), "Extensions")[0].len(), 3);
    }
}
