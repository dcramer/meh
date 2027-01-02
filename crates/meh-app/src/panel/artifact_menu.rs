use crate::{
    cards::{ArtifactCardMenuAction, ArtifactCardMenuState},
    overlays::{ArtifactLine, Kind, Line, Overlay, Sits, then},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{
    artifact_commands::{ArtifactChange, ArtifactCommand, CANT_UNDO, Receipt, Undo},
    artifact_menu::{self, Action, Entry, Inspection, MenuContext, MenuItem},
    cards::CardId,
    tabs::{Key, Pane, Tab},
};
use meh_link::api::{Scope, artifacts::ReadArtifact};
use meh_proto::{
    artifact::normalize_name,
    id::{ArtifactId, ThreadId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactMenuPlace {
    SidebarSpace { thread: ThreadId },
    SidebarPinned,
    Overview { thread: ThreadId },
    SplitTab { thread: ThreadId, on_tab: bool },
    Standalone,
}

impl ArtifactMenuPlace {
    pub(crate) fn of_card(thread: Option<ThreadId>) -> Self {
        thread.map_or(Self::Standalone, |thread| Self::SplitTab {
            thread,
            on_tab: false,
        })
    }

    fn thread(self) -> Option<ThreadId> {
        match self {
            Self::SidebarSpace { thread }
            | Self::Overview { thread }
            | Self::SplitTab { thread, .. } => Some(thread),
            Self::SidebarPinned | Self::Standalone => None,
        }
    }
}

fn push_section(all: &mut Vec<Line>, group: Vec<Line>) {
    if group.is_empty() {
        return;
    }
    if !all.is_empty() {
        all.push(Line::default());
    }
    all.extend(group);
}

fn artifact_menu_line(
    artifact: ArtifactId,
    place: ArtifactMenuPlace,
    card: Option<&ArtifactCardMenuState>,
    item: MenuItem,
) -> Line {
    let MenuItem { action, name, icon } = item;
    let icon = match ui::has_icon(&icon) {
        true => ui::known_icon(&icon),
        false => "globe",
    };
    let on = card.is_some_and(|card| match action {
        Action::ShowHistory => card.history_open,
        Action::ViewSource => card.source_open,
        _ => false,
    });
    Line {
        icon: Some(icon),
        danger: action.is_destructive(),
        on,
        ..Line::new(name, move |shell: &mut Shell, window, cx| {
            shell.run_artifact_menu_item(artifact, place, action.clone(), window, cx);
        })
    }
}

fn stays_expanded_on_thread_artifact(
    index: &meh_link::api::Index,
    shows_trouble: bool,
    current_thread: Option<ThreadId>,
    owner_thread: ThreadId,
    main_key: Option<&meh_client::tabs::Key>,
) -> bool {
    if shows_trouble {
        return false;
    }
    let Some(current) = current_thread else {
        return false;
    };
    if meh_client::tabs::root_of(index, current) != owner_thread {
        return false;
    }
    matches!(
        main_key,
        Some(meh_client::tabs::Key::Artifact(open_id))
            if meh_client::sidebar::owner_of_artifact(index, *open_id) == Some(owner_thread)
    )
}

impl Shell {
    pub(crate) fn open_sidebar_artifact(
        &mut self,
        thread: ThreadId,
        artifact: meh_proto::id::ArtifactId,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact).cloned() else {
            return;
        };
        let stays_expanded = self.is_space_artifact_expanded(thread, cx);
        let tab = meh_client::tabs::Tab::artifact(&summary);
        self.go_and_open_split_tab(thread, tab, expanded || stays_expanded, window, cx);
    }

    fn is_space_artifact_expanded(&self, owner_thread: ThreadId, cx: &App) -> bool {
        if !self.is_split_expanded() {
            return false;
        }
        stays_expanded_on_thread_artifact(
            &self.hub.read(cx).index,
            self.shows_trouble,
            self.at.thread(),
            owner_thread,
            self.side.tabs.split_active_key(),
        )
    }

    fn active_artifact_card(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
    ) -> Option<CardId> {
        let standalone = Some(CardId::standalone(Key::Artifact(artifact)))
            .filter(|id| self.at == At::Artifact(artifact) && self.cards.contains(id));
        let in_thread = |thread: ThreadId| {
            let is_open = self.side.thread == Some(thread)
                && self.side.tabs.has_tab(&Key::Artifact(artifact));
            Some(CardId::new(thread, Key::Artifact(artifact)))
                .filter(|id| is_open && self.cards.contains(id))
        };
        match place {
            ArtifactMenuPlace::Standalone => standalone,
            ArtifactMenuPlace::SplitTab { thread, .. } => in_thread(thread),
            ArtifactMenuPlace::SidebarSpace { thread } | ArtifactMenuPlace::Overview { thread } => {
                in_thread(thread).or(standalone)
            }
            ArtifactMenuPlace::SidebarPinned => {
                standalone.or_else(|| self.side.thread.and_then(in_thread))
            }
        }
    }

    fn open_artifact_menu_state(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        cx: &App,
    ) -> Option<ArtifactCardMenuState> {
        let id = self.active_artifact_card(artifact, place)?;
        self.cards.get(&id)?.artifact_menu_state(cx)
    }

    fn run_artifact_card_action(
        &mut self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        action: ArtifactCardMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let try_run_open = |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let id = shell.active_artifact_card(artifact, place);
            let Some(card) = id.and_then(|id| shell.cards.get_mut(&id)) else {
                return false;
            };
            card.run_artifact_menu_action(action, window, cx);
            true
        };

        if matches!(
            action,
            ArtifactCardMenuAction::Reload | ArtifactCardMenuAction::ToggleInspection
        ) {
            try_run_open(self, window, cx);
            return;
        }

        if matches!(action, ArtifactCardMenuAction::ExportHtml) {
            if try_run_open(self, window, cx) {
                return;
            }
            self.export_artifact_html_by_id(artifact, window, cx);
            return;
        }

        match place {
            ArtifactMenuPlace::SidebarSpace { thread } => {
                self.open_sidebar_artifact(thread, artifact, false, window, cx);
            }
            ArtifactMenuPlace::Overview { thread } => {
                if let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact).cloned() {
                    self.open_tab_in(thread, Tab::artifact(&summary), false, window, cx);
                }
            }
            ArtifactMenuPlace::SidebarPinned => {
                if self.at != At::Artifact(artifact) {
                    self.open_artifact_from_place(artifact, window, cx);
                }
            }
            ArtifactMenuPlace::SplitTab { thread, .. } => {
                if self.side.thread == Some(thread) {
                    self.select_tab(&Key::Artifact(artifact), window, cx);
                }
            }
            ArtifactMenuPlace::Standalone => {}
        }
        try_run_open(self, window, cx);
    }

    fn export_artifact_html_by_id(
        &mut self,
        artifact: ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            self.cant("Not connected to gateway.", cx);
            return;
        };
        let gateway = link.paired().gateway;
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact).cloned() else {
            self.cant("Artifact not found.", cx);
            return;
        };
        let cached = self.hub.update(cx, |hub, _| {
            let store = hub.board.artifacts_mut();
            let fresh = store.entry(gateway, artifact).is_some_and(|e| {
                e.confirmed_version == summary.latest_version
                    && e.confirmed_rev == summary.state_rev
            });
            if !fresh {
                return None;
            }
            let files = store.bundle_files(gateway, artifact)?;
            let state = store
                .entry(gateway, artifact)
                .map(|e| e.optimistic_state())
                .unwrap_or_else(|| serde_json::json!({}));
            Some((files, state))
        });
        if let Some((files, state)) = cached {
            self.open_export_artifact_dialog(summary, files, state, window, cx);
            return;
        }
        let known_hashes = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .known_hashes_for(gateway, artifact);
        cx.spawn_in(window, async move |this, cx| {
            let res = link
                .ask(ReadArtifact {
                    artifact,
                    version: None,
                    known_state_rev: None,
                    known_hashes,
                })
                .await;
            let _ = this.update_in(cx, |shell, window, cx| match res {
                Ok(reply) => {
                    let loaded = shell.hub.update(cx, |hub, _| {
                        let store = hub.board.artifacts_mut();
                        let files = store.preview_files_from_reply(&reply)?;
                        let state = reply
                            .state
                            .clone()
                            .or_else(|| reply.checkpoint_state.clone())
                            .unwrap_or_else(|| serde_json::json!({}));
                        Some((files, state))
                    });
                    if let Some((files, state)) = loaded {
                        shell.open_export_artifact_dialog(summary, files, state, window, cx);
                    } else {
                        shell.cant("Couldn't load artifact files for export.", cx);
                    }
                }
                Err(err) => shell.cant(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub(crate) fn move_artifact(
        &mut self,
        artifact: ArtifactId,
        target: ThreadId,
        cx: &mut Context<Self>,
    ) {
        let asked = ArtifactCommand::moves(&self.hub.read(cx).index, artifact, target);
        if let Some(asked) = asked {
            self.change_artifact(asked, cx);
        }
    }

    pub(crate) fn change_artifact(&mut self, asked: ArtifactCommand, cx: &mut Context<Self>) {
        let receipt = self
            .hub
            .update(cx, |hub, cx| hub.change_artifact(asked, cx));
        let Some(Receipt { says, undo }) = receipt else {
            return;
        };
        let Some(Undo {
            command,
            says: undid,
        }) = undo
        else {
            return self.done_unseen(says, cx);
        };
        let undo = then(move |shell, _, cx| {
            let undone = shell
                .hub
                .update(cx, |hub, cx| hub.change_artifact(command.clone(), cx));
            match undone {
                Some(_) => shell.done_unseen(undid.clone(), cx),
                None => shell.cant(CANT_UNDO, cx),
            }
        });
        self.done_with_action(says, None, "Undo", undo, cx);
    }

    pub(crate) fn rename_artifact(
        &mut self,
        artifact: ArtifactId,
        current_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rename =
            move |shell: &mut Self, typed: String, _: &mut Window, cx: &mut Context<Self>| {
                let name = normalize_name(&typed).map_err(|why| ui::sentence(&why))?;
                shell.change_artifact(ArtifactCommand::renames(artifact, name), cx);
                Ok::<_, String>(())
            };
        self.ask_for_rename("Rename this artifact", current_name, rename, window, cx);
    }

    pub(crate) fn edit_artifact_settings(
        &mut self,
        artifact: ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact) else {
            return;
        };
        let current_name = summary.name.clone();
        let initial_trimmed = current_name.trim().to_owned();
        let current_icon = summary.icon.clone();
        let save = move |shell: &mut Self,
                         typed: String,
                         icon: Option<Option<String>>,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let name = normalize_name(&typed).map_err(|why| ui::sentence(&why))?;
            let command = if name == initial_trimmed {
                let Some(live_name) = shell
                    .hub
                    .read(cx)
                    .index
                    .artifacts
                    .get(&artifact)
                    .map(|summary| summary.name.clone())
                else {
                    return Ok::<_, String>(());
                };
                ArtifactCommand::updates(artifact, live_name, icon)
            } else {
                ArtifactCommand::updates_seen(artifact, name, icon, Some(initial_trimmed.clone()))
            };
            shell.change_artifact(command, cx);
            Ok::<_, String>(())
        };
        self.ask_for_artifact_settings(&current_name, current_icon, save, window, cx);
    }

    fn confirm_delete_artifact(
        &mut self,
        artifact: ArtifactId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_removal(
            format!("Delete “{name}”?"),
            "This artifact, its version history and its saved data will be permanently deleted.",
            vec![],
            "Delete artifact",
            then(move |shell, _, cx| {
                let delete = ArtifactCommand::new(artifact, ArtifactChange::Delete);
                shell.change_artifact(delete, cx);
            }),
            window,
            cx,
        );
    }

    pub(crate) fn show_artifact_menu(
        &mut self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lines) = self.artifact_menu_lines(artifact, place, cx) else {
            return;
        };
        self.show_menu(at, lines, window, cx);
    }

    pub(crate) fn thread_artifact_lines(
        &self,
        thread: ThreadId,
        shows_archived: bool,
        cx: &App,
    ) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let can_operate = hub.may(Scope::Operate);
        let all = meh_client::artifact_store::thread_artifacts_filtered(index, thread, true);
        let archived_count = all
            .iter()
            .filter(|summary| summary.archived_at_ms.is_some())
            .count();
        let standalone = match self.at {
            At::Artifact(id) if !self.shows_trouble => Some(id),
            _ => None,
        };
        let parent_selected = !self.shows_trouble
            && self
                .at
                .thread()
                .and_then(|id| self.sidebar.read(cx).top_of(id, cx))
                == Some(thread);
        let split_open_key = parent_selected
            .then(|| self.side.tabs.split_active_key())
            .flatten();
        let mut lines: Vec<Line> = all
            .into_iter()
            .filter(|summary| shows_archived || summary.archived_at_ms.is_none())
            .map(|summary| {
                let art_id = summary.id;
                let is_archived = summary.archived_at_ms.is_some();
                let is_pinned = index.state.artifacts_pinned.get(&art_id) == Some(&true);
                let is_main = standalone == Some(art_id);
                let is_split = !is_main && split_open_key == Some(&Key::Artifact(art_id));
                let icon = ui::known_icon(summary.icon.as_deref().unwrap_or("layout-grid"));
                Line {
                    icon: Some(icon),
                    on: is_main,
                    off: is_archived,
                    right: if is_archived {
                        "Archived".to_owned()
                    } else {
                        String::new()
                    },
                    artifact: Some(ArtifactLine {
                        thread,
                        id: art_id,
                        has_errors: summary.has_errors,
                        is_pinned,
                        is_archived,
                        is_split_open: is_split,
                        can_operate,
                    }),
                    ..Line::new(summary.name.clone(), move |shell, window, cx| {
                        shell.open_sidebar_artifact(thread, art_id, false, window, cx);
                    })
                }
            })
            .collect();
        if archived_count > 0 {
            let toggle_label = match shows_archived {
                true => "Hide archived".to_owned(),
                false => format!("Show archived ({archived_count})"),
            };
            let toggle_icon = match shows_archived {
                true => "eye-off",
                false => "archive",
            };
            lines.push(Line::default().sits(Sits::Below));
            lines.push(Line {
                icon: Some(toggle_icon),
                is_over: true,
                stays_open: true,
                sits: Sits::Below,
                ..Line::new(toggle_label, move |shell, _, cx| {
                    let chosen = match &mut shell.over {
                        Some(Overlay::List(list)) => {
                            if let Kind::ThreadArtifacts {
                                shows_archived: ref mut shown,
                                ..
                            } = list.kind
                            {
                                *shown = !*shown;
                                Some(list.chosen)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(chosen) = chosen {
                        let len = shell.lines(cx).len();
                        shell.choose(chosen.min(len.saturating_sub(1)));
                        cx.notify();
                    }
                })
            });
        }
        lines
    }

    pub(crate) fn artifact_menu_lines(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        cx: &App,
    ) -> Option<Vec<Line>> {
        let card_state = self.open_artifact_menu_state(artifact, place, cx);
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let summary = index.artifacts.get(&artifact)?.clone();
        let active_thread = self.side.thread;
        let context = MenuContext {
            can_operate: hub.may(Scope::Operate),
            can_admin: hub.may(Scope::Admin),
            open_page: card_state.as_ref().map(|its| match its.eval_allowed {
                true => Inspection::Allowed,
                false => Inspection::Paused,
            }),
            opens_thread: false,
            extension_status: card_state
                .as_ref()
                .map(|its| its.glances.clone())
                .unwrap_or_default(),
        };
        let groups = artifact_menu::groups(index, &summary, &context);

        let tab = Tab::artifact(&summary);
        let mut all: Vec<Line> = Vec::new();

        let mut placement: Vec<Line> = Vec::new();
        match place {
            ArtifactMenuPlace::SidebarSpace { thread } => {
                let tab_split = tab.clone();
                let tab_full = tab.clone();
                placement.push(Line {
                    icon: Some("columns-2"),
                    ..Line::new("Open in split", move |shell, window, cx| {
                        shell.open_beside_conversation(thread, tab_split.clone(), window, cx);
                    })
                });
                placement.push(Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open expanded", move |shell, window, cx| {
                        shell.go_and_open_split_tab(thread, tab_full.clone(), true, window, cx);
                    })
                });
            }
            ArtifactMenuPlace::SidebarPinned => {
                if let Some(thread) = active_thread {
                    let tab_split = tab.clone();
                    let tab_full = tab.clone();
                    placement.push(Line {
                        icon: Some("columns-2"),
                        ..Line::new("Open in split", move |shell, window, cx| {
                            shell.open_beside_conversation(thread, tab_split.clone(), window, cx);
                        })
                    });
                    placement.push(Line {
                        icon: Some("maximize-2"),
                        ..Line::new("Open expanded", move |shell, window, cx| {
                            shell.go_and_open_split_tab(thread, tab_full.clone(), true, window, cx);
                        })
                    });
                } else if self.at != At::Artifact(artifact) {
                    placement.push(Line {
                        icon: Some("arrow-up-right"),
                        ..Line::new("Open", move |shell, window, cx| {
                            shell.open_artifact_from_place(artifact, window, cx);
                        })
                    });
                }
            }
            ArtifactMenuPlace::Overview { thread } => {
                let tab_split = tab.clone();
                let tab_full = tab.clone();
                placement.push(Line {
                    icon: Some("columns-2"),
                    ..Line::new("Open in split", move |shell, window, cx| {
                        shell.open_beside_conversation(thread, tab_split.clone(), window, cx);
                    })
                });
                placement.push(Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open expanded", move |shell, window, cx| {
                        shell.open_tab_in(thread, tab_full.clone(), true, window, cx);
                    })
                });
            }
            ArtifactMenuPlace::SplitTab { on_tab, .. } => {
                let mut lines = self.tab_lines(&Key::Artifact(artifact));
                if !on_tab {
                    lines.pop();
                }
                placement.extend(lines);
            }
            ArtifactMenuPlace::Standalone => {}
        }
        push_section(&mut all, placement);

        let line = |item| artifact_menu_line(artifact, place, card_state.as_ref(), item);
        for group in groups {
            let lines = group.into_iter().map(|entry| match entry {
                Entry::Item(item) => line(item),
                Entry::Submenu { name, icon, groups } => {
                    let mut inside = vec![];
                    for group in groups {
                        push_section(&mut inside, group.into_iter().map(line).collect());
                    }
                    Line::submenu(name, Some(icon), inside)
                }
            });
            push_section(&mut all, lines.collect());
        }

        Some(all)
    }

    fn run_artifact_menu_item(
        &mut self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact) else {
            return;
        };
        let name = summary.name.clone();
        let on_card = match action {
            Action::Ask => {
                let thread = place.thread().filter(|its| self.side.thread == Some(*its));
                let asks = meh_client::artifact_compose::ArtifactComposeAction::Ask;
                return self
                    .handle_artifact_compose(thread, artifact, name, asks, None, window, cx);
            }
            Action::OpenExtension(extension) => {
                return self.open_artifact_extension(artifact, extension, window, cx);
            }
            Action::Pin => return self.pin_artifact(artifact, true, window, cx),
            Action::Unpin => return self.pin_artifact(artifact, false, window, cx),
            Action::Rename => return self.rename_artifact(artifact, &name, window, cx),
            Action::Settings => return self.edit_artifact_settings(artifact, window, cx),
            Action::OpenThread(thread) => return self.go(At::Thread(thread), window, cx),
            Action::MoveTo(thread) => return self.move_artifact(artifact, thread, cx),
            Action::Archive => {
                let archive = ArtifactCommand::new(artifact, ArtifactChange::Archive);
                return self.change_artifact(archive, cx);
            }
            Action::Restore => {
                let restore = ArtifactCommand::new(artifact, ArtifactChange::Restore);
                return self.change_artifact(restore, cx);
            }
            Action::Delete => return self.confirm_delete_artifact(artifact, &name, window, cx),
            Action::ShowHistory => ArtifactCardMenuAction::OpenHistory,
            Action::ViewSource => ArtifactCardMenuAction::OpenSource,
            Action::ExportHtml => ArtifactCardMenuAction::ExportHtml,
            Action::Reload => ArtifactCardMenuAction::Reload,
            Action::PauseInspection | Action::ResumeInspection => {
                ArtifactCardMenuAction::ToggleInspection
            }
        };
        self.run_artifact_card_action(artifact, place, on_card, window, cx);
    }

    pub(crate) fn tab_lines(&self, key: &Key) -> Vec<Line> {
        let pane = self.side.tabs.pane_of(key).unwrap_or_default();
        let has_room = !self.was_narrow_workspace.get();
        let tabs = &self.side.tabs;
        let is_expanded = match pane {
            Pane::Main => tabs.has_split() && !tabs.is_split_shown(),
            Pane::Split => self.is_split_expanded(),
        };
        let can_expand = has_room && (pane == Pane::Split || tabs.has_split());
        let (expands, moves, closes) = (key.clone(), key.clone(), key.clone());
        let (icon, words) = match is_expanded {
            true => ("minimize-2", "Collapse"),
            false => ("maximize-2", "Expand"),
        };
        let expand = Line {
            icon: Some(icon),
            ..Line::new(words, move |shell, window, cx| {
                shell.select_tab(&expands, window, cx);
                match (is_expanded, pane) {
                    (false, _) => shell.expand_active_tab(window, cx),
                    (true, Pane::Main) => shell.show_split(true, window, cx),
                    (true, Pane::Split) => shell.restore_split(window, cx),
                }
            })
        };
        let (icon, words, to) = match pane {
            Pane::Main => ("panel-right", "Move to the right pane", Pane::Split),
            Pane::Split => ("panel-left", "Move to the left pane", Pane::Main),
        };
        let move_over = Line {
            icon: Some(icon),
            ..Line::new(words, move |shell, window, cx| {
                shell.move_tab(&moves, to, window, cx);
            })
        };
        let close = Line {
            icon: Some("x"),
            ..Line::new("Close tab", move |shell, window, cx| {
                shell.close_tab(&closes, window, cx);
            })
        };
        let expand = can_expand.then_some(expand);
        expand.into_iter().chain([move_over, close]).collect()
    }

    pub(crate) fn show_tab_menu(
        &mut self,
        key: &Key,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.side.thread else {
            return;
        };
        if let Key::Artifact(artifact) = key {
            let place = ArtifactMenuPlace::SplitTab {
                thread,
                on_tab: true,
            };
            return self.show_artifact_menu(*artifact, place, at, window, cx);
        }
        if let Key::Subthread(subthread) = key {
            return self.show_thread_menu(*subthread, at, window, cx);
        }
        let lines = self.tab_lines(key);
        self.show_menu(at, lines, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;
    use meh_client::tabs::SpacePanel;
    use meh_link::api::{Index, Listed, spaces::SpaceSummary};
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactSummary},
        id::{DeviceId, ProfileId, SpaceId},
        thread::{Summary, ThreadTarget},
    };
    use std::prelude::v1::test;

    #[test]
    fn unified_menu_icons_all_exist_in_bundle() {
        for name in [
            "archive",
            "arrow-right",
            "arrow-up-right",
            "bookmark",
            "check",
            "circle-dot",
            "code-xml",
            "columns-2",
            "corner-left-up",
            "download",
            "ellipsis",
            "external-link",
            "eye",
            "eye-off",
            "folder",
            "git-pull-request",
            "globe",
            "layout-grid",
            "layers",
            "link",
            "maximize-2",
            "message-square",
            "minimize-2",
            "pencil",
            "pin",
            "pin-off",
            "puzzle",
            "refresh-cw",
            "rotate-ccw-clock",
            "settings",
            "target",
            "trash",
            "archive-restore",
            "view-summary",
            "view-transcript",
            "x",
        ] {
            assert!(ui::has_icon(name), "missing bundled icon '{name}'");
        }
    }

    #[test]
    fn line_submenu_does_not_leak_picker_right_text_when_child_is_on() {
        let child_on = Line {
            on: true,
            ..Line::new("Version history…", |_, _, _| {})
        };
        let sub = Line::submenu("Inspect", Some("code-xml"), vec![child_on]);
        assert_eq!(sub.title, "Inspect");
        assert_eq!(sub.icon, Some("code-xml"));
        assert!(!sub.on);
        assert!(sub.right.is_empty());
        assert_eq!(sub.inside.len(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unified_artifact_thread_space_and_tab_menus() {
        use crate::linux::mock_shell::{draws, runs_in_a_window};
        use meh_client_mock::Scenario;
        use meh_link::api::views::{Inside, Place};
        use meh_proto::{
            artifact::{ArtifactKind, ArtifactSummary},
            event::{Checks, PrState, PrStatus, PullRequest},
            id::ArtifactId,
        };

        runs_in_a_window(
            "panel::artifact_menu::tests::unified_artifact_thread_space_and_tab_menus",
            Scenario::Spaces,
            async move |shell, window, cx| {
                window
                    .update(cx, |_, window, _| window.resize(size(px(1200.), px(720.))))
                    .unwrap();
                draws(2, window, cx).await;

                let (project_thread, subthread, space_thread, artifact_id) = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let (project_thread, subthread, space_thread, space_id) = {
                                let index = &shell.hub.read(cx).index;
                                let (&project_thread, _) = index
                                    .threads
                                    .iter()
                                    .find(|(tid, l)| {
                                        l.summary.archived.is_none()
                                            && !l.summary.has_expired()
                                            && l.summary.parent.is_none()
                                            && l.target.project().is_some()
                                            && index
                                                .threads
                                                .iter()
                                                .filter(|(other, ol)| {
                                                    *other != *tid
                                                        && ol.worker == l.worker
                                                        && ol.summary.archived.is_none()
                                                        && !ol.summary.has_expired()
                                                        && ol.summary.parent.is_none()
                                                })
                                                .count()
                                                >= 2
                                    })
                                    .expect("project thread");
                                let (&subthread, _) = index
                                    .threads
                                    .iter()
                                    .find(|(_, l)| l.summary.parent.is_some())
                                    .expect("subthread");
                                let (&space_id, space) =
                                    index.spaces.iter().next().expect("a space");
                                (project_thread, subthread, space.thread_id, space_id)
                            };
                            let artifact_id = ArtifactId::made_at(77_001);
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.insert(
                                        artifact_id,
                                        ArtifactSummary {
                                            id: artifact_id,
                                            kind: ArtifactKind::Widget,
                                            owner: project_thread,
                                            owner_device: None,
                                            ownership_generation: 0,
                                            name: "Status Board".to_owned(),
                                            icon: Some("layout-grid".to_owned()),
                                            latest_version: 2,
                                            state_schema_version: 1,
                                            state_rev: 1,
                                            has_errors: false,
                                            is_sandboxed: false,
                                            created_at_ms: 1,
                                            updated_at_ms: 2,
                                            archived_at_ms: None,
                                        },
                                    );
                                    index.views.get_or_insert_with(Vec::new).push(Place {
                                        extension: "own:meh-public-artifacts".to_owned(),
                                        page: None,
                                        inside: Inside::Artifact,
                                        name: "Share publicly".to_owned(),
                                        icon: "globe".to_owned(),
                                        picture: None,
                                        from: "v1".to_owned(),
                                        opens: vec![],
                                    });
                                    let _ = space_id;
                                });
                                cx.notify();
                            });
                            shell.go(At::Thread(project_thread), window, cx);
                            (project_thread, subthread, space_thread, artifact_id)
                        })
                    })
                    .unwrap();
                draws(2, window, cx).await;

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            for place in [
                                ArtifactMenuPlace::SidebarSpace {
                                    thread: project_thread,
                                },
                                ArtifactMenuPlace::SidebarPinned,
                                ArtifactMenuPlace::Overview {
                                    thread: project_thread,
                                },
                                ArtifactMenuPlace::SplitTab {
                                    thread: project_thread,
                                    on_tab: true,
                                },
                                ArtifactMenuPlace::Standalone,
                            ] {
                                let lines = shell
                                    .artifact_menu_lines(artifact_id, place, cx)
                                    .expect("artifact menu lines");
                                let titles: Vec<&str> = lines
                                    .iter()
                                    .filter(|l| !l.title.is_empty())
                                    .map(|l| l.title.as_str())
                                    .collect();
                                assert!(
                                    titles.contains(&"Ask about this"),
                                    "missing Ask about this in {place:?}: {titles:?}"
                                );
                                assert!(
                                    titles.contains(&"Share publicly"),
                                    "missing Share publicly with 1 extension in {place:?}: {titles:?}"
                                );
                                assert!(
                                    titles.contains(&"Pin"),
                                    "missing Pin in {place:?}: {titles:?}"
                                );
                                assert!(
                                    lines
                                        .iter()
                                        .any(|l| l.title == "Rename" && l.icon == Some("pencil")),
                                    "missing Rename with pencil icon in {place:?}: {titles:?}"
                                );
                                assert!(
                                    titles.contains(&"Move to"),
                                    "expected Move to submenu for same-group targets in {place:?}: {titles:?}"
                                );
                                let move_sub = lines
                                    .iter()
                                    .find(|l| l.title == "Move to")
                                    .expect("Move to submenu");
                                let move_titles: Vec<&str> = move_sub
                                    .inside
                                    .iter()
                                    .map(|l| l.title.as_str())
                                    .collect();
                                assert!(
                                    !move_titles.contains(&"Pages"),
                                    "Pages must not be a Move to destination: {move_titles:?}"
                                );
                                assert!(
                                    !move_titles.is_empty(),
                                    "expected same-group Move to destinations: {move_titles:?}"
                                );
                                let inspect = lines
                                    .iter()
                                    .find(|l| l.title == "Inspect")
                                    .expect("Inspect submenu");
                                let inspect_titles: Vec<&str> = inspect
                                    .inside
                                    .iter()
                                    .filter(|l| !l.title.is_empty())
                                    .map(|l| l.title.as_str())
                                    .collect();
                                assert_eq!(
                                    &inspect_titles[..3],
                                    &["Version history…", "View source", "Export HTML…"]
                                );
                                assert_eq!(
                                    &titles[titles.len() - 2..],
                                    &["Archive", "Delete…"],
                                    "Archive and Delete… must stay grouped at bottom in {place:?}"
                                );
                            }

                            shell.show_artifact_menu(
                                artifact_id,
                                ArtifactMenuPlace::SidebarSpace {
                                    thread: project_thread,
                                },
                                point(px(40.), px(40.)),
                                window,
                                cx,
                            );
                            assert!(
                                matches!(
                                    &shell.over,
                                    Some(crate::overlays::Overlay::List(list))
                                        if matches!(
                                            list.kind,
                                            crate::overlays::Kind::Menu { of: None, .. }
                                        )
                                ),
                                "artifact action menu must use of: None so no search box leaks"
                            );
                            let share_then = shell
                                .lines(cx)
                                .into_iter()
                                .find(|l| l.title == "Share publicly")
                                .and_then(|l| l.then)
                                .expect("Share publicly action");
                            shell.leave_over(window, cx);
                            share_then(shell, window, cx);
                            assert!(
                                shell.artifact_extension.as_ref().is_some_and(|d| {
                                    d.artifact == artifact_id
                                        && d.extension == "own:meh-public-artifacts"
                                }),
                                "Share publicly opens shell extension modal directly from sidebar"
                            );
                            shell.close_artifact_extension_dialog(window, cx);

                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    if let Some(listed) = index.threads.get_mut(&project_thread) {
                                        listed.summary.pr = Some(PullRequest {
                                            node: String::new(),
                                            number: 101,
                                            title: "First PR".to_owned(),
                                            url: "https://github.com/dcramer/meh/pull/101"
                                                .to_owned(),
                                            state: PrState::Open,
                                            checks: Checks::None,
                                            changes_requested: false,
                                            status: PrStatus::Open,
                                        });
                                        listed.summary.other_prs = vec![PullRequest {
                                            node: String::new(),
                                            number: 102,
                                            title: "Second PR".to_owned(),
                                            url: "https://github.com/dcramer/meh/pull/102"
                                                .to_owned(),
                                            state: PrState::Open,
                                            checks: Checks::None,
                                            changes_requested: false,
                                            status: PrStatus::Open,
                                        }];
                                    }
                                });
                                cx.notify();
                            });
                            shell.show_thread_menu(
                                project_thread,
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let thread_lines = shell.lines(cx);
                            let thread_titles: Vec<&str> = thread_lines
                                .iter()
                                .filter(|l| !l.title.is_empty())
                                .map(|l| l.title.as_str())
                                .collect();
                            assert!(
                                thread_lines.iter().any(|l| {
                                    l.title == "Pull requests" && l.inside.len() == 2
                                }),
                                "≥2 PRs should collapse into Pull requests submenu: {thread_titles:?}"
                            );
                            assert!(
                                !thread_titles.iter().any(|t| {
                                    t.starts_with("New thread in ") || *t == "Project settings"
                                }),
                                "project actions must not appear in thread menu: {thread_titles:?}"
                            );
                            assert_eq!(
                                &thread_titles[thread_titles.len() - 2..],
                                &["Archive", "Delete…"]
                            );
                            shell.leave_over(window, cx);

                            shell.show_subthread_tab_menu(
                                subthread,
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let sub_titles: Vec<String> = shell
                                .lines(cx)
                                .into_iter()
                                .filter(|l| !l.title.is_empty())
                                .map(|l| l.title)
                                .collect();
                            assert!(sub_titles.iter().any(|t| t == "Close tab"));
                            assert!(sub_titles.iter().any(|t| t == "Make top-level"));
                            shell.leave_over(window, cx);

                            shell.show_thread_menu(
                                space_thread,
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let space_titles: Vec<String> = shell
                                .lines(cx)
                                .into_iter()
                                .filter(|l| !l.title.is_empty())
                                .map(|l| l.title)
                                .collect();
                            assert!(!space_titles.iter().any(|t| t == "Open"));
                            assert_eq!(space_titles.last().map(String::as_str), Some("Delete…"));
                            shell.leave_over(window, cx);

                            shell.show_tab_menu(
                                &Key::File("README.md".to_owned()),
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let split_tab_titles: Vec<String> = shell
                                .lines(cx)
                                .into_iter()
                                .map(|l| l.title)
                                .collect();
                            assert_eq!(
                                split_tab_titles,
                                vec!["Expand", "Move to the left pane", "Close tab"]
                            );
                            shell.leave_over(window, cx);

                            let art_summary = shell
                                .hub
                                .read(cx)
                                .index
                                .artifacts
                                .get(&artifact_id)
                                .cloned()
                                .expect("artifact summary");
                            shell.open_tab_in(
                                project_thread,
                                Tab::artifact(&art_summary),
                                false,
                                window,
                                cx,
                            );
                            shell.open_artifact_from_place(artifact_id, window, cx);
                            shell.go(At::Thread(project_thread), window, cx);
                            assert!(
                                shell
                                    .active_artifact_card(
                                        artifact_id,
                                        ArtifactMenuPlace::Standalone
                                    )
                                    .is_none(),
                                "hidden standalone_artifact must not be treated as active"
                            );
                        });
                    })
                    .unwrap();
            },
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rename_artifact_dialog_guards_and_updates_tabs_and_index() {
        use crate::linux::mock_shell::{draws, runs_in_a_window, until};
        use crate::overlays::Overlay;
        use meh_client_mock::Scenario;
        use meh_proto::{
            artifact::{ArtifactKind, ArtifactSummary, MAX_NAME_LEN},
            id::ArtifactId,
        };

        runs_in_a_window(
            "panel::artifact_menu::tests::rename_artifact_dialog_guards_and_updates_tabs_and_index",
            Scenario::Spaces,
            async move |shell, window, cx| {
                draws(2, window, cx).await;

                let (project_thread, artifact_id) = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let (&project_thread, _) = shell
                                .hub
                                .read(cx)
                                .index
                                .threads
                                .iter()
                                .find(|(_, l)| {
                                    l.summary.archived.is_none()
                                        && !l.summary.has_expired()
                                        && l.summary.parent.is_none()
                                        && l.target.project().is_some()
                                })
                                .expect("project thread");
                            let artifact_id = ArtifactId::made_at(77_009);
                            let summary = ArtifactSummary {
                                id: artifact_id,
                                kind: ArtifactKind::Widget,
                                owner: project_thread,
                                owner_device: None,
                                ownership_generation: 0,
                                name: "Status Board".to_owned(),
                                icon: Some("layout-grid".to_owned()),
                                latest_version: 1,
                                state_schema_version: 1,
                                state_rev: 0,
                                has_errors: false,
                                is_sandboxed: false,
                                created_at_ms: 1,
                                updated_at_ms: 2,
                                archived_at_ms: None,
                            };
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.insert(artifact_id, summary.clone());
                                });
                                cx.notify();
                            });
                            shell.go(At::Thread(project_thread), window, cx);
                            shell.open_tab_in(
                                project_thread,
                                Tab::artifact(&summary),
                                false,
                                window,
                                cx,
                            );
                            (project_thread, artifact_id)
                        })
                    })
                    .unwrap();
                draws(2, window, cx).await;

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let lines = shell
                                .artifact_menu_lines(
                                    artifact_id,
                                    ArtifactMenuPlace::SplitTab {
                                        thread: project_thread,
                                        on_tab: true,
                                    },
                                    cx,
                                )
                                .expect("artifact menu lines");
                            let rename_then = lines
                                .into_iter()
                                .find(|l| l.title == "Rename" && l.icon == Some("pencil"))
                                .and_then(|l| l.then)
                                .expect("Rename line");
                            rename_then(shell, window, cx);

                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("rename dialog should be open");
                            };
                            assert_eq!(dialog.title, "Rename this artifact");
                            assert_eq!(dialog.button, "Rename");
                            let field = dialog.field.clone().expect("input field");
                            assert_eq!(field.read(cx).value().as_ref(), "Status Board");
                            assert!(!dialog.field_is_ready(cx));

                            field.update(cx, |f, cx| f.set_value("   ".to_owned(), window, cx));
                            assert!(!dialog.field_is_ready(cx));
                            shell.agree(window, cx);
                            assert!(shell.over.is_some(), "empty input must not submit");

                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("dialog still open");
                            };
                            let field = dialog.field.clone().expect("input field");
                            field.update(cx, |f, cx| {
                                f.set_value("a".repeat(MAX_NAME_LEN + 1), window, cx);
                            });
                            assert!(dialog.field_is_ready(cx));
                            shell.agree(window, cx);
                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("overlong name must keep dialog open with error");
                            };
                            assert!(
                                dialog.confirmation.trouble.is_some(),
                                "overlong name must display inline error"
                            );

                            let field = dialog.field.clone().expect("input field");
                            field.update(cx, |f, cx| {
                                f.set_value("Missing On Gateway".to_owned(), window, cx);
                            });
                            shell.agree(window, cx);
                            assert!(shell.over.is_none(), "it shows at once");
                            let index = &shell.hub.read(cx).index;
                            assert_eq!(index.artifacts[&artifact_id].name, "Missing On Gateway");
                        });
                    })
                    .unwrap();
                until(cx, "the refused name to go back", |cx| {
                    let index = &shell.read(cx).hub.read(cx).index;
                    (index.artifacts[&artifact_id].name == "Status Board").then_some(())
                })
                .await;

                window
                    .update(cx, |_, _, cx| {
                        shell.update(cx, |shell, cx| {
                            let stale_tab =
                                Tab::new(Key::Artifact(artifact_id), "Status Board", "layout-grid");
                            assert_eq!(shell.tab_title(&stale_tab, cx), "Status Board");
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.get_mut(&artifact_id).unwrap().name =
                                        "Renamed Board".to_owned();
                                });
                                cx.notify();
                            });
                            assert_eq!(shell.tab_title(&stale_tab, cx), "Renamed Board");

                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index
                                        .artifacts
                                        .get_mut(&artifact_id)
                                        .unwrap()
                                        .archived_at_ms = Some(99);
                                });
                                cx.notify();
                            });
                            let archived_lines = shell
                                .artifact_menu_lines(artifact_id, ArtifactMenuPlace::Standalone, cx)
                                .expect("archived artifact lines");
                            assert!(archived_lines.iter().any(|l| l.title == "Rename"));

                            shell.hub.update(cx, |hub, cx| {
                                let me = hub.link.as_ref().unwrap().paired().device;
                                hub.board.index.beneath(|index| {
                                    if let Some(dev) = index.state.devices.get_mut(&me) {
                                        dev.may = Some(std::collections::BTreeSet::from([
                                            "read".to_owned()
                                        ]));
                                    }
                                });
                                cx.notify();
                            });
                            let ro_lines = shell
                                .artifact_menu_lines(artifact_id, ArtifactMenuPlace::Standalone, cx)
                                .expect("read-only artifact lines");
                            assert!(!ro_lines.iter().any(|l| l.title == "Rename"));
                            assert!(!ro_lines.iter().any(|l| l.title == "Settings"));
                        });
                    })
                    .unwrap();
            },
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn artifact_settings_dialog_updates_name_and_icon_and_preserves_custom_icon() {
        use crate::linux::mock_shell::{draws, runs_in_a_window};
        use crate::overlays::Overlay;
        use meh_client_mock::Scenario;
        use meh_proto::{
            artifact::{ArtifactKind, ArtifactSummary},
            id::ArtifactId,
        };

        runs_in_a_window(
            "panel::artifact_menu::tests::artifact_settings_dialog_updates_name_and_icon_and_preserves_custom_icon",
            Scenario::Spaces,
            async move |shell, window, cx| {
                draws(2, window, cx).await;

                let (project_thread, artifact_id) = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let (&project_thread, _) = shell
                                .hub
                                .read(cx)
                                .index
                                .threads
                                .iter()
                                .find(|(_, l)| {
                                    l.summary.archived.is_none()
                                        && !l.summary.has_expired()
                                        && l.summary.parent.is_none()
                                        && l.target.project().is_some()
                                })
                                .expect("project thread");
                            let artifact_id = ArtifactId::made_at(77_019);
                            let summary = ArtifactSummary {
                                id: artifact_id,
                                kind: ArtifactKind::Widget,
                                owner: project_thread,
                                owner_device: None,
                                ownership_generation: 0,
                                name: "Metrics".to_owned(),
                                icon: Some("table".to_owned()),
                                latest_version: 1,
                                state_schema_version: 1,
                                state_rev: 0,
                                has_errors: false,
                                is_sandboxed: false,
                                created_at_ms: 1,
                                updated_at_ms: 2,
                                archived_at_ms: None,
                            };
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.insert(artifact_id, summary.clone());
                                });
                                cx.notify();
                            });
                            shell.go(At::Thread(project_thread), window, cx);
                            shell.open_tab_in(
                                project_thread,
                                Tab::artifact(&summary),
                                false,
                                window,
                                cx,
                            );
                            (project_thread, artifact_id)
                        })
                    })
                    .unwrap();
                draws(2, window, cx).await;

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let lines = shell
                                .artifact_menu_lines(
                                    artifact_id,
                                    ArtifactMenuPlace::SplitTab {
                                        thread: project_thread,
                                        on_tab: true,
                                    },
                                    cx,
                                )
                                .expect("artifact menu lines");
                            assert!(
                                lines
                                    .iter()
                                    .any(|l| l.title == "Rename" && l.icon == Some("pencil"))
                            );
                            let settings_then = lines
                                .into_iter()
                                .find(|l| l.title == "Settings" && l.icon == Some("settings"))
                                .and_then(|l| l.then)
                                .expect("Settings line");
                            settings_then(shell, window, cx);

                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("artifact settings dialog should be open");
                            };
                            assert_eq!(dialog.title, "Artifact settings");
                            assert_eq!(dialog.button, "Save");
                            assert!(!dialog.field_is_ready(cx));
                            let settings =
                                dialog.artifact_settings.clone().expect("settings state");
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.get_mut(&artifact_id).unwrap().name =
                                        "Live Metrics".to_owned();
                                });
                                cx.notify();
                            });
                            settings.set_icon(Some("rocket".to_owned()));
                            assert!(dialog.field_is_ready(cx), "icon-only change enables Save");
                            shell.agree(window, cx);

                            let stale_tab =
                                Tab::new(Key::Artifact(artifact_id), "Metrics", "layout-grid");
                            assert_eq!(
                                shell.tab_title(&stale_tab, cx),
                                "Live Metrics",
                                "icon-only save must preserve concurrent rename"
                            );
                            assert_eq!(shell.tab_icon(&stale_tab, cx), "rocket");

                            shell.edit_artifact_settings(artifact_id, window, cx);
                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("artifact settings dialog should reopen for reset");
                            };
                            let settings =
                                dialog.artifact_settings.clone().expect("settings state");
                            settings.set_icon(None);
                            assert!(dialog.field_is_ready(cx));
                            shell.agree(window, cx);
                            assert_eq!(shell.tab_icon(&stale_tab, cx), "layout-grid");

                            let custom_id = ArtifactId::made_at(77_020);
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    let mut custom = index.artifacts[&artifact_id].clone();
                                    custom.id = custom_id;
                                    custom.name = "Custom Icon".to_owned();
                                    custom.icon = Some("table".to_owned());
                                    index.artifacts.insert(custom_id, custom);
                                });
                                cx.notify();
                            });
                            shell.edit_artifact_settings(custom_id, window, cx);
                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("artifact settings dialog should open for custom icon");
                            };
                            let field = dialog.field.clone().expect("name field");
                            field.update(cx, |f, cx| {
                                f.set_value("Ops Metrics".to_owned(), window, cx)
                            });
                            assert!(dialog.field_is_ready(cx));
                            shell.agree(window, cx);
                            let index = &shell.hub.read(cx).index;
                            assert_eq!(index.artifacts[&custom_id].name, "Ops Metrics");
                            assert_eq!(
                                index.artifacts[&custom_id].icon.as_deref(),
                                Some("table"),
                                "custom agent icon outside GLYPHS must be preserved when untouched"
                            );
                        });
                    })
                    .unwrap();
            },
        );
    }

    fn make_summary(title: &str, parent: Option<ThreadId>) -> Summary {
        let mut summary = meh_testing::thread_summary(title, ProfileId::made_at(1), 1);
        summary.parent = parent;
        summary
    }

    fn make_space_index() -> (Index, SpaceId, ThreadId, ThreadId, SpaceId, ThreadId) {
        let mut index = Index::default();
        let worker = DeviceId::made_at(1);
        let launch_id = SpaceId::made_at(10);
        let launch_thread = ThreadId::made_at(11);
        let launch_sub = ThreadId::made_at(12);
        let home_id = SpaceId::made_at(20);
        let home_thread = ThreadId::made_at(21);
        let insert_space = |index: &mut Index, id: SpaceId, thread_id: ThreadId, name: &str| {
            index.spaces.insert(
                id,
                SpaceSummary {
                    thread_id,
                    owner_device_id: worker,
                    name: name.to_owned(),
                    group: None,
                    icon: None,
                    linked_projects: Default::default(),
                    inputs_rev: 0,
                    has_begun: true,
                    unavailable: false,
                    deleting: false,
                    memory_hash: None,
                    files_rev: 0,
                },
            );
            index.threads.insert(
                thread_id,
                Listed::new(worker, ThreadTarget::Space(id), make_summary(name, None)),
            );
        };
        insert_space(&mut index, launch_id, launch_thread, "Launch");
        insert_space(&mut index, home_id, home_thread, "Home");
        index.threads.insert(
            launch_sub,
            Listed::new(
                worker,
                ThreadTarget::Space(launch_id),
                make_summary("Sub", Some(launch_thread)),
            ),
        );
        (
            index,
            launch_id,
            launch_thread,
            launch_sub,
            home_id,
            home_thread,
        )
    }

    fn insert_art(index: &mut Index, ts: u64, owner: ThreadId) -> ArtifactId {
        let id = ArtifactId::made_at(ts);
        index.artifacts.insert(
            id,
            ArtifactSummary {
                id,
                kind: ArtifactKind::Widget,
                owner,
                owner_device: None,
                ownership_generation: 0,
                name: format!("Art {ts}"),
                icon: None,
                latest_version: 1,
                state_schema_version: 1,
                state_rev: 1,
                has_errors: false,
                is_sandboxed: false,
                created_at_ms: 1,
                updated_at_ms: 1,
                archived_at_ms: None,
            },
        );
        id
    }

    #[test]
    fn sibling_click_stays_expanded_only_for_same_owner_artifact() {
        let (mut index, _launch_id, launch_thread, launch_sub, _home_id, home_thread) =
            make_space_index();
        let launch_art = insert_art(&mut index, 100, launch_thread);
        let home_art = insert_art(&mut index, 200, home_thread);
        let other_art = insert_art(&mut index, 300, ThreadId::made_at(999));

        let key_launch = Key::Artifact(launch_art);
        let key_home = Key::Artifact(home_art);
        let key_other = Key::Artifact(other_art);
        let key_brief = Key::Space(SpacePanel::Brief);

        assert!(
            stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_thread),
                launch_thread,
                Some(&key_launch),
            ),
            "viewing a Launch artifact expanded keeps sibling clicks in Launch expanded"
        );
        assert!(
            stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_sub),
                launch_thread,
                Some(&key_launch),
            ),
            "viewing a Launch artifact expanded on a Launch subthread stays expanded"
        );
        assert!(
            !stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_thread),
                home_thread,
                Some(&key_launch),
            ),
            "clicking an artifact in another Space opens in split rather than staying expanded"
        );
        assert!(
            !stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_thread),
                launch_thread,
                Some(&key_brief),
            ),
            "viewing a non-artifact (Brief) does not force artifact clicks to expand"
        );
        assert!(
            !stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_thread),
                launch_thread,
                Some(&key_other),
            ),
            "viewing another thread's artifact expanded does not count as a sibling artifact"
        );
        assert!(
            !stays_expanded_on_thread_artifact(
                &index,
                false,
                Some(launch_thread),
                launch_thread,
                None,
            ),
            "viewing Space conversation opens sidebar artifacts in split"
        );
        assert!(
            !stays_expanded_on_thread_artifact(
                &index,
                true,
                Some(launch_thread),
                launch_thread,
                Some(&key_launch),
            ),
            "trouble screen does not stay expanded"
        );
        assert!(
            !stays_expanded_on_thread_artifact(&index, false, None, home_thread, Some(&key_home),),
            "non-thread view (e.g. standalone At::Artifact) opens Space artifacts in split"
        );
    }
}
