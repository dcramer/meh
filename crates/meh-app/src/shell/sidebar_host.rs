use super::{
    At, Shell,
    view::{ComputedView as _, reused},
};
use crate::{
    app_state::AppState,
    overlays::{Kind, Line, Overlay},
    pane_resize::ResizeEdge,
    sidebar::{
        NEW_MENU, SidebarDrag, SidebarEvent, SidebarInputs, SidebarMenu, SidebarView,
        artifact_overflow_id,
    },
    tab_drag::{ActiveTabDrag, DragKind, DropTarget},
    ui::{Holes, Spots},
};
use gpui_kit::*;
use meh_client::{
    sidebar::{Group, Showing},
    spaces,
    tabs::Key,
};
use meh_desktop::prefs;
use meh_proto::id::ThreadId;

impl Shell {
    pub(super) fn new_sidebar(
        hub: &Entity<AppState>,
        shared: (Holes, Spots),
        kept: &prefs::Window,
        watching: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SidebarView> {
        let inputs = SidebarInputs {
            at: At::Nothing,
            shows_trouble: false,
            is_adding_a_device: false,
            is_conversation_covered: false,
            shown_artifacts: vec![],
            open_menu: None,
            drag: None,
        };
        let folded = kept.folded_groups.iter();
        let showing = Showing {
            other_expanded: kept.other_threads_open,
            folded_groups: folded.filter_map(|id| Group::from_id(id)).collect(),
            ..Showing::default()
        };
        let sidebar =
            cx.new(|cx| SidebarView::new(hub.clone(), shared, inputs, showing, window, cx));
        watching.extend([
            cx.subscribe_in(&sidebar, window, |shell, _, event, window, cx| {
                shell.sidebar_wants(event, window, cx);
            }),
            cx.observe_in(&cx.entity(), window, |shell, _, window, cx| {
                shell.sync_views(window, cx);
            }),
            cx.observe_window_bounds(window, |shell, window, cx| shell.sync_views(window, cx)),
        ]);
        sidebar
    }

    pub(super) fn sync_views(&self, window: &Window, cx: &mut Context<Self>) {
        let inputs = self.sidebar_inputs(window, cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_inputs(inputs, cx));
    }

    pub(super) fn sync_views_if_stale(&self, window: &Window, cx: &mut Context<Self>) {
        if *self.sidebar.read(cx).inputs() != self.sidebar_inputs(window, cx) {
            cx.defer_in(window, |shell, window, cx| shell.sync_views(window, cx));
        }
    }

    fn sidebar_inputs(&self, window: &Window, cx: &App) -> SidebarInputs {
        let shown = self.shown_keys(window).into_iter();
        let shown_artifacts = shown.filter_map(|key| match key {
            Key::Artifact(id) => Some(*id),
            _ => None,
        });
        SidebarInputs {
            at: self.at,
            shows_trouble: self.shows_trouble,
            is_adding_a_device: self.is_adding_a_device(),
            is_conversation_covered: self.is_conversation_covered(window),
            shown_artifacts: shown_artifacts.collect(),
            open_menu: self.open_sidebar_menu(),
            drag: self
                .active_tab_drag(cx)
                .map(|active| self.sidebar_drag(active, cx)),
        }
    }

    fn open_sidebar_menu(&self) -> Option<SidebarMenu> {
        match self.over.as_ref()? {
            Overlay::Notifications(_) => Some(SidebarMenu::Inbox),
            Overlay::List(list) => match list.kind {
                Kind::Devices => Some(SidebarMenu::Devices),
                Kind::Menu {
                    of: Some(NEW_MENU), ..
                } => Some(SidebarMenu::New),
                Kind::ThreadArtifacts { thread, .. } => Some(SidebarMenu::Artifacts(thread)),
                _ => list.thread().map(SidebarMenu::Thread),
            },
            _ => None,
        }
    }

    fn sidebar_drag(&self, active: &ActiveTabDrag, cx: &App) -> SidebarDrag {
        let drag = &active.drag;
        let pins_artifact = self.pinnable_dragged_artifact(drag, cx).is_some();
        let is_shown = |target: &DropTarget| match target {
            DropTarget::SidebarPin => pins_artifact,
            DropTarget::SidebarThread(_) | DropTarget::SidebarRow(_) => true,
            _ => false,
        };
        SidebarDrag {
            item: match drag.kind {
                DragKind::SidebarRow { item, .. } => Some(item),
                _ => None,
            },
            move_targets: active.move_targets.clone(),
            target: active.target.filter(is_shown),
            pins_artifact,
        }
    }

    pub(super) fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let fills = StyleRefinement::default().size_full();
        div()
            .relative()
            .flex_none()
            .w(px(self.widths(window).sidebar()))
            .h_full()
            .child(reused(&self.sidebar, fills, window))
            .child(self.render_edge(ResizeEdge::Sidebar, cx))
    }

    fn sidebar_wants(&mut self, event: &SidebarEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SidebarEvent::Go(at) => self.go(*at, window, cx),
            SidebarEvent::OpenPlace(place) => self.go_to_found(*place, window, cx),
            SidebarEvent::OpenConversation(thread) => {
                self.go_to_conversation(*thread, window, cx);
            }
            SidebarEvent::ToggleArtifactList(thread) => {
                self.toggle_artifact_list(*thread, window, cx);
            }
            SidebarEvent::OpenArtifact {
                thread,
                artifact,
                is_expanded,
            } => self.open_sidebar_artifact(*thread, *artifact, *is_expanded, window, cx),
            SidebarEvent::OpenPinnedArtifact(artifact) => {
                self.open_artifact_from_place(*artifact, window, cx);
            }
            SidebarEvent::LeaveSettings => self.leave_settings(window, cx),
            SidebarEvent::NewThread => self.new_thread(window, cx),
            SidebarEvent::AddProject => self.add_project(window, cx),
            SidebarEvent::ShowActivity => {
                self.show_activity(meh_client::activity::Asked::default(), window, cx);
            }
            SidebarEvent::ShowTrouble => self.show_trouble(window, cx),
            SidebarEvent::ToggleNewMenu => self.toggle_new_menu(window, cx),
            SidebarEvent::ToggleDevices => {
                if self.open_sidebar_menu() == Some(SidebarMenu::Devices) {
                    self.dismiss(window, cx);
                } else {
                    self.open_picker(Kind::Devices, window, cx);
                }
            }
            SidebarEvent::ToggleInbox => self.show_unread(window, cx),
            SidebarEvent::ShowThreadMenu { thread, at } => {
                self.show_thread_menu(*thread, *at, window, cx);
                self.menu_is_of(*thread);
            }
            SidebarEvent::ShowArtifactMenu {
                artifact,
                place,
                at,
            } => self.show_artifact_menu(*artifact, *place, *at, window, cx),
            SidebarEvent::UnpinPage(extension, page) => {
                self.pin_page(*extension, *page, false, cx);
            }
            SidebarEvent::FoldsChanged => self.keep_folds(cx),
            SidebarEvent::DragStarted(drag, ghost) => {
                self.begin_tab_drag((**drag).clone(), ghost.clone(), window, cx);
            }
        }
    }

    fn toggle_artifact_list(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_sidebar_menu() == Some(SidebarMenu::Artifacts(thread)) {
            return self.dismiss(window, cx);
        }
        let list = Kind::ThreadArtifacts {
            thread,
            at: self.spots.menu_from_the_left(artifact_overflow_id(thread)),
            shows_archived: false,
        };
        self.show_list(list, window, cx);
    }

    fn keep_folds(&mut self, cx: &mut Context<Self>) {
        let showing = self.sidebar.read(cx).showing();
        let is_other_open = showing.other_expanded;
        let folded = showing.folded_groups.iter();
        let folded = folded.map(|group| group.id().to_owned()).collect();
        self.keep(cx, |kept| {
            kept.other_threads_open = is_other_open;
            kept.folded_groups = folded;
        });
    }

    fn toggle_new_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_sidebar_menu() == Some(SidebarMenu::New) {
            return self.dismiss(window, cx);
        }
        let index = &self.hub.read(cx).index;
        let can_create_a_space = spaces::can_create(index);
        let automations_on = meh_client::automations::is_enabled(index);
        let mut lines = vec![Line {
            icon: Some("new-thread"),
            right: crate::keys::that(&crate::NewThread),
            ..Line::new("New thread", |shell, window, cx| {
                shell.new_thread(window, cx)
            })
        }];
        if can_create_a_space {
            lines.push(Line {
                icon: Some(meh_client::icons::SPACE),
                ..Line::new("New space", |shell, window, cx| shell.new_space(window, cx))
            });
        }
        if automations_on {
            lines.push(Line {
                icon: Some(meh_client::icons::AUTOMATIONS),
                ..Line::new("New automation", |shell, window, cx| {
                    shell.open_create_automation(None, window, cx)
                })
            });
        }
        let at = self.spots.menu_from_the_left(NEW_MENU);
        self.show_menu_of(NEW_MENU, at, lines, window, cx);
    }
}
