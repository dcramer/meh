mod content;
mod footer;
mod pages;
#[cfg(all(test, target_os = "linux"))]
mod redraw_tests;
#[cfg(all(test, target_os = "linux"))]
mod reorder_tests;
mod row_drag;
pub(crate) mod sky;

use crate::{
    app_state::AppState,
    icon_tiles, keys,
    motion::News,
    panel::{Region, artifact_menu::ArtifactMenuPlace},
    row_transitions::RowTransitions,
    shell::{
        At,
        view::{Computed, ComputedView},
    },
    tab_drag::{DragGhost, DraggedTab, DropTarget, ThreadRowRects, drag_ghost},
    theme::look,
    ui::{self, Holes, Spots, rows::needs_you},
};
use content::{
    ArtifactRow, Automations, Body, NewAction, RowContent, SectionContent, SettingsPage,
    SidebarArtifactHighlight, SidebarContent, Source, Threads, row_id,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::sidebar::{self, ArtifactOverflow, Direction, Group, Place, Row, Section, Showing};
use meh_link::api::SidebarItem;
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::{ArtifactId, ThreadId},
    thread::State,
};
use row_drag::{LineAt, SidebarRects};
use sky::Horizon;
use std::collections::BTreeSet;

pub(crate) use row_drag::RowDrop;

const BETWEEN: Pixels = px(1.);
const ABOVE_FIRST: Pixels = px(4.);
const LINE: Pixels = px(30.);
const DISCLOSURE: Pixels = px(24.);
const ROW: Pixels = px(30.);
const NEEDS_YOU_ROW: Pixels = px(46.);
const ICON_TILE: Pixels = px(20.);
const AROUND_WORDS: Pixels = px(7.);
const ROW_INSET: Pixels = px(8.);
const FOCUS_BORDER: Pixels = px(1.);
const TITLE: Pixels = px(20.);
const MORE: Pixels = px(22.);
const PAST_EDGE: Pixels = px(12.);
const DRAGGED_OPACITY: f32 = 0.45;
const SHORTEST_WITH_A_SKY: Pixels = px(560.);
pub(crate) const NEW_MENU: &str = "new-menu";
pub(crate) const NEW_MENU_BUTTON: &str = "new-menu-button";

pub(crate) fn artifact_overflow_id(thread: ThreadId) -> SharedString {
    format!("thread-art-more-link-{thread}").into()
}

pub(crate) fn icon_center() -> f32 {
    f32::from(ROW_INSET + FOCUS_BORDER + AROUND_WORDS + ICON_TILE / 2.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarMenu {
    New,
    Devices,
    Inbox,
    Thread(ThreadId),
    Artifacts(ThreadId),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SidebarDrag {
    pub item: Option<SidebarItem>,
    pub move_targets: BTreeSet<ThreadId>,
    pub target: Option<DropTarget>,
    pub pins_artifact: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SidebarInputs {
    pub at: At,
    pub shows_trouble: bool,
    pub is_adding_a_device: bool,
    pub is_conversation_covered: bool,
    pub shown_artifacts: Vec<ArtifactId>,
    pub open_menu: Option<SidebarMenu>,
    pub drag: Option<SidebarDrag>,
}

pub(crate) enum SidebarEvent {
    Go(At),
    OpenPlace(Place),
    OpenConversation(ThreadId),
    ToggleArtifactList(ThreadId),
    OpenArtifact {
        thread: ThreadId,
        artifact: ArtifactId,
        is_expanded: bool,
    },
    OpenPinnedArtifact(ArtifactId),
    LeaveSettings,
    NewThread,
    AddProject,
    ShowActivity,
    ShowTrouble,
    ToggleNewMenu,
    ToggleDevices,
    ToggleInbox,
    ShowThreadMenu {
        thread: ThreadId,
        at: Point<Pixels>,
    },
    ShowArtifactMenu {
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        at: Point<Pixels>,
    },
    UnpinPage(ExtensionId, Option<PageId>),
    FoldsChanged,
    DragStarted(Box<DraggedTab>, WeakEntity<DragGhost>),
}

pub(crate) struct SidebarView {
    hub: Entity<AppState>,
    holes: Holes,
    spots: Spots,
    window: WindowId,
    computed: Computed<SidebarInputs, SidebarContent>,
    showing: Showing,
    horizon: Horizon,
    news: News,
    scroll: ScrollHandle,
    places: RowTransitions,
    rects: SidebarRects,
    thread_rects: ThreadRowRects,
    pin_bounds: Region,
    #[cfg(all(test, target_os = "linux"))]
    renders: usize,
    _watching: Subscription,
}

impl EventEmitter<SidebarEvent> for SidebarView {}

impl ComputedView for SidebarView {
    type Inputs = SidebarInputs;
    type Content = SidebarContent;

    fn computed(&mut self) -> &mut Computed<SidebarInputs, SidebarContent> {
        &mut self.computed
    }

    fn compute(&mut self, cx: &App) -> SidebarContent {
        let hub = self.hub.read(cx);
        self.showing.open = self.computed.inputs().at.thread();
        self.showing.unsent = hub.not_sent();
        self.source(hub).content()
    }
}

impl SidebarView {
    pub fn new(
        hub: Entity<AppState>,
        (holes, spots): (Holes, Spots),
        inputs: SidebarInputs,
        mut showing: Showing,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let window = window.window_handle().window_id();
        let watching = cx.observe(&hub, |view, _, cx| view.refresh(cx));
        let content = {
            let hub = hub.read(cx);
            showing.open = inputs.at.thread();
            showing.unsent = hub.not_sent();
            let source = Source {
                hub,
                inputs: &inputs,
                showing: &showing,
                window,
            };
            source.content()
        };
        Self {
            hub,
            holes,
            spots,
            window,
            computed: Computed::new(inputs, content),
            showing,
            horizon: Horizon::default(),
            news: News::default(),
            scroll: ScrollHandle::new(),
            places: RowTransitions::default(),
            rects: SidebarRects::default(),
            thread_rects: ThreadRowRects::default(),
            pin_bounds: Region::default(),
            #[cfg(all(test, target_os = "linux"))]
            renders: 0,
            _watching: watching,
        }
    }

    fn source<'a>(&'a self, hub: &'a AppState) -> Source<'a> {
        Source {
            hub,
            inputs: self.computed.inputs(),
            showing: &self.showing,
            window: self.window,
        }
    }

    pub fn sections(&self, cx: &App) -> Vec<Section> {
        self.source(self.hub.read(cx)).sections()
    }

    pub fn top_of(&self, thread: ThreadId, cx: &App) -> Option<ThreadId> {
        sidebar::top_of(&self.hub.read(cx).index, &self.showing, thread)
    }

    pub fn inputs(&self) -> &SidebarInputs {
        self.computed.inputs()
    }

    pub fn showing(&self) -> &Showing {
        &self.showing
    }

    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        self.showing.other_expanded = false;
        self.showing.folded_groups.clear();
        self.refresh(cx);
    }

    fn render_settings(&self, pages: &[SettingsPage], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let pages = pages.iter().map(|its| {
            let page = its.page;
            ui::selectable_row(div().id(page.name()), page.name(), its.is_open, &look)
                .role(Role::Link)
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(11.))
                .rounded(ui::corner::CONTROL)
                .child(div().flex_1().child(page.name()))
                .children(its.needs_you.then(|| needs_you(cx)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SidebarEvent::Go(At::Settings(page)));
                }))
        });
        let pages: Vec<_> = pages.collect();
        let back = line(
            "threads-again",
            "arrow-left",
            "Back to threads",
            "",
            false,
            cx,
        )
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::LeaveSettings)));
        vec![
            div().px(px(8.)).pb(px(10.)).child(back).into_any_element(),
            div()
                .id("pages")
                .role(Role::Navigation)
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px(px(8.))
                .pb(px(12.))
                .child(div().flex().flex_col().gap(BETWEEN).children(pages))
                .into_any_element(),
        ]
    }

    fn render_threads(&self, threads: &Threads, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pins = self.render_pins(threads, cx);
        let has_pins = pins.is_some();
        let mut list = div()
            .id("threads")
            .role(Role::Navigation)
            .px(ROW_INSET)
            .pb(px(12.))
            .children(pins);
        if threads.takes_a_dragged_artifact {
            let drop = div().child(self.render_drop_to_pin(threads.is_pin_slot_lit, cx));
            list = list.child(self.places.label("drop", drop, cx));
        }
        if threads.can_add_a_first_project {
            list = list.child(
                line("add-project", "folder-plus", "Add a project", "", false, cx)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::AddProject))),
            );
        }
        let (mut is_after_pinned, mut pins_first) = (false, threads.takes_a_first_pin);
        for (index, section) in threads.sections.iter().enumerate() {
            let is_first = index == 0 && !has_pins && !threads.has_no_projects;
            if pins_first && section.group != Group::Spaces {
                pins_first = false;
                let drop = self.render_drop_to_pin(threads.is_pin_slot_lit, cx);
                let drop = div().pt(px(12.)).child(drop);
                list = list.child(self.places.label("drop", drop, cx));
            }
            let above = match section.group {
                _ if is_first => ABOVE_FIRST,
                group if is_after_pinned || group == Group::Pinned => px(12.),
                _ => px(14.),
            };
            is_after_pinned = section.group == Group::Pinned;
            list = list.child(self.render_section(section, above, threads.is_live, cx));
        }
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.spots.record("threads".into()))
            .child(ui::vertical_scroll("threads-area", &self.scroll, list).flex_1());
        let new_action = threads.new_action.as_ref();
        let automations = threads.automations.as_ref();
        let top = div()
            .px(ROW_INSET)
            .flex()
            .flex_col()
            .gap(BETWEEN)
            .children(new_action.map(|action| self.render_new_action(action, cx)))
            .children(automations.map(|its| render_automations(its, cx)));
        vec![top.into_any_element(), list.into_any_element()]
    }

    fn render_new_action(&self, action: &NewAction, cx: &mut Context<Self>) -> AnyElement {
        let (is_open, is_menu_open) = (action.is_open, action.is_menu_open);
        let action_line = line("new", "new-thread", "New thread", "", is_open, cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewThread)));
        if !action.has_menu {
            return action_line.into_any_element();
        }
        let look = look(cx);
        let caret = ui::selectable_row(div().id(NEW_MENU), "New…", is_menu_open, &look)
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .w(px(22.))
            .h(px(26.))
            .ml(px(-4.))
            .rounded(ui::corner::CONTROL)
            .relative()
            .child(self.spots.record(NEW_MENU_BUTTON.into()))
            .tooltip(ui::tip("New…", &self.holes))
            .child(
                ui::icon("chevron-down")
                    .size(px(14.))
                    .text_color(if is_menu_open {
                        look.text
                    } else if is_open {
                        look.quiet
                    } else {
                        look.faint
                    }),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleNewMenu)));
        action_line
            .relative()
            .when(is_menu_open && !is_open, |row| row.bg(look.hover))
            .child(self.spots.record(NEW_MENU.into()))
            .child(caret)
            .into_any_element()
    }

    fn render_drop_to_pin(&self, is_lit: bool, cx: &App) -> impl IntoElement + use<> {
        let look = look(cx);
        div()
            .relative()
            .mt(px(8.))
            .mx(px(-4.))
            .h(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(ui::corner::CARD)
            .bg(if is_lit { look.pick } else { look.hover })
            .text_color(look.quiet)
            .child("Drop here to pin")
            .child(self.record_pin_bounds())
            .child(self.record_rect(Group::Pinned, None))
    }

    fn render_section(
        &self,
        section: &SectionContent,
        above: Pixels,
        is_live: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let group = section.group;
        let id = group.id();
        let header = (!section.name.is_empty()).then(|| {
            let row = render_section_toggle(section, cx);
            self.places.label(format!("name-{id}"), row, cx)
        });
        let rows = section.rows.iter();
        let rows: Vec<_> = rows
            .map(|row| self.render_row(row, group, is_live, cx))
            .collect();
        div()
            .id(SharedString::from(format!("rows-{id}")))
            .relative()
            .flex()
            .flex_col()
            .gap(BETWEEN)
            .mt(above)
            .when(section.is_drop_lit, |it| {
                it.rounded(ui::corner::CARD).bg(look(cx).pick)
            })
            .child(self.record_rect(group, None))
            .children(header)
            .children(rows)
            .when(section.has_line_below, |it| {
                it.child(row_drag::line(LineAt::Bottom, cx))
            })
    }

    fn toggle_section(&mut self, group: Group, cx: &mut Context<Self>) {
        if group == Group::Other {
            self.showing.other_expanded = !self.showing.other_expanded;
        } else if !self.showing.folded_groups.remove(&group) {
            self.showing.folded_groups.insert(group);
        }
        self.refresh(cx);
        cx.emit(SidebarEvent::FoldsChanged);
    }

    fn render_tile(
        &self,
        row: &Row,
        group: SharedString,
        (base_ground, hover_ground): (Rgba, Rgba),
        is_live: bool,
        cx: &App,
    ) -> AnyElement {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let tile = match &row.space {
            Some(space) => icon_tiles::space_tile(&space.icon, ICON_TILE, hub, cx),
            None => icon_tiles::project_tile_sized(&row.project_icon, ICON_TILE, hub, cx),
        };
        ui::tile_with_corner_mark(
            tile,
            ICON_TILE,
            ui::CornerBadge {
                state: row.state,
                is_live,
                id: SharedString::from(format!("mark-{}", row.thread)),
                news: Some(&self.news),
                ground: base_ground,
                hover: Some((group, hover_ground)),
            },
            &look,
            cx,
        )
        .id(SharedString::from(format!("project-icon-{}", row.thread)))
        .when(row.space.is_none(), |it| {
            it.tooltip(ui::tip(row.project_name.clone(), &self.holes))
        })
        .into_any_element()
    }

    fn render_artifacts_toggle(&self, its: &RowContent, cx: &mut Context<Self>) -> Stateful<Div> {
        let (thread, is_space) = (its.row.thread, its.row.space.is_some());
        let is_active = its.are_artifacts_active;
        let (icon, does) = match its.artifacts {
            Some(_) => ("chevron-down", "Collapse"),
            None => ("chevron-right", "Expand"),
        };
        let id = SharedString::from(format!("thread-art-fold-{thread}"));
        let label = format!("{does} {} artifacts", its.row.title);
        ui::icon_button(id, icon, label, &self.holes, cx)
            .size(px(18.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                let showing = &mut view.showing;
                showing.toggle_artifacts_expanded(thread, is_space, is_active);
                view.refresh(cx);
            }))
    }

    fn render_row(
        &self,
        its: &RowContent,
        section: Group,
        is_live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let row = &its.row;
        let (thread, item) = (row.thread, row.item);
        let (is_selected, has_menu) = (its.is_selected, its.has_menu);
        let is_picked = its.is_lit || its.is_drop_lit;
        let group = SharedString::from(format!("row-{thread}"));
        let title = SharedString::from(row.title.clone());
        let within = match &row.space {
            Some(_) => ", space".to_owned(),
            None => format!(", in {}", row.project_name),
        };
        let state = match row.says {
            "" => String::new(),
            says => format!(", {says}"),
        };
        let is_for_you = row.state.is_for_you();
        let id = its.id();
        let (menu_spot, key_spot) = (id.clone(), id.clone());
        let base_ground = if is_picked {
            look.pick
        } else if has_menu {
            look.hover
        } else {
            look.rail
        };
        let hover_ground = if is_picked { look.pick } else { look.hover };
        let tile = self.render_tile(row, group.clone(), (base_ground, hover_ground), is_live, cx);
        let artifacts_toggle =
            (row.total_artifacts > 0).then(|| self.render_artifacts_toggle(its, cx));
        let trailing = (row.pr.is_some() || !row.detail.is_empty()).then(|| {
            let pr = row.pr.as_ref();
            div()
                .flex_none()
                .text_size(ui::text::NOTE)
                .font_weight(FontWeight::NORMAL)
                .text_color(look.faint)
                .font_features(ui::even_digits())
                .flex()
                .items_center()
                .gap(px(5.))
                .children(pr.map(|pr| ui::pr(pr.icon, pr.tone, &look).size(px(12.))))
                .when(!row.detail.is_empty(), |it| it.child(row.detail.clone()))
        });
        let more_id = SharedString::from(format!("menu-{thread}"));
        let more = ui::icon_button(more_id, "ellipsis", "More", &self.holes, cx)
            .size(MORE)
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                let at = view.spots.menu(menu_spot.clone());
                cx.emit(SidebarEvent::ShowThreadMenu { thread, at });
            }));
        let at_rest = |it: Div| {
            if has_menu {
                it.invisible()
            } else {
                it.group_hover(group.clone(), |style| style.invisible())
            }
        };
        let pointed_at = |it: Div| {
            if has_menu {
                it
            } else {
                it.invisible()
                    .group_hover(group.clone(), |style| style.visible())
            }
        };
        let asks = row.asks.as_ref().filter(|_| row.state == State::NeedsYou);
        let asks_line = asks.map(|asks| {
            div()
                .h(px(16.))
                .text_size(ui::text::NOTE)
                .font_weight(FontWeight::NORMAL)
                .text_color(look.quiet)
                .truncate()
                .child(asks.clone())
        });
        let is_two_line = asks_line.is_some();
        let line = ui::selectable_row(
            div().id(id.clone()),
            format!("{}{within}{state}", row.title),
            is_picked,
            &look,
        )
        .role(Role::Link)
        .group(group.clone())
        .relative()
        .flex()
        .when(is_two_line, |it| it.items_start().pt(px(5.)))
        .when(!is_two_line, |it| it.items_center())
        .gap(px(9.))
        .h(if is_two_line { NEEDS_YOU_ROW } else { ROW })
        .px(AROUND_WORDS)
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::CONTROL)
        .text_color(if its.is_lit || is_for_you {
            look.text
        } else {
            look.thread
        })
        .when(is_for_you, |line| line.font_weight(FontWeight::SEMIBOLD))
        .when(has_menu && !its.is_lit, |line| line.bg(look.hover))
        .child(self.spots.record(id.into()))
        .children(its.is_drop_target.then(|| self.record_thread_rect(thread)))
        .child(self.record_rect(section, Some(item)))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(TITLE)
                        .child(at_rest(
                            div().flex_1().min_w_0().truncate().child(title.clone()),
                        ))
                        .children(trailing.map(at_rest))
                        .child(pointed_at(
                            div()
                                .flex()
                                .items_center()
                                .min_w_0()
                                .absolute()
                                .left_0()
                                .right(MORE)
                                .h(TITLE)
                                .child(div().min_w_0().truncate().child(title)),
                        ))
                        .child(pointed_at(
                            div()
                                .absolute()
                                .right(px(-3.))
                                .top((TITLE - MORE) / 2.)
                                .child(more),
                        )),
                )
                .children(asks_line),
        )
        .children(artifacts_toggle)
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
            if opens_menu(&event.keystroke) {
                cx.stop_propagation();
                let at = view.spots.menu(key_spot.clone());
                cx.emit(SidebarEvent::ShowThreadMenu { thread, at });
            } else if let Some(direction) = keys::move_direction(&event.keystroke) {
                cx.stop_propagation();
                view.move_row(item, direction, cx);
            }
        }))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(match is_selected {
                true => SidebarEvent::OpenConversation(thread),
                false => SidebarEvent::Go(At::Thread(thread)),
            });
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                let at = event.position;
                cx.emit(SidebarEvent::ShowThreadMenu { thread, at });
            }),
        )
        .when(its.is_dragged, |line| line.opacity(DRAGGED_OPACITY))
        .when_some(its.drag.clone(), |line, drag| {
            line.on_drag(drag, self.drag_ghost(cx))
        });
        let artifacts = its.artifacts.as_ref();
        let artifacts = artifacts.map(|all| self.render_artifacts(its, all, cx));
        let wrapped = div()
            .flex()
            .flex_col()
            .child(line)
            .children(artifacts)
            .when(its.has_line_above, |it| {
                it.child(row_drag::line(LineAt::Top, cx))
            });
        self.places
            .row(thread.to_string(), wrapped, look.rail, cx)
            .into_any_element()
    }

    fn render_artifacts(
        &self,
        its: &RowContent,
        artifacts: &[ArtifactRow],
        cx: &mut Context<Self>,
    ) -> Div {
        let thread = its.row.thread;
        let overflow = sidebar::artifact_overflow(artifacts.len(), its.row.total_artifacts);
        let rows = artifacts.iter();
        let rows: Vec<_> = rows
            .map(|artifact| self.render_artifact(thread, artifact, cx))
            .collect();
        div()
            .ml(px(17.))
            .pl(px(10.))
            .my(px(2.))
            .border_l_1()
            .border_color(look(cx).line)
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(rows)
            .children(overflow.map(|overflow| self.render_overflow(its, overflow, cx)))
    }

    fn render_overflow(
        &self,
        its: &RowContent,
        overflow: ArtifactOverflow,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let thread = its.row.thread;
        let label = overflow.label();
        let spot = artifact_overflow_id(thread);
        ui::quiet_row(div().id(spot.clone()), label.clone(), &look)
            .relative()
            .flex()
            .items_center()
            .h(px(24.))
            .px(px(6.))
            .rounded(ui::corner::CONTROL)
            .text_size(ui::text::NOTE)
            .when(its.is_artifact_list_open, |row| {
                row.bg(look.hover).text_color(look.text)
            })
            .child(self.spots.record(spot.into()))
            .on_click(cx.listener(move |view, _, _, cx| {
                let shows_all = match overflow {
                    ArtifactOverflow::ShowMore(_) => true,
                    ArtifactOverflow::ShowLess => false,
                    ArtifactOverflow::ShowAll(_) => {
                        return cx.emit(SidebarEvent::ToggleArtifactList(thread));
                    }
                };
                view.showing.set_artifacts_showing_all(thread, shows_all);
                view.refresh(cx);
            }))
            .child(label)
    }

    fn render_artifact(
        &self,
        thread: ThreadId,
        its: &ArtifactRow,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let artifact = its.artifact.id;
        let name = SharedString::from(its.artifact.name.clone());
        let highlight = its.highlight;
        let is_lit = highlight != SidebarArtifactHighlight::None;
        let group = SharedString::from(format!("space-art-{thread}-{artifact}"));
        let spot = SharedString::from(format!("space-art-row-{artifact}"));
        let place = ArtifactMenuPlace::SidebarSpace { thread };
        let more_id = SharedString::from(format!("space-art-more-{artifact}"));
        let more = ui::icon_button(more_id, "ellipsis", "More", &self.holes, cx)
            .size(px(20.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let row = ui::selectable_row(
            div().id(spot.clone()),
            name.clone(),
            highlight == SidebarArtifactHighlight::Main,
            &look,
        )
        .role(Role::Link)
        .when(highlight == SidebarArtifactHighlight::Split, |row| {
            row.bg(look.hover)
        })
        .group(group.clone())
        .relative()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(26.))
        .px(px(6.))
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::NOTE)
        .text_color(if is_lit { look.text } else { look.quiet })
        .child(self.spots.record(spot.clone().into()))
        .child(
            ui::icon(ui::known_icon(&its.artifact.icon))
                .size(px(13.))
                .flex_none()
                .text_color(if is_lit { look.text } else { look.quiet }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .when(its.artifact.has_errors, |el| {
                    el.child(ui::dot(look.failed).size(px(5.5)).flex_none())
                })
                .child(
                    div()
                        .flex_none()
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .child(show_artifact_menu_on_click(
                            more,
                            artifact,
                            place,
                            spot.clone(),
                            cx,
                        )),
                ),
        )
        .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
            let modifiers = event.modifiers();
            let is_expanded = modifiers.secondary(cx) || modifiers.control;
            cx.emit(SidebarEvent::OpenArtifact {
                thread,
                artifact,
                is_expanded,
            });
        }));
        self.artifact_menu_and_drag(row, artifact, place, spot, its.drag.clone(), cx)
    }

    fn artifact_menu_and_drag(
        &self,
        row: Stateful<Div>,
        artifact: ArtifactId,
        place: ArtifactMenuPlace,
        spot: SharedString,
        drag: Option<DraggedTab>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row.on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
            if opens_menu(&event.keystroke) {
                cx.stop_propagation();
                let at = view.spots.menu(spot.clone());
                cx.emit(SidebarEvent::ShowArtifactMenu {
                    artifact,
                    place,
                    at,
                });
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.emit(SidebarEvent::ShowArtifactMenu {
                    artifact,
                    place,
                    at: event.position,
                });
            }),
        )
        .when_some(drag, |row, drag| row.on_drag(drag, self.drag_ghost(cx)))
    }

    fn drag_ghost(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<DragGhost> + 'static
    {
        let view = cx.weak_entity();
        drag_ghost(self.holes.clone(), move |drag, ghost, _, cx| {
            let _ = view.update(cx, |_, cx| {
                cx.emit(SidebarEvent::DragStarted(Box::new(drag), ghost));
            });
        })
    }

    fn move_row(&mut self, item: SidebarItem, direction: Direction, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some(moved) = hub.move_by_one(&self.showing, item, direction) else {
            return;
        };
        self.scroll_to_neighbor(item, direction, cx);
        let hub = self.hub.clone();
        hub.update(cx, |hub, cx| hub.move_in_sidebar(moved, cx));
    }

    fn scroll_to_neighbor(&self, item: SidebarItem, direction: Direction, cx: &App) {
        let sections = self.sections(cx);
        let mut rows = sections.iter().flat_map(|section| &section.rows);
        let moved = rows.find(|row| row.item == item).map(|row| row.thread);
        let Some(neighbor) = sidebar::next(&sections, moved, direction) else {
            return;
        };
        let (row, list) = (self.spots.of(row_id(neighbor)), self.spots.of("threads"));
        let above = (list.top() - row.top() + PAST_EDGE).max(px(0.));
        let below = (row.bottom() - list.bottom() + PAST_EDGE).max(px(0.));
        let mut offset = self.scroll.offset();
        offset.y += above - below;
        self.scroll.set_offset(offset);
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(test, target_os = "linux"))]
        {
            self.renders += 1;
        }
        self.forget_places();
        let content = self.computed.content();
        let body = match &content.body {
            Body::Settings(pages) => self.render_settings(pages, cx),
            Body::Threads(threads) => self.render_threads(threads, cx),
        };
        let sky = (window.viewport_size().height >= SHORTEST_WITH_A_SKY).then(|| {
            self.horizon
                .render(content.needs_you, content.is_new_thread, cx)
        });
        let connection = content.connection.as_ref();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui::text::CONTROL)
            .children(body)
            .children(sky)
            .children(connection.map(|its| footer::connection_line(its, content.shows_trouble, cx)))
            .child(self.render_footer(&content.footer, cx))
    }
}

fn opens_menu(pressed: &Keystroke) -> bool {
    pressed.key == "menu" || (pressed.key == "f10" && pressed.modifiers.shift)
}

fn show_artifact_menu_on_click(
    button: Stateful<Div>,
    artifact: ArtifactId,
    place: ArtifactMenuPlace,
    spot: SharedString,
    cx: &mut Context<SidebarView>,
) -> Stateful<Div> {
    button.on_click(cx.listener(move |view, _, _, cx| {
        cx.stop_propagation();
        let at = view.spots.menu(spot.clone());
        cx.emit(SidebarEvent::ShowArtifactMenu {
            artifact,
            place,
            at,
        });
    }))
}

fn render_automations(its: &Automations, cx: &mut Context<SidebarView>) -> Stateful<Div> {
    let look = look(cx);
    let (is_open, needs_attention) = (its.is_open, its.needs_attention);
    let count_badge = (its.unreviewed > 0).then(|| {
        div()
            .flex_none()
            .px(px(6.))
            .py(px(1.))
            .rounded_full()
            .bg(look.raise_2)
            .text_size(ui::text::NOTE)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if needs_attention {
                look.failed
            } else {
                look.news
            })
            .child(its.unreviewed.to_string())
    });
    let lead: AnyElement = div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .size(ICON_TILE)
        .child(if needs_attention {
            div()
                .size(px(7.))
                .rounded_full()
                .bg(look.failed)
                .into_any_element()
        } else {
            ui::icon(meh_client::icons::AUTOMATIONS)
                .size(px(16.))
                .text_color(if is_open { look.text } else { look.quiet })
                .into_any_element()
        })
        .into_any_element();
    ui::selectable_row(div().id("automations-rail"), "Automations", is_open, &look)
        .role(Role::Link)
        .flex()
        .items_center()
        .gap(px(9.))
        .h(LINE)
        .px(AROUND_WORDS)
        .rounded(ui::corner::CONTROL)
        .when(its.unreviewed > 0 || needs_attention, |row| {
            row.font_weight(FontWeight::SEMIBOLD).text_color(look.text)
        })
        .child(lead)
        .child(div().flex_1().min_w_0().truncate().child("Automations"))
        .children(count_badge)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Go(At::Automations))))
}

fn render_section_toggle(section: &SectionContent, cx: &mut Context<SidebarView>) -> Div {
    let look = look(cx);
    let group = section.group;
    let is_folded = section.is_folded;
    let does = if is_folded { "Expand" } else { "Collapse" };
    let chevron = if is_folded {
        "chevron-right"
    } else {
        "chevron-down"
    };
    let row_id = SharedString::from(format!("fold-{}", group.id()));
    let group_name = SharedString::from(format!("section-head-{}", group.id()));
    let hidden_urgent = section
        .hides
        .filter(|hidden| is_folded && hidden.state.is_for_you());
    let hidden_mark = hidden_urgent.map(|hidden| ui::mark(hidden.state, false, &look, cx));
    let accessible_name = match hidden_urgent {
        Some(hidden) if !hidden.says.is_empty() => {
            format!("{does} {}, {}", section.name, hidden.says)
        }
        _ => format!("{does} {}", section.name),
    };
    let show_chevron_at_rest = is_folded || group == Group::Other;
    let chevron_el = ui::icon(chevron).size(px(11.)).text_color(look.faint);
    let chevron_wrap = div()
        .flex_none()
        .when(!show_chevron_at_rest, |el| {
            el.invisible()
                .group_hover(group_name.clone(), |el| el.visible())
        })
        .child(chevron_el);
    div().child(
        ui::quiet_row(div().id(row_id), accessible_name, &look)
            .group(group_name)
            .flex()
            .items_center()
            .gap(px(5.))
            .h(DISCLOSURE)
            .px(AROUND_WORDS)
            .rounded(ui::corner::CONTROL)
            .text_size(ui::text::NOTE)
            .font_weight(FontWeight::MEDIUM)
            .child(div().min_w_0().truncate().child(section.name.clone()))
            .child(chevron_wrap)
            .children(hidden_mark)
            .on_click(cx.listener(move |view, _, _, cx| view.toggle_section(group, cx))),
    )
}

fn line(
    id: impl Into<ElementId>,
    icon: &'static str,
    title: impl Into<SharedString>,
    right: &str,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    line_with_unread(id, (icon, None), title, right, on, None, cx)
}

fn line_with_unread(
    id: impl Into<ElementId>,
    (icon, unread): (&'static str, Option<meh_proto::ui::PageUnread>),
    title: impl Into<SharedString>,
    right: &str,
    on: bool,
    group: Option<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let (look, title) = (look(cx), title.into());
    let ground = if on { look.pick } else { look.rail };
    let hover = (!on)
        .then(|| group.clone().map(|group| (group, look.hover)))
        .flatten();
    ui::selectable_row(div().id(id), title.clone(), on, &look)
        .when_some(group, |line, group| line.group(group))
        .flex()
        .items_center()
        .gap(px(9.))
        .h(LINE)
        .px(AROUND_WORDS)
        .rounded(ui::corner::CONTROL)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .size(ICON_TILE)
                .child(ui::icon_with_dot(
                    icon,
                    px(16.),
                    look.quiet,
                    unread,
                    (ground, hover),
                    &look,
                )),
        )
        .child(div().min_w_0().truncate().child(title))
        .when(!right.is_empty(), |line| {
            line.child(
                div()
                    .ml_auto()
                    .text_color(look.faint)
                    .text_size(ui::text::NOTE)
                    .child(right.to_owned()),
            )
        })
}

#[cfg(all(test, target_os = "linux"))]
impl SidebarView {
    fn threads(&self) -> Option<&Threads> {
        match &self.computed.content().body {
            Body::Threads(threads) => Some(threads),
            Body::Settings(_) => None,
        }
    }

    fn takes_a_dragged_artifact(&self) -> bool {
        self.threads()
            .is_some_and(|threads| threads.takes_a_dragged_artifact)
    }

    fn highlight_of(&self, artifact: ArtifactId) -> SidebarArtifactHighlight {
        let sections = self.threads().into_iter().flat_map(|its| &its.sections);
        let rows = sections.flat_map(|section| &section.rows);
        let mut all = rows.filter_map(|row| row.artifacts.as_ref()).flatten();
        all.find(|its| its.artifact.id == artifact)
            .map_or(SidebarArtifactHighlight::None, |its| its.highlight)
    }

    fn expand_artifacts(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.showing.expanded_artifacts.insert(thread);
        self.refresh(cx);
    }

    pub fn showing_mut(&mut self) -> &mut Showing {
        &mut self.showing
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        linux::mock_shell::{draws, runs_in_a_window, until},
        overlays::{Kind, Overlay},
        shell::Shell,
        tab_drag::DropTarget,
    };
    use meh_client::sidebar::Page;
    use meh_client_mock::Scenario;
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactSummary},
        id::ArtifactId,
    };
    use std::prelude::v1::test;

    #[test]
    fn settings_keeps_the_sidebar_footer() {
        runs_in_a_window(
            "sidebar::tests::settings_keeps_the_sidebar_footer",
            Default::default(),
            async move |shell, window, cx| {
                draws(2, window, cx).await;
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.spots.forget(&["devices", "bell"]);
                            shell.go(At::Settings(Page::General), window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (has_devices, has_bell) = window
                    .update(cx, |_, _, cx| {
                        let shell = shell.read(cx);
                        (
                            shell.spots.width_of("devices") > px(0.),
                            shell.spots.width_of("bell") > px(0.),
                        )
                    })
                    .unwrap();
                assert!(has_devices, "Devices trigger stays in the Settings sidebar");
                assert!(has_bell, "Inbox bell stays in the Settings sidebar");
            },
        );
    }

    #[test]
    fn dragging_sidebar_artifact_to_pinned_slot_pins_it() {
        runs_in_a_window(
            "sidebar::tests::dragging_sidebar_artifact_to_pinned_slot_pins_it",
            Scenario::Spaces,
            async move |shell, window, cx| {
                draws(2, window, cx).await;
                window
                    .update(cx, |_, window, _| window.resize(size(px(1100.), px(600.))))
                    .unwrap();
                draws(2, window, cx).await;
                let artifact_id = ArtifactId::made_at(42);
                let (_space_id, space_thread, other_thread) = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let (space_id, space_thread, other_thread) = {
                                let hub = shell.hub.read(cx);
                                let (&space_id, space) = hub
                                    .index
                                    .spaces
                                    .iter()
                                    .find(|(_, s)| s.name == "Home")
                                    .expect("Home space");
                                let other = hub
                                    .index
                                    .threads
                                    .keys()
                                    .copied()
                                    .find(|t| *t != space.thread_id)
                                    .expect("another thread");
                                (space_id, space.thread_id, other)
                            };
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.insert(
                                        artifact_id,
                                        ArtifactSummary {
                                            id: artifact_id,
                                            kind: ArtifactKind::Widget,
                                            owner: space_thread,
                                            owner_device: None,
                                            ownership_generation: 0,
                                            name: "Budget".to_owned(),
                                            icon: Some("layout-grid".to_owned()),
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
                                });
                                cx.notify();
                            });
                            shell.go(At::Thread(space_thread), window, cx);
                            (space_id, space_thread, other_thread)
                        })
                    })
                    .unwrap();
                draws(3, window, cx).await;

                let dispatch = |input: PlatformInput, cx: &mut AsyncApp| {
                    window
                        .update(cx, |_, window, cx| window.dispatch_event(input, cx))
                        .unwrap();
                };
                let space_spot = SharedString::from(format!("space-art-row-{artifact_id}"));
                let pinned_spot = SharedString::from(format!("artifact-{artifact_id}"));

                let start = window
                    .update(cx, |_, _, cx| {
                        let b = shell.read(cx).spots.bounds_of(space_spot.clone());
                        assert!(b.size.width > px(0.), "sidebar artifact row is laid out");
                        b.center()
                    })
                    .unwrap();
                dispatch(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: start,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(start.x, start.y - px(12.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(3, window, cx).await;

                let pin_bounds = window
                    .update(cx, |_, _, cx| {
                        let s = shell.read(cx);
                        assert!(
                            s.active_tab_drag(cx).is_some(),
                            "sidebar artifact drag is active"
                        );
                        s.sidebar
                            .read(cx)
                            .pin_bounds()
                            .expect("Drop here to pin bounds are recorded")
                    })
                    .unwrap();
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: pin_bounds.center(),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(2, window, cx).await;
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| shell.read(cx).tab_drag_target(cx))
                        .unwrap(),
                    Some(DropTarget::SidebarPin)
                );
                dispatch(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: pin_bounds.center(),
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
                draws(3, window, cx).await;

                let pinned = window
                    .update(cx, |_, _, cx| {
                        shell
                            .read(cx)
                            .hub
                            .read(cx)
                            .index
                            .state
                            .artifacts_pinned
                            .get(&artifact_id)
                            .copied()
                    })
                    .unwrap();
                assert_eq!(pinned, Some(true), "artifact is pinned after drop");

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.sidebar.update(cx, |sidebar, cx| {
                                sidebar.expand_artifacts(space_thread, cx)
                            });
                            shell.go(At::Thread(other_thread), window, cx);
                        });
                    })
                    .unwrap();
                draws(3, window, cx).await;
                assert_ne!(space_thread, other_thread);

                let pinned_start = window
                    .update(cx, |_, _, cx| {
                        let b = shell.read(cx).spots.bounds_of(pinned_spot.clone());
                        assert!(b.size.width > px(0.), "pinned artifact row is laid out");
                        b.center()
                    })
                    .unwrap();
                dispatch(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: pinned_start,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(pinned_start.x + px(14.), pinned_start.y),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(3, window, cx).await;

                let (dragging_pin_slot, viewport) = window
                    .update(cx, |_, window, cx| {
                        (
                            shell.read(cx).sidebar.read(cx).takes_a_dragged_artifact(),
                            window.viewport_size(),
                        )
                    })
                    .unwrap();
                assert!(
                    !dragging_pin_slot,
                    "already-pinned artifact does not show Drop here to pin"
                );
                let side_point = point(viewport.width - px(40.), viewport.height / 2.);
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: side_point,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(2, window, cx).await;
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| shell.read(cx).tab_drag_target(cx))
                        .unwrap(),
                    Some(DropTarget::Side)
                );
                dispatch(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: side_point,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
                draws(3, window, cx).await;
                let opened_in_split = window
                    .update(cx, |_, _, cx| {
                        shell
                            .read(cx)
                            .side
                            .tabs
                            .split_active_key()
                            .is_some_and(|key| {
                                matches!(key, meh_client::tabs::Key::Artifact(id) if *id == artifact_id)
                            })
                    })
                    .unwrap();
                assert!(
                    opened_in_split,
                    "dragging pinned sidebar artifact into side slot opens it in split"
                );

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.pin_artifact(artifact_id, false, window, cx);
                            shell.close_tab(
                                &meh_client::tabs::Key::Artifact(artifact_id),
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(3, window, cx).await;

                let space_start = window
                    .update(cx, |_, _, cx| {
                        shell.read(cx).spots.bounds_of(space_spot.clone()).center()
                    })
                    .unwrap();
                dispatch(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: space_start,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(space_start.x, space_start.y - px(12.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(3, window, cx).await;

                let pin_bounds = cx
                    .update(|cx| shell.read(cx).sidebar.read(cx).pin_bounds())
                    .expect("Drop here to pin bounds are recorded");
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: side_point,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(2, window, cx).await;
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| shell.read(cx).tab_drag_target(cx))
                        .unwrap(),
                    Some(DropTarget::Side),
                    "sidebar artifact can also target the active thread's side slot"
                );
                dispatch(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: pin_bounds.center(),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
                draws(2, window, cx).await;
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| shell.read(cx).tab_drag_target(cx))
                        .unwrap(),
                    Some(DropTarget::SidebarPin)
                );
                dispatch(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: pin_bounds.center(),
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
                draws(3, window, cx).await;
                let pinned_again = window
                    .update(cx, |_, _, cx| {
                        shell
                            .read(cx)
                            .hub
                            .read(cx)
                            .index
                            .state
                            .artifacts_pinned
                            .get(&artifact_id)
                            .copied()
                    })
                    .unwrap();
                assert_eq!(
                    pinned_again,
                    Some(true),
                    "artifact is pinned even when dragging from another screen"
                );
            },
        );
    }

    #[test]
    fn dropping_a_pinned_artifact_on_a_thread_moves_it_there() {
        use crate::linux::mock_shell::until;

        runs_in_a_window(
            "sidebar::tests::dropping_a_pinned_artifact_on_a_thread_moves_it_there",
            Scenario::Spaces,
            async move |shell, window, cx| {
                let (artifact, owner) = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let found = shell
                                .hub
                                .read(cx)
                                .index
                                .artifacts
                                .values()
                                .find(|it| it.archived_at_ms.is_none())
                                .map(|it| (it.id, it.owner))
                                .expect("the mock has an artifact");
                            shell.pin_artifact(found.0, true, window, cx);
                            found
                        })
                    })
                    .unwrap();
                until(cx, "the pin", |cx| {
                    let hub = shell.read(cx).hub.read(cx);
                    (hub.index.state.artifacts_pinned.get(&artifact) == Some(&true)).then_some(())
                })
                .await;
                draws(3, window, cx).await;

                let start = window
                    .update(cx, |_, _, cx| {
                        let spot = SharedString::from(format!("artifact-{artifact}"));
                        shell.read(cx).spots.bounds_of(spot).center()
                    })
                    .unwrap();
                let dispatch = |input: PlatformInput, cx: &mut AsyncApp| {
                    window
                        .update(cx, |_, window, cx| window.dispatch_event(input, cx))
                        .unwrap();
                };
                let drags_to = |position: Point<Pixels>| {
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    })
                };
                dispatch(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: start,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                dispatch(drags_to(point(start.x + px(14.), start.y)), cx);
                draws(3, window, cx).await;

                let (target, row) = window
                    .update(cx, |_, _, cx| {
                        let shell = shell.read(cx);
                        let rows = shell.sidebar.read(cx).thread_rects();
                        assert!(
                            rows.iter().all(|(thread, _)| *thread != owner),
                            "the thread that has it takes no drop"
                        );
                        *rows
                            .iter()
                            .find(|(_, row)| row.size.height > px(20.))
                            .expect("a thread takes the artifact")
                    })
                    .unwrap();
                dispatch(drags_to(row.center()), cx);
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| shell.read(cx).tab_drag_target(cx))
                        .unwrap(),
                    Some(DropTarget::SidebarThread(target))
                );
                dispatch(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: row.center(),
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
                until(cx, "the move", |cx| {
                    let hub = shell.read(cx).hub.read(cx);
                    (hub.index.artifacts.get(&artifact)?.owner == target).then_some(())
                })
                .await;
                window
                    .update(cx, |_, _, cx| {
                        let hub = shell.read(cx).hub.read(cx);
                        assert_eq!(
                            hub.index.state.artifacts_pinned.get(&artifact),
                            Some(&true),
                            "it stays pinned"
                        );
                    })
                    .unwrap();
            },
        );
    }

    #[test]
    fn left_sidebar_space_artifact_option_b_plus_routing_and_toggle() {
        use crate::linux::mock_shell::until;
        use meh_client::{
            tabs::{Key, Tab},
            webview_inbound::Opens,
        };
        use meh_link::api::family;

        runs_in_a_window(
            "sidebar::tests::left_sidebar_space_artifact_option_b_plus_routing_and_toggle",
            Scenario::Spaces,
            async move |shell, window, cx| {
                async fn click_with(
                    pos: Point<Pixels>,
                    modifiers: Modifiers,
                    window: AnyWindowHandle,
                    cx: &mut AsyncApp,
                ) {
                    assert!(
                        pos.x > px(0.) && pos.y > px(0.),
                        "expected recorded element bounds, got {pos:?}"
                    );
                    let down = PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers,
                        click_count: 1,
                        ..MouseDownEvent::default()
                    });
                    let up = PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers,
                        click_count: 1,
                    });
                    window
                        .update(cx, |_, window, cx| {
                            window.dispatch_event(down, cx);
                            window.dispatch_event(up, cx);
                        })
                        .unwrap();
                    draws(2, window, cx).await;
                }

                async fn click_at(pos: Point<Pixels>, window: AnyWindowHandle, cx: &mut AsyncApp) {
                    click_with(pos, Modifiers::none(), window, cx).await;
                }

                window
                    .update(cx, |_, window, _| window.resize(size(px(1200.), px(720.))))
                    .unwrap();
                draws(2, window, cx).await;

                let (_launch_space, launch_thread, launch_sub, _home_space, home_thread) =
                    until(cx, "Launch and Home spaces", |cx| {
                        let index = &shell.read(cx).hub.read(cx).index;
                        let (&launch_space, launch) =
                            index.spaces.iter().find(|(_, s)| s.name == "Launch")?;
                        let (&home_space, home) =
                            index.spaces.iter().find(|(_, s)| s.name == "Home")?;
                        let sub = family(&index.threads, launch.thread_id)
                            .into_iter()
                            .next()?;
                        Some((
                            launch_space,
                            launch.thread_id,
                            sub,
                            home_space,
                            home.thread_id,
                        ))
                    })
                    .await;

                let make_art = |ts: u64, owner: ThreadId, name: &str| {
                    let id = ArtifactId::made_at(ts);
                    (
                        id,
                        ArtifactSummary {
                            id,
                            kind: ArtifactKind::Widget,
                            owner,
                            owner_device: None,
                            ownership_generation: 0,
                            name: name.to_owned(),
                            icon: Some("layout-grid".to_owned()),
                            latest_version: 1,
                            state_schema_version: 1,
                            state_rev: 1,
                            has_errors: false,
                            is_sandboxed: false,
                            created_at_ms: 1_700_000_000_000 + ts,
                            updated_at_ms: 1_700_000_000_000 + ts,
                            archived_at_ms: None,
                        },
                    )
                };
                let (art_a, summary_a) = make_art(9001, launch_thread, "Launch Board");
                let (art_b, summary_b) = make_art(9002, launch_thread, "Release Notes");
                let (home_art, summary_home) = make_art(9003, home_thread, "Home Tracker");

                let art_a_spot = SharedString::from(format!("space-art-row-{art_a}"));
                let art_b_spot = SharedString::from(format!("space-art-row-{art_b}"));
                let home_art_spot = SharedString::from(format!("space-art-row-{home_art}"));
                let launch_spot = SharedString::from(format!("thread-{launch_thread}"));

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.insert(art_a, summary_a.clone());
                                    index.artifacts.insert(art_b, summary_b.clone());
                                    index.artifacts.insert(home_art, summary_home.clone());
                                });
                                cx.notify();
                            });
                            shell.sidebar.update(cx, |sidebar, cx| {
                                sidebar.expand_artifacts(launch_thread, cx)
                            });
                            shell.sidebar.update(cx, |sidebar, cx| {
                                sidebar.expand_artifacts(home_thread, cx)
                            });
                            shell.go_to_conversation(launch_thread, window, cx);
                        });
                    })
                    .unwrap();
                draws(3, window, cx).await;

                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                let state = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.at,
                            s.is_split_expanded(),
                            s.is_right_pane_visible(window),
                            s.side.tabs.split_active_key().cloned(),
                            s.sidebar.read(cx).highlight_of(art_a),
                            s.sidebar.read(cx).highlight_of(art_b),
                        )
                    })
                    .unwrap();
                assert_eq!(state.0, At::Thread(launch_thread));
                assert!(!state.1, "plain click opens in split, not expanded");
                assert!(state.2, "right split panel is visible beside chat");
                assert_eq!(state.3, Some(Key::Artifact(art_a)));
                assert_eq!(state.4, SidebarArtifactHighlight::Split);
                assert_eq!(state.5, SidebarArtifactHighlight::None);

                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                let (right_visible, split_active) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.is_right_pane_visible(window),
                            s.side.tabs.split_active_key().cloned(),
                        )
                    })
                    .unwrap();
                assert!(
                    right_visible,
                    "clicking active split artifact must not close right pane"
                );
                assert_eq!(split_active, Some(Key::Artifact(art_a)));

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_at(art_b_pos, window, cx).await;
                assert_eq!(
                    cx.update(|cx| shell.read(cx).side.tabs.split_active_key().cloned()),
                    Some(Key::Artifact(art_b))
                );
                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                assert_eq!(
                    cx.update(|cx| shell.read(cx).side.tabs.split_active_key().cloned()),
                    Some(Key::Artifact(art_a)),
                    "clicking background split artifact activates it"
                );

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| shell.show_split(false, window, cx));
                    })
                    .unwrap();
                draws(2, window, cx).await;
                assert!(
                    !window
                        .update(cx, |_, window, cx| shell
                            .read(cx)
                            .is_right_pane_visible(window))
                        .unwrap()
                );
                assert_eq!(
                    window
                        .update(cx, |_, _, cx| {
                            shell.read(cx).sidebar.read(cx).highlight_of(art_a)
                        })
                        .unwrap(),
                    SidebarArtifactHighlight::None,
                    "hidden right pane does not show split highlight"
                );
                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                assert!(
                    window
                        .update(cx, |_, window, cx| shell
                            .read(cx)
                            .is_right_pane_visible(window))
                        .unwrap()
                );
                assert_eq!(
                    cx.update(|cx| shell.read(cx).side.tabs.split_active_key().cloned()),
                    Some(Key::Artifact(art_a))
                );

                let promote_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of("expand-split").center());
                click_at(promote_pos, window, cx).await;
                let (expanded, active, right_visible, hl_a) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.is_split_expanded(),
                            s.side.tabs.split_active_key().cloned(),
                            s.is_right_pane_visible(window),
                            s.sidebar.read(cx).highlight_of(art_a),
                        )
                    })
                    .unwrap();
                assert!(expanded, "split-promote maximizes artifact to expanded");
                assert_eq!(active, Some(Key::Artifact(art_a)));
                assert!(!right_visible);
                assert_eq!(hl_a, SidebarArtifactHighlight::Split);

                let dock_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of("expand-split").center());
                click_at(dock_pos, window, cx).await;
                let (expanded, split_active, right_visible, hl_a) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.is_split_expanded(),
                            s.side.tabs.split_active_key().cloned(),
                            s.is_right_pane_visible(window),
                            s.sidebar.read(cx).highlight_of(art_a),
                        )
                    })
                    .unwrap();
                assert!(
                    !expanded,
                    "dock-tab restores main tab back to right split panel"
                );
                assert_eq!(split_active, Some(Key::Artifact(art_a)));
                assert!(right_visible);
                assert_eq!(hl_a, SidebarArtifactHighlight::Split);

                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_with(art_a_pos, Modifiers::control(), window, cx).await;
                let (expanded, active, has_split_a, narrow_open) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                        s.side.tabs.has_split_key(&Key::Artifact(art_a)),
                        s.side.narrow_pane_open,
                    )
                });
                assert!(expanded, "Cmd/Ctrl+Click opens artifact in expanded");
                assert_eq!(active, Some(Key::Artifact(art_a)));
                assert!(has_split_a, "it's the same tab, only wider");
                assert!(!narrow_open);

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_at(art_b_pos, window, cx).await;
                let (expanded, active, right_visible, hl_b) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.is_split_expanded(),
                            s.side.tabs.split_active_key().cloned(),
                            s.is_right_pane_visible(window),
                            s.sidebar.read(cx).highlight_of(art_b),
                        )
                    })
                    .unwrap();
                assert!(
                    expanded,
                    "clicking a sibling Space artifact while viewing one expanded stays expanded"
                );
                assert_eq!(active, Some(Key::Artifact(art_b)));
                assert!(!right_visible);
                assert_eq!(hl_b, SidebarArtifactHighlight::Split);

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_at(art_b_pos, window, cx).await;
                assert!(cx.update(|cx| shell.read(cx).is_split_expanded()));
                assert_eq!(
                    cx.update(|cx| shell.read(cx).side.tabs.split_active_key().cloned()),
                    Some(Key::Artifact(art_b))
                );

                let launch_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(launch_spot.clone()).center());
                click_at(launch_pos, window, cx).await;
                let (at, expanded, still_open) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.at,
                        s.is_split_expanded(),
                        s.side.tabs.has_split_key(&Key::Artifact(art_b)),
                    )
                });
                assert_eq!(at, At::Thread(launch_thread));
                assert!(
                    !expanded,
                    "clicking parent Space row returns to Space conversation"
                );
                assert!(still_open, "artifact stays open as a tab");

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_with(art_b_pos, Modifiers::control(), window, cx).await;
                assert!(cx.update(|cx| shell.read(cx).is_split_expanded()));
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.select_thread_tab(launch_thread, window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                assert!(!cx.update(|cx| shell.read(cx).is_split_expanded()));

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_at(art_b_pos, window, cx).await;
                let (expanded, split_active) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                    )
                });
                assert!(!expanded);
                assert_eq!(split_active, Some(Key::Artifact(art_b)));

                let art_b_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_b_spot.clone()).center());
                click_with(art_b_pos, Modifiers::control(), window, cx).await;
                assert!(cx.update(|cx| shell.read(cx).is_split_expanded()));
                let home_art_pos = cx.update(|cx| {
                    shell
                        .read(cx)
                        .spots
                        .bounds_of(home_art_spot.clone())
                        .center()
                });
                click_at(home_art_pos, window, cx).await;
                let (at, expanded, split_active, right_visible) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.at,
                            s.is_split_expanded(),
                            s.side.tabs.split_active_key().cloned(),
                            s.is_right_pane_visible(window),
                        )
                    })
                    .unwrap();
                assert_eq!(at, At::Thread(home_thread));
                assert!(
                    !expanded,
                    "cross-Space click opens in right split even when previous Space was maximized"
                );
                assert_eq!(split_active, Some(Key::Artifact(home_art)));
                assert!(right_visible);

                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                let (at, expanded, split_active, right_visible) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (
                            s.at,
                            s.is_split_expanded(),
                            s.side.tabs.split_active_key().cloned(),
                            s.is_right_pane_visible(window),
                        )
                    })
                    .unwrap();
                assert_eq!(at, At::Thread(launch_thread));
                assert!(!expanded);
                assert_eq!(split_active, Some(Key::Artifact(art_a)));
                assert!(right_visible);

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.close_tab(&Key::Artifact(art_a), window, cx);
                            shell.close_tab(&Key::Artifact(art_b), window, cx);
                            shell.open_from_page(
                                Opens::Artifact,
                                &art_a.to_string(),
                                false,
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (expanded, split_active, right_open) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                        s.is_right_pane_open(),
                    )
                });
                assert!(!expanded, "timeline click opens in split, not expanded");
                assert_eq!(split_active, Some(Key::Artifact(art_a)));
                assert!(right_open);

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.close_tab(&Key::Artifact(art_a), window, cx);
                            shell.open_tab_in(
                                launch_thread,
                                Tab::artifact(&summary_a),
                                false,
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (expanded, split_active, right_open) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                        s.is_right_pane_open(),
                    )
                });
                assert!(!expanded, "Overview click opens in split, not expanded");
                assert_eq!(split_active, Some(Key::Artifact(art_a)));
                assert!(right_open);

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.close_tab(&Key::Artifact(art_a), window, cx);
                            shell.go_and_open(
                                launch_sub,
                                Tab::artifact(&summary_a),
                                false,
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                assert_eq!(cx.update(|cx| shell.read(cx).at), At::Thread(launch_sub));
                assert!(!cx.update(|cx| shell.read(cx).is_split_expanded()));

                window
                    .update(cx, |_, _, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.leave_unread(launch_thread, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_at(art_a_pos, window, cx).await;
                let (at, expanded, split_active, root_still_unread) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.at,
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                        s.hub.read(cx).index.threads[&launch_thread]
                            .summary
                            .unread
                            .is_some(),
                    )
                });
                assert_eq!(at, At::Thread(launch_sub));
                assert!(!expanded);
                assert_eq!(split_active, Some(Key::Artifact(art_a)));
                assert!(
                    root_still_unread,
                    "refocusing a subthread split artifact must not bounce through or mark the Space root read"
                );

                let is_unread = |cx: &mut AsyncApp| {
                    cx.update(|cx| {
                        let index = &shell.read(cx).hub.read(cx).index;
                        index.threads[&launch_thread].summary.unread.is_some()
                    })
                };
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.go(At::New(None), window, cx);
                            let tab = Tab::space(meh_client::tabs::SpacePanel::Brief);
                            shell.go_and_open_split_tab(launch_thread, tab, true, window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                assert_eq!(cx.update(|cx| shell.read(cx).at), At::Thread(launch_thread));
                assert!(cx.update(|cx| shell.read(cx).is_split_expanded()));
                assert!(is_unread(cx), "nobody saw the conversation behind the tab");

                let art_a_pos =
                    cx.update(|cx| shell.read(cx).spots.bounds_of(art_a_spot.clone()).center());
                click_with(art_a_pos, Modifiers::control(), window, cx).await;
                let (expanded, active, sub_has_split) = cx.update(|cx| {
                    let s = shell.read(cx);
                    let hub = s.hub.read(cx);
                    let sub_split = s
                        .tabs_of_thread(launch_sub, hub)
                        .is_some_and(|t| t.has_split_key(&Key::Artifact(art_a)));
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                        sub_split,
                    )
                });
                assert!(
                    expanded,
                    "Cmd/Ctrl+Click opens expanded even when open in subthread split"
                );
                assert_eq!(active, Some(Key::Artifact(art_a)));
                assert!(
                    sub_has_split,
                    "the subthread's tab is expanded where it is, without a second copy"
                );

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.go_and_open_split_tab(
                                launch_thread,
                                Tab::artifact(&summary_a),
                                false,
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (expanded, split_active) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                    )
                });
                assert!(
                    !expanded,
                    "Open in split brings an expanded tab back beside the thread"
                );
                assert_eq!(split_active, Some(Key::Artifact(art_a)));

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.state.artifacts_pinned.insert(art_a, true);
                                });
                                cx.notify();
                            });
                            shell.open_artifact_from_place(art_a, window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (at, right_visible) = window
                    .update(cx, |_, window, cx| {
                        let s = shell.read(cx);
                        (s.at, s.is_right_pane_visible(window))
                    })
                    .unwrap();
                assert_eq!(at, At::Artifact(art_a));
                assert!(!right_visible);
            },
        );
    }

    async fn center_once_still(
        spot: &SharedString,
        shell: &Entity<Shell>,
        window: AnyWindowHandle,
        cx: &mut AsyncApp,
    ) -> Point<Pixels> {
        until(cx, "the end of the rows' move", |cx| {
            let sidebar = shell.read(cx).sidebar.read(cx);
            (!sidebar.places.is_moving(cx)).then_some(())
        })
        .await;
        draws(2, window, cx).await;
        cx.update(|cx| shell.read(cx).spots.bounds_of(spot.clone()).center())
    }

    #[test]
    fn sidebar_artifact_overflow_expands_inline_up_to_eight_and_opens_searchable_popover_above_eight()
     {
        runs_in_a_window(
            "sidebar::tests::sidebar_artifact_overflow_expands_inline_up_to_eight_and_opens_searchable_popover_above_eight",
            Scenario::Spaces,
            async move |shell, window, cx| {
                async fn click_at(pos: Point<Pixels>, window: AnyWindowHandle, cx: &mut AsyncApp) {
                    let down = PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        ..MouseDownEvent::default()
                    });
                    let up = PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    });
                    window
                        .update(cx, |_, window, cx| {
                            window.dispatch_event(down, cx);
                            window.dispatch_event(up, cx);
                        })
                        .unwrap();
                    draws(2, window, cx).await;
                }

                draws(2, window, cx).await;
                window
                    .update(cx, |_, window, _| window.resize(size(px(1100.), px(900.))))
                    .unwrap();
                draws(2, window, cx).await;
                let (launch_thread, home_thread) = window
                    .update(cx, |_, _, cx| {
                        let hub = shell.read(cx).hub.read(cx);
                        let launch = hub
                            .index
                            .spaces
                            .values()
                            .find(|s| s.name == "Launch")
                            .expect("Launch space")
                            .thread_id;
                        let home = hub
                            .index
                            .spaces
                            .values()
                            .find(|s| s.name == "Home")
                            .expect("Home space")
                            .thread_id;
                        (launch, home)
                    })
                    .unwrap();

                let mk_art = |id: ArtifactId,
                              name: &str,
                              owner: ThreadId,
                              updated_at_ms: u64,
                              archived: bool| {
                    ArtifactSummary {
                        id,
                        kind: ArtifactKind::Widget,
                        owner,
                        owner_device: None,
                        ownership_generation: 0,
                        name: name.to_owned(),
                        icon: Some("rocket".into()),
                        latest_version: 1,
                        state_schema_version: 1,
                        state_rev: 1,
                        has_errors: false,
                        is_sandboxed: false,
                        created_at_ms: 1,
                        updated_at_ms,
                        archived_at_ms: archived.then_some(50),
                    }
                };

                let home_arts: Vec<ArtifactId> =
                    (0..10u64).map(|i| ArtifactId::made_at(700 + i)).collect();
                let home_archived = ArtifactId::made_at(799);
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.hub.update(cx, |hub, cx| {
                                hub.board.index.beneath(|index| {
                                    index.artifacts.clear();
                                    for i in 0..7u64 {
                                        let id = ArtifactId::made_at(600 + i);
                                        index.artifacts.insert(
                                            id,
                                            mk_art(
                                                id,
                                                &format!("Launch Item {i}"),
                                                launch_thread,
                                                100 + i,
                                                false,
                                            ),
                                        );
                                    }
                                    for (i, &id) in home_arts.iter().enumerate() {
                                        index.artifacts.insert(
                                            id,
                                            mk_art(
                                                id,
                                                &format!("Home Board {i}"),
                                                home_thread,
                                                200 + i as u64,
                                                false,
                                            ),
                                        );
                                    }
                                    index.artifacts.insert(
                                        home_archived,
                                        mk_art(
                                            home_archived,
                                            "Archived Home Board",
                                            home_thread,
                                            50,
                                            true,
                                        ),
                                    );
                                });
                                cx.notify();
                            });
                            shell.go(At::Thread(launch_thread), window, cx);
                            shell.sidebar.update(cx, |sidebar, cx| {
                                sidebar.expand_artifacts(home_thread, cx);
                            });
                        });
                    })
                    .unwrap();
                draws(3, window, cx).await;
                let initial_at = cx.update(|cx| shell.read(cx).at);

                let launch_more_spot =
                    SharedString::from(format!("thread-art-more-link-{launch_thread}"));
                let launch_more_pos =
                    center_once_still(&launch_more_spot, &shell, window, cx).await;
                click_at(launch_more_pos, window, cx).await;
                let (launch_all, launch_at, launch_over) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.sidebar
                            .read(cx)
                            .showing()
                            .is_artifacts_showing_all(launch_thread, 7),
                        s.at,
                        s.over.is_some(),
                    )
                });
                assert!(launch_all, "Show 2 more expands inline");
                assert_eq!(launch_at, initial_at);
                assert!(!launch_over, "inline expand must not open any popover");

                let launch_less_pos =
                    center_once_still(&launch_more_spot, &shell, window, cx).await;
                click_at(launch_less_pos, window, cx).await;
                assert!(
                    !cx.update(|cx| shell
                        .read(cx)
                        .sidebar
                        .read(cx)
                        .showing()
                        .is_artifacts_showing_all(launch_thread, 7)),
                    "Show less collapses back to 5"
                );

                let home_more_spot =
                    SharedString::from(format!("thread-art-more-link-{home_thread}"));
                let home_more_pos = center_once_still(&home_more_spot, &shell, window, cx).await;
                click_at(home_more_pos, window, cx).await;
                let (at_after_open, is_thread_artifacts, visible_titles) = cx.update(|cx| {
                    let s = shell.read(cx);
                    let is_ta = matches!(
                        &s.over,
                        Some(Overlay::List(list))
                            if matches!(list.kind, Kind::ThreadArtifacts { thread, shows_archived: false, .. } if thread == home_thread)
                    );
                    let titles: Vec<String> = s
                        .lines(cx)
                        .into_iter()
                        .filter(|l| !l.title.is_empty())
                        .map(|l| l.title)
                        .collect();
                    (s.at, is_ta, titles)
                });
                assert_eq!(
                    at_after_open, initial_at,
                    "opening non-active Space artifact popover must not switch threads"
                );
                assert!(is_thread_artifacts, "All 10… opens Kind::ThreadArtifacts");
                assert_eq!(
                    visible_titles.len(),
                    11,
                    "all 10 active artifacts + Show archived (1) must show without only_likely truncation: {visible_titles:?}"
                );
                assert_eq!(
                    visible_titles.last().map(String::as_str),
                    Some("Show archived (1)")
                );

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let idx = shell
                                .lines(cx)
                                .iter()
                                .position(|l| l.title == "Show archived (1)")
                                .expect("Show archived toggle");
                            shell.choose(idx);
                            shell.take_choice(window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (still_open, has_archived) = cx.update(|cx| {
                    let s = shell.read(cx);
                    let open = matches!(
                        &s.over,
                        Some(Overlay::List(list))
                            if matches!(list.kind, Kind::ThreadArtifacts { shows_archived: true, .. })
                    );
                    let has = s.lines(cx).iter().any(|l| l.title == "Archived Home Board");
                    (open, has)
                });
                assert!(still_open, "toggling archived must keep popover open");
                assert!(has_archived, "archived artifact appears once toggled");

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let field = match &shell.over {
                                Some(Overlay::List(list)) => {
                                    list.field.clone().expect("search field")
                                }
                                _ => panic!("expected popover"),
                            };
                            field.update(cx, |f, cx| f.set_value("Board 9", window, cx));
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let filtered: Vec<String> = cx.update(|cx| {
                    shell
                        .read(cx)
                        .lines(cx)
                        .into_iter()
                        .filter(|l| l.artifact.is_some())
                        .map(|l| l.title)
                        .collect()
                });
                assert_eq!(filtered, vec!["Home Board 9"]);

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.choose(0);
                            shell.take_choice(window, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
                let (at_after_pick, expanded, split_key) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.at,
                        s.is_split_expanded(),
                        s.side.tabs.split_active_key().cloned(),
                    )
                });
                assert_eq!(at_after_pick, At::Thread(home_thread));
                assert!(!expanded);
                assert_eq!(
                    split_key,
                    Some(meh_client::tabs::Key::Artifact(home_arts[9]))
                );
            },
        );
    }
}
