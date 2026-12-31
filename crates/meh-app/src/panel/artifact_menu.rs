use crate::{
    cards::{ArtifactCardMenuAction, ArtifactCardMenuState, OpenCard},
    overlays::{Answer, Line},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{
    artifact_store::{move_targets, moved_toast, owner_display_name},
    cards::CardId,
    tabs::{Key, RowTab, SplitOpen, Tab},
    views::{needs_a_newer_gateway, places},
};
use meh_link::api::{
    artifacts::{ManageArtifact, ManageArtifactAction, ReadArtifact},
    views::Inside,
};
use meh_proto::id::{ArtifactId, ThreadId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactMenuPlace {
    SidebarSpace { thread: ThreadId },
    SidebarPinned,
    Overview { thread: ThreadId },
    SplitTab { thread: ThreadId, on_tab: bool },
    MainTab { thread: ThreadId, on_tab: bool },
    Standalone,
}

impl ArtifactMenuPlace {
    fn thread(self) -> Option<ThreadId> {
        match self {
            Self::SidebarSpace { thread }
            | Self::Overview { thread }
            | Self::SplitTab { thread, .. }
            | Self::MainTab { thread, .. } => Some(thread),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveArtifactCard {
    Standalone,
    Thread(ThreadId),
}

impl Shell {
    pub(crate) fn artifact_menu_place_for_card(
        &self,
        artifact: ArtifactId,
        thread: Option<ThreadId>,
        in_tab: bool,
    ) -> ArtifactMenuPlace {
        match (thread, in_tab) {
            (Some(thread), true)
                if self.side.thread == Some(thread)
                    && self
                        .side
                        .tabs
                        .split
                        .iter()
                        .any(|tab| tab.key == Key::Artifact(artifact))
                    && !self
                        .side
                        .tabs
                        .main
                        .iter()
                        .any(|tab| tab.key == Key::Artifact(artifact)) =>
            {
                ArtifactMenuPlace::SplitTab {
                    thread,
                    on_tab: false,
                }
            }
            (Some(thread), true) => ArtifactMenuPlace::MainTab {
                thread,
                on_tab: false,
            },
            (Some(thread), false) => ArtifactMenuPlace::SplitTab {
                thread,
                on_tab: false,
            },
            (None, _) => ArtifactMenuPlace::Standalone,
        }
    }

    fn active_artifact_card(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
    ) -> Option<ActiveArtifactCard> {
        let standalone_showing = self.at == At::Artifact(artifact)
            && self
                .standalone_artifact
                .as_ref()
                .is_some_and(|(id, _)| *id == artifact);
        let thread_open = |thread: ThreadId| {
            self.side.thread == Some(thread)
                && self
                    .side
                    .tabs
                    .split
                    .iter()
                    .chain(self.side.tabs.main.iter())
                    .any(|tab| tab.key == Key::Artifact(artifact))
                && self
                    .cards
                    .contains(&CardId::new(thread, Key::Artifact(artifact)))
        };
        match place {
            ArtifactMenuPlace::Standalone => {
                standalone_showing.then_some(ActiveArtifactCard::Standalone)
            }
            ArtifactMenuPlace::SplitTab { thread, .. }
            | ArtifactMenuPlace::MainTab { thread, .. } => {
                thread_open(thread).then_some(ActiveArtifactCard::Thread(thread))
            }
            ArtifactMenuPlace::SidebarSpace { thread } | ArtifactMenuPlace::Overview { thread } => {
                if thread_open(thread) {
                    Some(ActiveArtifactCard::Thread(thread))
                } else if standalone_showing {
                    Some(ActiveArtifactCard::Standalone)
                } else {
                    None
                }
            }
            ArtifactMenuPlace::SidebarPinned => {
                if standalone_showing {
                    Some(ActiveArtifactCard::Standalone)
                } else {
                    self.side
                        .thread
                        .filter(|&t| thread_open(t))
                        .map(ActiveArtifactCard::Thread)
                }
            }
        }
    }

    fn open_artifact_menu_state(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        cx: &App,
    ) -> Option<ArtifactCardMenuState> {
        match self.active_artifact_card(artifact, place)? {
            ActiveArtifactCard::Standalone => self
                .standalone_artifact
                .as_ref()
                .filter(|(id, _)| *id == artifact)
                .and_then(|(_, card)| OpenCard::artifact_menu_state(card, cx)),
            ActiveArtifactCard::Thread(thread) => self
                .cards
                .get(&CardId::new(thread, Key::Artifact(artifact)))
                .and_then(|card| card.artifact_menu_state(cx)),
        }
    }

    fn run_artifact_card_action(
        &mut self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        action: ArtifactCardMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let try_run_open =
            |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| match shell
                .active_artifact_card(artifact, place)
            {
                Some(ActiveArtifactCard::Standalone) => {
                    if let Some((_, card)) = shell
                        .standalone_artifact
                        .as_mut()
                        .filter(|(id, _)| *id == artifact)
                    {
                        OpenCard::run_artifact_menu_action(card, action, window, cx);
                        return true;
                    }
                    false
                }
                Some(ActiveArtifactCard::Thread(thread)) => {
                    if let Some(card) = shell
                        .cards
                        .get_mut(&CardId::new(thread, Key::Artifact(artifact)))
                    {
                        card.run_artifact_menu_action(action, window, cx);
                        return true;
                    }
                    false
                }
                None => false,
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
                    self.select_split_tab(&Key::Artifact(artifact), window, cx);
                }
            }
            ArtifactMenuPlace::MainTab { thread, .. } => {
                self.select_row_tab(
                    RowTab::Item {
                        owner: thread,
                        key: Key::Artifact(artifact),
                    },
                    window,
                    cx,
                );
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
                .tell(ReadArtifact {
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            self.cant("Not connected to gateway.", cx);
            return;
        };
        let (
            expected_generation,
            previous_owner,
            was_sandboxed,
            can_undo_owner,
            dest_label,
            prev_label,
        ) = {
            let index = &self.hub.read(cx).index;
            let Some(summary) = index.artifacts.get(&artifact) else {
                return;
            };
            (
                summary.ownership_generation,
                summary.owner,
                summary.is_sandboxed,
                meh_link::api::artifacts::is_eligible_move_root(index, summary.owner),
                moved_toast(index, target),
                owner_display_name(index, summary.owner),
            )
        };
        let undo_link = link.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = link
                .tell(ManageArtifact {
                    artifact,
                    action: ManageArtifactAction::Move {
                        thread: target,
                        expected_generation,
                    },
                })
                .await;
            let _ = this.update(cx, |shell, cx| match res {
                Ok(updated) => {
                    let newly_tainted = !was_sandboxed && updated.is_sandboxed;
                    if !can_undo_owner || newly_tainted {
                        let msg = if newly_tainted {
                            format!("{dest_label} (sandboxed)")
                        } else {
                            dest_label
                        };
                        shell.done_unseen(msg, cx);
                        return;
                    }
                    let undo_generation = updated.ownership_generation;
                    let undo = std::rc::Rc::new(
                        move |_shell: &mut Shell, _window: &mut Window, cx: &mut Context<Shell>| {
                            let link = undo_link.clone();
                            let back_label = format!("Moved back to {prev_label}");
                            cx.spawn(async move |this, cx| {
                                let res = link
                                    .tell(ManageArtifact {
                                        artifact,
                                        action: ManageArtifactAction::Move {
                                            thread: previous_owner,
                                            expected_generation: undo_generation,
                                        },
                                    })
                                    .await;
                                let _ = this.update(cx, |shell, cx| match res {
                                    Ok(_) => shell.done_unseen(back_label, cx),
                                    Err(err) => shell.cant(err.to_string(), cx),
                                });
                            })
                            .detach();
                        },
                    );
                    shell.done_with_action(dest_label, None, "Undo", undo, cx);
                }
                Err(err) => shell.cant(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub(crate) fn rename_artifact(
        &mut self,
        artifact: ArtifactId,
        current_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_rename(
            "Rename this artifact",
            current_name,
            move |_shell, typed, _, _| {
                let clean = match meh_proto::artifact::normalize_name(&typed) {
                    Ok(name) => name,
                    Err(why) => return Answer::Not(ui::sentence(&why)),
                };
                Answer::Does(Box::new(move |shell, opened, window, cx| {
                    let Some(link) = shell.link(cx) else {
                        shell.closes(opened, Some("Not connected to gateway."), window, cx);
                        return;
                    };
                    shell.ask_either(
                        async move {
                            link.tell(ManageArtifact {
                                artifact,
                                action: ManageArtifactAction::Rename {
                                    name: clean,
                                    icon: None,
                                },
                            })
                            .await
                        },
                        window,
                        cx,
                        move |shell, res, window, cx| match res {
                            Ok(_) => {
                                shell.closes(opened, None, window, cx);
                            }
                            Err(why) => {
                                if !shell.closes(opened, Some(&why), window, cx) {
                                    shell.cant(why, cx);
                                }
                            }
                        },
                    );
                }))
            },
            window,
            cx,
        );
    }

    pub(crate) fn restore_archived_artifact(
        &mut self,
        artifact: ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            self.cant("Not connected to gateway.", cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let res = link
                .tell(ManageArtifact {
                    artifact,
                    action: ManageArtifactAction::RestoreArchived,
                })
                .await;
            let _ = this.update(cx, |shell, cx| match res {
                Ok(_) => shell.done_unseen("Restored artifact", cx),
                Err(err) => shell.cant(err.to_string(), cx),
            });
        })
        .detach();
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

    pub(crate) fn artifact_menu_lines(
        &self,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        cx: &App,
    ) -> Option<Vec<Line>> {
        let card_state = self.open_artifact_menu_state(artifact, place, cx);
        let (summary, is_pinned, can_pin, targets, ext_items, can_operate, active_thread) = {
            let hub = self.hub.read(cx);
            let index = &hub.index;
            let summary = index.artifacts.get(&artifact)?.clone();
            let is_archived = summary.archived_at_ms.is_some();
            let is_pinned = index.state.artifacts_pinned.get(&artifact) == Some(&true);
            let can_pin = is_pinned || !is_archived;

            let targets = move_targets(index, &summary);

            let ext_items: Vec<(String, String, &'static str)> = if !needs_a_newer_gateway(index) {
                places(index, Inside::Artifact)
                    .map(|p| {
                        let glance_says = card_state.as_ref().and_then(|s| {
                            s.glances
                                .iter()
                                .find(|(ext, _)| ext == &p.extension)
                                .map(|(_, says)| says.as_str())
                                .filter(|s| !s.is_empty())
                        });
                        let label = glance_says.unwrap_or(&p.name).to_owned();
                        let icon = if ui::has_icon(&p.icon) {
                            ui::known_icon(&p.icon)
                        } else {
                            "globe"
                        };
                        (p.extension.clone(), label, icon)
                    })
                    .collect()
            } else {
                Vec::new()
            };

            let can_operate = hub.may(meh_link::api::Scope::Operate);

            (
                summary,
                is_pinned,
                can_pin,
                targets,
                ext_items,
                can_operate,
                self.side.thread,
            )
        };

        let is_archived = summary.archived_at_ms.is_some();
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
                        shell.go_and_open_in_split(thread, tab_split.clone(), window, cx);
                    })
                });
                placement.push(Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open in full tab", move |shell, window, cx| {
                        shell.go_and_open(thread, tab_full.clone(), true, window, cx);
                    })
                });
            }
            ArtifactMenuPlace::SidebarPinned => {
                if active_thread.is_some() {
                    let tab_split = tab.clone();
                    let tab_full = tab.clone();
                    placement.push(Line {
                        icon: Some("columns-2"),
                        ..Line::new("Open in split", move |shell, window, cx| {
                            shell.open_split_tab(tab_split.clone(), SplitOpen::Pinned, window, cx);
                        })
                    });
                    placement.push(Line {
                        icon: Some("maximize-2"),
                        ..Line::new("Open in full tab", move |shell, window, cx| {
                            shell.open_tab_where(tab_full.clone(), true, window, cx);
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
                        shell.go_and_open_in_split(thread, tab_split.clone(), window, cx);
                    })
                });
                placement.push(Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open in full tab", move |shell, window, cx| {
                        shell.open_tab_in(thread, tab_full.clone(), true, window, cx);
                    })
                });
            }
            ArtifactMenuPlace::SplitTab { on_tab, .. } => {
                let key = Key::Artifact(artifact);
                let move_key = key.clone();
                placement.push(Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open in full tab", move |shell, window, cx| {
                        shell.move_split_to_tab(&move_key, window, cx);
                    })
                });
                if on_tab {
                    placement.push(Line {
                        icon: Some("x"),
                        ..Line::new("Close tab", move |shell, window, cx| {
                            shell.close_split_tab(&key, window, cx);
                        })
                    });
                }
            }
            ArtifactMenuPlace::MainTab { thread, on_tab } => {
                let key = Key::Artifact(artifact);
                let tab_split = tab.clone();
                let move_key = key.clone();
                placement.push(Line {
                    icon: Some("columns-2"),
                    ..Line::new("Open in split", move |shell, window, cx| {
                        if shell.side.thread == Some(thread) {
                            shell.move_main_tab_to_split(&move_key, None, window, cx);
                        } else {
                            shell.go_and_open_in_split(thread, tab_split.clone(), window, cx);
                        }
                    })
                });
                if on_tab {
                    let close_target = RowTab::Item { owner: thread, key };
                    placement.push(Line {
                        icon: Some("x"),
                        ..Line::new("Close tab", move |shell, window, cx| {
                            shell.close_row_tab(&close_target, window, cx);
                        })
                    });
                }
            }
            ArtifactMenuPlace::Standalone => {}
        }
        push_section(&mut all, placement);

        let mut primary: Vec<Line> = Vec::new();
        if can_operate {
            let ask_name = summary.name.clone();
            let thread = place.thread().filter(|tid| active_thread == Some(*tid));
            primary.push(Line {
                icon: Some("message-square"),
                ..Line::new("Ask about this", move |shell, window, cx| {
                    shell.handle_artifact_compose(
                        thread,
                        artifact,
                        ask_name.clone(),
                        meh_client::artifact_compose::ArtifactComposeAction::Ask,
                        None,
                        window,
                        cx,
                    );
                })
            });
        }

        let ext_lines: Vec<Line> = ext_items
            .into_iter()
            .map(|(ext_id, label, icon)| Line {
                icon: Some(icon),
                ..Line::new(label, move |shell, window, cx| {
                    shell.open_artifact_extension(artifact, ext_id.clone(), window, cx);
                })
            })
            .collect();
        if ext_lines.len() > 2 {
            primary.push(Line::submenu(
                "Extensions",
                Some(meh_client::icons::EXTENSIONS),
                ext_lines,
            ));
        } else {
            primary.extend(ext_lines);
        }

        if can_pin {
            primary.push(Line {
                icon: Some(if is_pinned { "pin-off" } else { "pin" }),
                ..Line::new(
                    if is_pinned {
                        "Unpin from sidebar"
                    } else {
                        "Pin to sidebar"
                    },
                    move |shell, window, cx| {
                        shell.pin_artifact(artifact, !is_pinned, window, cx);
                    },
                )
            });
        }
        if can_operate {
            let rename_name = summary.name.clone();
            primary.push(Line {
                icon: Some("pencil"),
                ..Line::new("Rename", move |shell, window, cx| {
                    shell.rename_artifact(artifact, &rename_name, window, cx);
                })
            });
        }
        push_section(&mut all, primary);

        let mut organize_inspect: Vec<Line> = Vec::new();
        if targets.len() >= 2 {
            let move_lines: Vec<Line> = targets
                .into_iter()
                .map(|dest| {
                    let target = dest.thread;
                    Line {
                        icon: Some(dest.icon),
                        ..Line::new(dest.name, move |shell, window, cx| {
                            shell.move_artifact(artifact, target, window, cx);
                        })
                    }
                })
                .collect();
            organize_inspect.push(Line::submenu("Move to", Some("arrow-right"), move_lines));
        } else if let Some(dest) = targets.into_iter().next() {
            let target = dest.thread;
            let label = dest.move_label();
            organize_inspect.push(Line {
                icon: Some(dest.icon),
                ..Line::new(label, move |shell, window, cx| {
                    shell.move_artifact(artifact, target, window, cx);
                })
            });
        }

        let mut inspect_lines = vec![
            Line {
                icon: Some("rotate-ccw-clock"),
                on: card_state.as_ref().is_some_and(|s| s.history_open),
                ..Line::new("Version history…", move |shell, window, cx| {
                    shell.run_artifact_card_action(
                        artifact,
                        place,
                        ArtifactCardMenuAction::OpenHistory,
                        window,
                        cx,
                    );
                })
            },
            Line {
                icon: Some("code"),
                on: card_state.as_ref().is_some_and(|s| s.source_open),
                ..Line::new("View source", move |shell, window, cx| {
                    shell.run_artifact_card_action(
                        artifact,
                        place,
                        ArtifactCardMenuAction::OpenSource,
                        window,
                        cx,
                    );
                })
            },
            Line {
                icon: Some("download"),
                ..Line::new("Export HTML…", move |shell, window, cx| {
                    shell.run_artifact_card_action(
                        artifact,
                        place,
                        ArtifactCardMenuAction::ExportHtml,
                        window,
                        cx,
                    );
                })
            },
        ];
        if let Some(state) = &card_state {
            let eval_allowed = state.eval_allowed;
            inspect_lines.push(Line::default());
            inspect_lines.push(Line {
                icon: Some("refresh-cw"),
                ..Line::new("Reload", move |shell, window, cx| {
                    shell.run_artifact_card_action(
                        artifact,
                        place,
                        ArtifactCardMenuAction::Reload,
                        window,
                        cx,
                    );
                })
            });
            inspect_lines.push(Line {
                icon: Some(if eval_allowed { "eye-off" } else { "eye" }),
                ..Line::new(
                    if eval_allowed {
                        "Pause inspection"
                    } else {
                        "Resume inspection"
                    },
                    move |shell, window, cx| {
                        shell.run_artifact_card_action(
                            artifact,
                            place,
                            ArtifactCardMenuAction::ToggleInspection,
                            window,
                            cx,
                        );
                    },
                )
            });
        }
        organize_inspect.push(Line::submenu("Inspect", Some("code"), inspect_lines));
        push_section(&mut all, organize_inspect);

        let archive_name = summary.name.clone();
        let delete_name = summary.name.clone();
        let lifecycle = vec![
            Line {
                icon: Some(if is_archived { "undo-2" } else { "archive" }),
                ..Line::new(
                    if is_archived {
                        "Restore artifact"
                    } else {
                        "Archive"
                    },
                    move |shell, window, cx| {
                        if is_archived {
                            shell.restore_archived_artifact(artifact, window, cx);
                        } else {
                            shell.archive_artifact(artifact, archive_name.clone(), window, cx);
                        }
                    },
                )
            },
            Line {
                icon: Some("trash"),
                danger: true,
                ..Line::new("Delete…", move |shell, window, cx| {
                    shell.confirm_delete_artifact(artifact, delete_name.clone(), window, cx);
                })
            },
        ];
        push_section(&mut all, lifecycle);

        Some(all)
    }

    pub(crate) fn show_item_tab_menu(
        &mut self,
        owner: ThreadId,
        key: Key,
        is_split: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = if is_split {
            let promote_key = key.clone();
            let close_key = key;
            vec![
                Line {
                    icon: Some("maximize-2"),
                    ..Line::new("Open in full tab", move |shell, window, cx| {
                        shell.move_split_to_tab(&promote_key, window, cx);
                    })
                },
                Line {
                    icon: Some("x"),
                    ..Line::new("Close tab", move |shell, window, cx| {
                        shell.close_split_tab(&close_key, window, cx);
                    })
                },
            ]
        } else {
            let move_key = key.clone();
            let close_target = RowTab::Item { owner, key };
            let mut lines = Vec::new();
            if self.side.thread == Some(owner) {
                lines.push(Line {
                    icon: Some("columns-2"),
                    ..Line::new("Open in split", move |shell, window, cx| {
                        shell.move_main_tab_to_split(&move_key, None, window, cx);
                    })
                });
            }
            lines.push(Line {
                icon: Some("x"),
                ..Line::new("Close tab", move |shell, window, cx| {
                    shell.close_row_tab(&close_target, window, cx);
                })
            });
            lines
        };
        self.show_menu(at, lines, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;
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
            "code",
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
            "pencil",
            "pin",
            "pin-off",
            "puzzle",
            "refresh-cw",
            "rotate-ccw-clock",
            "settings",
            "target",
            "trash",
            "undo-2",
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
        let sub = Line::submenu("Inspect", Some("code"), vec![child_on]);
        assert_eq!(sub.title, "Inspect");
        assert_eq!(sub.icon, Some("code"));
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
                                ArtifactMenuPlace::MainTab {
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
                                    titles.contains(&"Pin to sidebar"),
                                    "missing Pin to sidebar in {place:?}: {titles:?}"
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

                            shell.show_item_tab_menu(
                                project_thread,
                                Key::File("README.md".to_owned()),
                                true,
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let split_item_titles: Vec<String> = shell
                                .lines(cx)
                                .into_iter()
                                .map(|l| l.title)
                                .collect();
                            assert_eq!(split_item_titles, vec!["Open in full tab", "Close tab"]);
                            shell.leave_over(window, cx);

                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    if let Some(listed) = index.threads.get_mut(&project_thread) {
                                        listed.summary.other_prs = (102..=110)
                                            .map(|number| PullRequest {
                                                node: String::new(),
                                                number,
                                                title: format!("PR {number}"),
                                                url: format!(
                                                    "https://github.com/dcramer/meh/pull/{number}"
                                                ),
                                                state: PrState::Open,
                                                checks: Checks::None,
                                                changes_requested: false,
                                                status: PrStatus::Open,
                                            })
                                            .collect();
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
                            let many_pr_line = shell
                                .lines(cx)
                                .into_iter()
                                .find(|l| l.title == "Pull requests")
                                .expect("Pull requests submenu for >8 PRs");
                            assert_eq!(many_pr_line.inside.len(), 10);
                            assert!(
                                many_pr_line.icon.is_some(),
                                ">8 PRs submenu must keep its leading icon"
                            );
                            shell.leave_over(window, cx);

                            shell.show_item_tab_menu(
                                project_thread,
                                Key::File("README.md".to_owned()),
                                false,
                                point(px(20.), px(20.)),
                                window,
                                cx,
                            );
                            let main_item_titles: Vec<String> = shell
                                .lines(cx)
                                .into_iter()
                                .map(|l| l.title)
                                .collect();
                            assert_eq!(main_item_titles, vec!["Open in split", "Close tab"]);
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
                            let in_split_place = shell.artifact_menu_place_for_card(
                                artifact_id,
                                Some(project_thread),
                                true,
                            );
                            assert_eq!(
                                in_split_place,
                                ArtifactMenuPlace::SplitTab {
                                    thread: project_thread,
                                    on_tab: false,
                                }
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
        use crate::linux::mock_shell::{draws, runs_in_a_window};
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
                        });
                    })
                    .unwrap();
                draws(4, window, cx).await;

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                                panic!("async gateway failure must keep dialog open with error");
                            };
                            assert!(
                                !dialog.confirmation.waits,
                                "dialog must stop spinning after async gateway failure"
                            );
                            assert!(
                                dialog.confirmation.trouble.is_some(),
                                "async gateway failure must surface inline error"
                            );

                            shell.dismiss(window, cx);
                            assert!(shell.over.is_none());
                            assert_eq!(
                                shell.hub.read(cx).index.artifacts[&artifact_id].name,
                                "Status Board"
                            );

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
                        });
                    })
                    .unwrap();
            },
        );
    }
}
