use super::{SidebarInputs, SidebarMenu, row_drag::make_row_drag};
use crate::{
    app_state::{AppState, Status},
    notifications::active_updates,
    shell::{At, ConnectionStatus},
    tab_drag::{DraggedTab, DropTarget, make_artifact_drag},
};
use gpui_kit::{SharedString, WindowId};
use meh_client::{
    active_updates::Mark,
    automations,
    extensions::Listed,
    notifications,
    sidebar::{self, Group, Hidden, Page, Row, Section, Showing, SidebarArtifact, SidebarDrop},
    spaces,
};
use meh_link::api::{Index, Scope};
use meh_proto::{
    artifact::ArtifactSummary,
    id::{ArtifactId, ThreadId},
    thread::State,
};

#[derive(PartialEq)]
pub(crate) struct SidebarContent {
    pub body: Body,
    pub needs_you: bool,
    pub is_new_thread: bool,
    pub connection: Option<ConnectionStatus>,
    pub shows_trouble: bool,
    pub footer: Footer,
    icons_rev: u64,
}

#[derive(PartialEq)]
pub(crate) enum Body {
    Settings(Vec<SettingsPage>),
    Threads(Threads),
}

#[derive(PartialEq)]
pub(crate) struct SettingsPage {
    pub page: Page,
    pub is_open: bool,
    pub needs_you: bool,
}

#[derive(PartialEq)]
pub(crate) struct Threads {
    pub new_action: Option<NewAction>,
    pub automations: Option<Automations>,
    pub has_no_projects: bool,
    pub can_add_a_first_project: bool,
    pub pages: Vec<PinnedPage>,
    pub artifacts: Vec<PinnedArtifact>,
    pub are_pins_lit: bool,
    pub takes_a_dragged_artifact: bool,
    pub takes_a_first_pin: bool,
    pub is_pin_slot_lit: bool,
    pub sections: Vec<SectionContent>,
    pub is_live: bool,
}

#[derive(PartialEq)]
pub(crate) struct NewAction {
    pub is_open: bool,
    pub has_menu: bool,
    pub is_menu_open: bool,
}

#[derive(PartialEq)]
pub(crate) struct Automations {
    pub is_open: bool,
    pub unreviewed: usize,
    pub needs_attention: bool,
}

#[derive(PartialEq)]
pub(crate) struct PinnedPage {
    pub page: Listed,
    pub is_open: bool,
}

#[derive(PartialEq)]
pub(crate) struct PinnedArtifact {
    pub id: ArtifactId,
    pub name: String,
    pub icon: Option<String>,
    pub is_open: bool,
    pub drag: Option<DraggedTab>,
}

#[derive(PartialEq)]
pub(crate) struct SectionContent {
    pub group: Group,
    pub name: String,
    pub is_folded: bool,
    pub hides: Option<Hidden>,
    pub rows: Vec<RowContent>,
    pub is_drop_lit: bool,
    pub has_line_below: bool,
}

#[derive(PartialEq)]
pub(crate) struct RowContent {
    pub row: Row,
    pub is_selected: bool,
    pub is_lit: bool,
    pub is_drop_lit: bool,
    pub is_drop_target: bool,
    pub has_line_above: bool,
    pub has_menu: bool,
    pub is_artifact_list_open: bool,
    pub are_artifacts_active: bool,
    pub artifacts: Option<Vec<ArtifactRow>>,
    pub is_dragged: bool,
    pub drag: Option<DraggedTab>,
}

#[derive(PartialEq)]
pub(crate) struct ArtifactRow {
    pub artifact: SidebarArtifact,
    pub highlight: SidebarArtifactHighlight,
    pub drag: Option<DraggedTab>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarArtifactHighlight {
    None,
    Split,
    Main,
}

#[derive(PartialEq)]
pub(crate) struct Footer {
    pub devices: usize,
    pub is_devices_open: bool,
    pub is_settings_open: bool,
    pub is_activity_open: bool,
    pub inbox: Inbox,
}

#[derive(PartialEq)]
pub(crate) struct Inbox {
    pub news: Option<State>,
    pub updating: Option<Mark>,
    pub is_open: bool,
}

pub(super) struct Source<'a> {
    pub hub: &'a AppState,
    pub inputs: &'a SidebarInputs,
    pub showing: &'a Showing,
    pub window: WindowId,
}

impl Source<'_> {
    pub fn content(&self) -> SidebarContent {
        let index = &self.hub.index;
        let body = match self.inputs.at.page() {
            Some(_) => Body::Settings(self.settings()),
            None => Body::Threads(self.threads()),
        };
        SidebarContent {
            body,
            needs_you: sidebar::need_you(index, None).is_some(),
            is_new_thread: self.is_new_thread(),
            connection: ConnectionStatus::of(self.hub, self.inputs.at),
            shows_trouble: self.inputs.shows_trouble,
            footer: self.footer(),
            icons_rev: self.hub.icons_rev(),
        }
    }

    pub fn sections(&self) -> Vec<Section> {
        sidebar::sections(&self.hub.index, self.showing, meh_client::now_ms())
    }

    fn is_at(&self, at: At) -> bool {
        self.inputs.at == at && !self.inputs.shows_trouble
    }

    fn is_new_thread(&self) -> bool {
        matches!(self.inputs.at, At::New(_)) && !self.inputs.shows_trouble
    }

    fn has_menu(&self, menu: SidebarMenu) -> bool {
        self.inputs.open_menu == Some(menu)
    }

    fn settings(&self) -> Vec<SettingsPage> {
        let open = self.inputs.at.page();
        let pages = Page::ALL.into_iter().map(|page| SettingsPage {
            page,
            is_open: open == Some(page) && !self.inputs.shows_trouble,
            needs_you: self
                .hub
                .has_something_waiting(page, self.inputs.is_adding_a_device),
        });
        pages.collect()
    }

    fn footer(&self) -> Footer {
        let index = &self.hub.index;
        let is_open = self.has_menu(SidebarMenu::Inbox);
        Footer {
            devices: self.hub.listed_devices().len(),
            is_devices_open: self.has_menu(SidebarMenu::Devices),
            is_settings_open: self.inputs.at.page().is_some() && !self.inputs.shows_trouble,
            is_activity_open: self.is_at(At::Activity),
            inbox: Inbox {
                news: notifications::news(index, self.hub.device),
                updating: meh_client::active_updates::mark(&active_updates::underway(self.hub)),
                is_open: is_open || self.is_at(At::Notifications),
            },
        }
    }

    fn threads(&self) -> Threads {
        let index = &self.hub.index;
        let sections = self.sections();
        let has_automations = automations::is_enabled(index);
        let drag = self.inputs.drag.as_ref();
        let has_pinned = sections.iter().any(|its| its.group == Group::Pinned);
        let is_pin_target = drag.is_some_and(|drag| drag.target == Some(DropTarget::SidebarPin));
        let has_menu = spaces::can_create(index) || has_automations;
        let has_no_projects = index.state.projects.is_empty() && self.hub.status == Status::Online;
        let pages = self.hub.pages_in_sidebar(self.inputs.at);
        let pages = pages.pinned().map(|page| PinnedPage {
            page: page.clone(),
            is_open: self.inputs.at.is_page(page) && !self.inputs.shows_trouble,
        });
        Threads {
            new_action: self.hub.may(Scope::Operate).then(|| NewAction {
                is_open: self.is_new_thread(),
                has_menu,
                is_menu_open: self.has_menu(SidebarMenu::New),
            }),
            automations: has_automations.then(|| {
                let (unreviewed, needs_attention) = automations::inbox_badge(index);
                Automations {
                    is_open: self.is_at(At::Automations),
                    unreviewed,
                    needs_attention,
                }
            }),
            has_no_projects,
            can_add_a_first_project: has_no_projects && self.hub.may(Scope::Admin),
            pages: pages.collect(),
            artifacts: pinned_artifacts(index)
                .into_iter()
                .map(|summary| self.pinned_artifact(summary))
                .collect(),
            are_pins_lit: is_pin_target,
            takes_a_dragged_artifact: drag.is_some_and(|drag| drag.pins_artifact),
            takes_a_first_pin: !has_pinned && self.takes_a_pinned_row(),
            is_pin_slot_lit: is_pin_target || self.drop_over(Group::Pinned).is_some(),
            sections: sections.into_iter().map(|its| self.section(its)).collect(),
            is_live: !self.hub.is_disconnected(),
        }
    }

    fn pinned_artifact(&self, summary: &ArtifactSummary) -> PinnedArtifact {
        PinnedArtifact {
            id: summary.id,
            name: summary.name.clone(),
            icon: summary.icon.clone(),
            is_open: self.is_at(At::Artifact(summary.id)),
            drag: make_artifact_drag(summary, self.window),
        }
    }

    fn takes_a_pinned_row(&self) -> bool {
        let item = self.inputs.drag.as_ref().and_then(|drag| drag.item);
        item.is_some_and(|item| {
            let drop = self.hub.drop_on(self.showing, item, Group::Pinned, None);
            drop.is_some()
        })
    }

    fn drop_over(&self, group: Group) -> Option<SidebarDrop> {
        match self.inputs.drag.as_ref()?.target? {
            DropTarget::SidebarRow(drop) => drop.over(group),
            _ => None,
        }
    }

    fn section(&self, section: Section) -> SectionContent {
        let group = section.group;
        let drop = self.drop_over(group);
        let line = match drop {
            Some(SidebarDrop::Move(asked)) => Some(asked.before),
            _ => None,
        };
        let rows = section.rows.into_iter().map(|row| {
            let has_line = line == Some(Some(row.item));
            self.row(row, has_line)
        });
        SectionContent {
            group,
            name: section.name,
            is_folded: section.is_folded,
            hides: section.hides,
            rows: rows.collect(),
            is_drop_lit: drop.is_some() && line.is_none(),
            has_line_below: line == Some(None),
        }
    }

    fn row(&self, row: Row, has_line_above: bool) -> RowContent {
        let (index, inputs) = (&self.hub.index, self.inputs);
        let thread = row.thread;
        let open = inputs.at.thread();
        let open = open.and_then(|id| sidebar::top_of(index, self.showing, id));
        let is_selected = open == Some(thread) && !inputs.shows_trouble;
        let owns_the_open_artifact = match inputs.at {
            At::Artifact(id) => sidebar::owner_of_artifact(index, id) == Some(thread),
            _ => false,
        };
        let are_artifacts_active = is_selected || owns_the_open_artifact;
        let is_space = row.space.is_some();
        let is_expanded = row.total_artifacts > 0
            && self
                .showing
                .is_artifacts_expanded(thread, is_space, are_artifacts_active);
        let shows_its_artifact = is_selected
            && is_expanded
            && inputs.is_conversation_covered
            && row
                .artifacts
                .iter()
                .any(|its| inputs.shown_artifacts.contains(&its.id));
        let drag = inputs.drag.as_ref();
        let artifacts = is_expanded.then(|| {
            let rows = row.artifacts.iter();
            rows.map(|its| self.artifact_row(its, is_selected))
                .collect()
        });
        RowContent {
            is_selected,
            is_lit: is_selected && !shows_its_artifact,
            is_drop_lit: drag
                .is_some_and(|drag| drag.target == Some(DropTarget::SidebarThread(thread))),
            is_drop_target: drag.is_some_and(|drag| drag.move_targets.contains(&thread)),
            has_line_above,
            has_menu: self.has_menu(SidebarMenu::Thread(thread)),
            is_artifact_list_open: self.has_menu(SidebarMenu::Artifacts(thread)),
            are_artifacts_active,
            artifacts,
            is_dragged: drag.is_some_and(|drag| drag.item == Some(row.item)),
            drag: make_row_drag(&row, self.hub, self.window),
            row,
        }
    }

    fn artifact_row(&self, artifact: &SidebarArtifact, is_row_selected: bool) -> ArtifactRow {
        let summary = self.hub.index.artifacts.get(&artifact.id);
        ArtifactRow {
            artifact: artifact.clone(),
            highlight: artifact_highlight(artifact.id, self.inputs, is_row_selected),
            drag: summary.and_then(|summary| make_artifact_drag(summary, self.window)),
        }
    }
}

impl RowContent {
    pub fn id(&self) -> SharedString {
        row_id(self.row.thread)
    }
}

pub(super) fn row_id(thread: ThreadId) -> SharedString {
    format!("thread-{thread}").into()
}

fn pinned_artifacts(index: &Index) -> Vec<&ArtifactSummary> {
    let pinned = index.state.artifacts_pinned.iter();
    let mut pinned: Vec<_> = pinned
        .filter(|(_, is_pinned)| **is_pinned)
        .filter_map(|(id, _)| index.artifacts.get(id))
        .filter(|summary| summary.archived_at_ms.is_none())
        .collect();
    pinned.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    pinned
}

pub(super) fn artifact_highlight(
    artifact: ArtifactId,
    inputs: &SidebarInputs,
    is_row_selected: bool,
) -> SidebarArtifactHighlight {
    if inputs.shows_trouble {
        return SidebarArtifactHighlight::None;
    }
    if inputs.at == At::Artifact(artifact) {
        return SidebarArtifactHighlight::Main;
    }
    if is_row_selected && inputs.shown_artifacts.contains(&artifact) {
        return SidebarArtifactHighlight::Split;
    }
    SidebarArtifactHighlight::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn highlight(
        artifact: ArtifactId,
        at: At,
        is_row_selected: bool,
        shown: &[ArtifactId],
        shows_trouble: bool,
    ) -> SidebarArtifactHighlight {
        let inputs = SidebarInputs {
            at,
            shows_trouble,
            is_adding_a_device: false,
            is_conversation_covered: false,
            shown_artifacts: shown.to_vec(),
            open_menu: None,
            drag: None,
        };
        artifact_highlight(artifact, &inputs, is_row_selected)
    }

    #[test]
    fn an_artifacts_highlight_says_where_its_open() {
        use SidebarArtifactHighlight::{Main, None, Split};
        let (a, b) = (ArtifactId::made_at(1), ArtifactId::made_at(2));
        let beside = At::Thread(ThreadId::made_at(1));
        let alone = At::Artifact(a);
        assert_eq!(highlight(a, beside, true, &[a], false), Split);
        assert_eq!(highlight(b, beside, true, &[a], false), None);
        assert_eq!(highlight(a, beside, true, &[], false), None, "it's hidden");
        assert_eq!(highlight(a, alone, false, &[], false), Main);
        assert_eq!(highlight(a, alone, true, &[a], true), None, "trouble shows");
        let of_another_row = highlight(a, beside, false, &[a], false);
        assert_eq!(of_another_row, None);
    }
}
