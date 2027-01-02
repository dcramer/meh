use crate::{
    shell::{At, Shell, TAB_GAP},
    sidebar::RowDrop,
    theme::look,
    titlebar, ui,
};
use gpui_kit::*;
use meh_client::{
    artifact_store::move_targets,
    sidebar::top_of,
    tabs::{Key, Pane, Tab, insert_index, is_same_key, root_of},
};
use meh_link::api::{Scope, SidebarItem, SidebarSection};
use meh_proto::{
    id::{ArtifactId, ThreadId},
    pr::display::Tone,
    thread::State,
};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragScope {
    Subthreads(ThreadId),
    Main(ThreadId),
    Split(ThreadId),
}

pub(crate) type TabRects = Rc<RefCell<Vec<(DragScope, usize, Bounds<Pixels>)>>>;
pub(crate) type ThreadRowRects = Rc<RefCell<Vec<(ThreadId, Bounds<Pixels>)>>>;

const GHOST_OFFSET_X: f32 = 8.;
const GHOST_OFFSET_Y: f32 = 6.;
const ROW_TOP_SLACK: f32 = 12.;
const ROW_BOTTOM_SLACK: f32 = 6.;
const CLOSED_SIDE_TOP_SLACK: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFrom {
    TopTab,
    MainTab,
    SplitTab,
    Overview,
    Artifact,
    SidebarRow,
}

#[derive(Clone, Debug)]
pub enum DragKind {
    Tab {
        root: ThreadId,
        thread: ThreadId,
        owner: ThreadId,
        tab: Tab,
    },
    Subthread {
        root: ThreadId,
        thread: ThreadId,
        subthread: ThreadId,
        mark: Option<State>,
    },
    Artifact {
        tab: Tab,
    },
    SidebarRow {
        thread: ThreadId,
        item: SidebarItem,
        section: Option<SidebarSection>,
    },
}

#[derive(Clone, Debug)]
pub struct DraggedTab {
    pub window: WindowId,
    pub kind: DragKind,
    pub from: DragFrom,
    pub initial_at: Option<Value>,
    pub title: String,
    pub draft_name: String,
    pub pr: Option<(&'static str, Tone)>,
}

impl DraggedTab {
    pub fn tab(&self) -> Option<&Tab> {
        match &self.kind {
            DragKind::Tab { tab, .. } | DragKind::Artifact { tab } => Some(tab),
            DragKind::Subthread { .. } | DragKind::SidebarRow { .. } => None,
        }
    }

    pub fn target_owner(&self, current_thread: Option<ThreadId>) -> Option<ThreadId> {
        match &self.kind {
            DragKind::Tab { owner, .. } => Some(*owner),
            DragKind::Artifact { .. } => current_thread,
            DragKind::Subthread { .. } | DragKind::SidebarRow { .. } => None,
        }
    }

    pub fn row_scope(&self, current_thread: Option<ThreadId>) -> Option<DragScope> {
        match &self.kind {
            DragKind::Subthread { root, .. } => Some(DragScope::Subthreads(*root)),
            DragKind::Tab { .. } | DragKind::Artifact { .. } => {
                self.target_owner(current_thread).map(DragScope::Main)
            }
            DragKind::SidebarRow { .. } => None,
        }
    }

    pub fn split_scope(&self, current_thread: Option<ThreadId>) -> Option<DragScope> {
        match self.kind {
            DragKind::Subthread { .. } => current_thread.map(DragScope::Split),
            _ => self.target_owner(current_thread).map(DragScope::Split),
        }
    }

    pub fn goes_in_split_of(&self, current_thread: Option<ThreadId>) -> bool {
        current_thread.is_some()
            && self.split_scope(current_thread) == current_thread.map(DragScope::Split)
    }

    pub fn subthread_beside(&self) -> Option<ThreadId> {
        self.tab()?.key.subthread()
    }

    pub fn subthread(&self) -> Option<ThreadId> {
        self.subthread_beside().or_else(|| self.subthread_in_row())
    }

    pub fn subthread_in_row(&self) -> Option<ThreadId> {
        match self.kind {
            DragKind::Subthread { subthread, .. } => Some(subthread),
            _ => None,
        }
    }

    pub fn can_drop_row(&self, current_thread: Option<ThreadId>, has_room_for_both: bool) -> bool {
        has_room_for_both
            && current_thread.is_some()
            && matches!(self.kind, DragKind::Subthread { .. })
            && self.from == DragFrom::TopTab
    }

    pub fn can_drop_main_bar(
        &self,
        current_thread: Option<ThreadId>,
        has_room_for_both: bool,
        is_expanded: bool,
    ) -> bool {
        !is_expanded
            && self.subthread_in_row().is_none()
            && self.can_drop_split_bar(current_thread, has_room_for_both)
    }

    pub fn can_drop_main(&self, current_thread: Option<ThreadId>, has_room_for_both: bool) -> bool {
        !matches!(self.from, DragFrom::MainTab | DragFrom::TopTab)
            && self.can_drop_split_bar(current_thread, has_room_for_both)
    }

    pub fn can_drop_side(
        &self,
        current_thread: Option<ThreadId>,
        has_room_for_both: bool,
        is_expanded: bool,
    ) -> bool {
        let is_from_here = match self.from {
            DragFrom::Overview | DragFrom::Artifact | DragFrom::MainTab | DragFrom::TopTab => true,
            DragFrom::SplitTab => is_expanded,
            DragFrom::SidebarRow => false,
        };
        has_room_for_both && is_from_here && self.goes_in_split_of(current_thread)
    }

    pub fn can_drop_split_bar(
        &self,
        current_thread: Option<ThreadId>,
        has_room_for_both: bool,
    ) -> bool {
        has_room_for_both && self.goes_in_split_of(current_thread)
    }

    pub fn moved_thread(&self) -> Option<ThreadId> {
        match &self.kind {
            DragKind::SidebarRow { thread, item, .. } => {
                matches!(item, SidebarItem::Thread(_)).then_some(*thread)
            }
            _ => self.subthread(),
        }
    }

    pub fn artifact_id(&self) -> Option<ArtifactId> {
        match self.tab() {
            Some(Tab {
                key: Key::Artifact(id),
                ..
            }) => Some(*id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Row(usize),
    MainBar(usize),
    SplitBar(usize),
    Main,
    Side,
    Composer(Pane),
    SidebarPin,
    SidebarThread(ThreadId),
    SidebarRow(RowDrop),
}

pub struct ActiveTabDrag {
    pub drag: DraggedTab,
    move_targets: BTreeSet<ThreadId>,
    pub target: Option<DropTarget>,
    pub ghost: WeakEntity<DragGhost>,
    was_active: bool,
}

enum GhostLeading {
    Pr(&'static str, Tone),
    Icon(String),
    Mark(State),
    None,
}

pub struct DragGhost {
    title: String,
    leading: GhostLeading,
    cursor_offset: Point<Pixels>,
    holes: ui::Holes,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let leading = match &self.leading {
            GhostLeading::Pr(icon, tone) => {
                Some(ui::pr(icon, *tone, &look).size(px(14.)).into_any_element())
            }
            GhostLeading::Icon(icon) => Some(
                ui::icon(icon)
                    .size(px(14.))
                    .text_color(look.quiet)
                    .into_any_element(),
            ),
            GhostLeading::Mark(state) => {
                Some(ui::mark(*state, *state == State::Working, &look, cx).into_any_element())
            }
            GhostLeading::None => None,
        };
        let pill = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(32.))
            .px(px(12.))
            .max_w(px(220.))
            .rounded(ui::corner::CARD)
            .bg(look.raise_3)
            .text_color(look.text)
            .font_family(crate::theme::SANS)
            .text_size(ui::text::LABEL)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.2),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.holes.record())
            .children(leading.map(|el| div().flex().flex_none().items_center().child(el)))
            .child(div().min_w_0().truncate().child(self.title.clone()));
        div()
            .relative()
            .left(self.cursor_offset.x + px(GHOST_OFFSET_X))
            .top(self.cursor_offset.y + px(GHOST_OFFSET_Y))
            .child(pill)
    }
}

pub(crate) struct DropGeometry {
    pub top_row: Option<Bounds<Pixels>>,
    pub strict_top_row: bool,
    pub takes_main_tabs: bool,
    pub split_row: Option<Bounds<Pixels>>,
    pub row_mids: Vec<f32>,
    pub split_mids: Vec<f32>,
    pub composers: Vec<(Pane, Bounds<Pixels>)>,
    pub sidebar_pin: Option<Bounds<Pixels>>,
    pub sidebar_threads: Vec<(ThreadId, Bounds<Pixels>)>,
    pub side_zone: Option<Bounds<Pixels>>,
    pub main_zone: Option<Bounds<Pixels>>,
    pub allow_side: bool,
}

pub(crate) fn compute_drop_target(pos: Point<Pixels>, geo: &DropGeometry) -> Option<DropTarget> {
    if let Some(pin) = geo.sidebar_pin
        && pin.contains(&pos)
    {
        return Some(DropTarget::SidebarPin);
    }
    if let Some((thread, _)) = geo
        .sidebar_threads
        .iter()
        .find(|(_, row)| row.contains(&pos))
    {
        return Some(DropTarget::SidebarThread(*thread));
    }
    if let Some(split_row) = geo.split_row
        && pos.x >= split_row.left()
        && pos.x <= split_row.right()
        && pos.y >= split_row.top() - px(ROW_TOP_SLACK)
        && pos.y <= split_row.bottom() + px(ROW_BOTTOM_SLACK)
    {
        let x = f32::from(pos.x);
        let slot = geo.split_mids.iter().filter(|&&mid| x > mid).count();
        return Some(DropTarget::SplitBar(slot));
    }
    let bottom_slack = if geo.strict_top_row {
        0.
    } else {
        ROW_BOTTOM_SLACK
    };
    if let Some(row) = geo.top_row
        && pos.x >= row.left()
        && pos.x <= row.right()
        && pos.y >= row.top() - px(ROW_TOP_SLACK)
        && pos.y <= row.bottom() + px(bottom_slack)
    {
        let x = f32::from(pos.x);
        let slot = geo.row_mids.iter().filter(|&&mid| x > mid).count();
        return Some(match geo.takes_main_tabs {
            true => DropTarget::MainBar(slot),
            false => DropTarget::Row(slot),
        });
    }
    if let Some((pane, _)) = geo.composers.iter().find(|(_, its)| its.contains(&pos)) {
        return Some(DropTarget::Composer(*pane));
    }
    if geo.allow_side
        && let Some(side) = geo.side_zone
        && side.contains(&pos)
    {
        return Some(DropTarget::Side);
    }
    let is_over_main = geo.main_zone.is_some_and(|main| main.contains(&pos));
    is_over_main.then_some(DropTarget::Main)
}

fn merged_scope_rects(
    rects: &[(DragScope, usize, Bounds<Pixels>)],
    scope: DragScope,
    skip_idx: Option<usize>,
) -> Vec<(usize, Bounds<Pixels>)> {
    let mut out: Vec<(usize, Bounds<Pixels>)> = vec![];
    for &(s, idx, bounds) in rects {
        if s != scope || Some(idx) == skip_idx {
            continue;
        }
        if let Some((_, existing)) = out.iter_mut().find(|(i, _)| *i == idx) {
            let left = existing.left().min(bounds.left());
            let top = existing.top().min(bounds.top());
            let right = existing.right().max(bounds.right());
            let bottom = existing.bottom().max(bounds.bottom());
            *existing = Bounds::from_corners(point(left, top), point(right, bottom));
        } else {
            out.push((idx, bounds));
        }
    }
    out
}

fn tab_mids(
    tabs: &[(usize, Bounds<Pixels>)],
    slot: Option<Bounds<Pixels>>,
    split_row: Option<Bounds<Pixels>>,
) -> Vec<f32> {
    let is_in_split =
        |bounds: Bounds<Pixels>| split_row.is_some_and(|row| row.contains(&bounds.center()));
    let slot_width = |tab: Bounds<Pixels>| match slot {
        Some(slot) if slot.left() < tab.left() && is_in_split(slot) == is_in_split(tab) => {
            f32::from(slot.size.width) + TAB_GAP
        }
        _ => 0.,
    };
    let mid = |&(_, tab): &(usize, Bounds<Pixels>)| f32::from(tab.center().x) - slot_width(tab);
    tabs.iter().map(mid).collect()
}

pub(crate) fn append_to_draft(current: &str, name: &str) -> String {
    if name.is_empty() {
        return current.to_owned();
    }
    if current.is_empty() || current.ends_with(char::is_whitespace) {
        format!("{current}{name}")
    } else {
        format!("{current} {name}")
    }
}

pub(crate) fn draft_name_for(tab: &Tab, title: &str) -> String {
    match &tab.key {
        Key::File(path) | Key::Picture(path) => path.clone(),
        _ => title.to_owned(),
    }
}

impl Shell {
    pub(crate) fn active_tab_drag(&self, cx: &App) -> Option<&ActiveTabDrag> {
        let active = self.tab_drag.as_ref()?;
        (cx.has_active_drag() && active.ghost.upgrade().is_some()).then_some(active)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn tab_drag_target(&self, cx: &App) -> Option<DropTarget> {
        self.active_tab_drag(cx).and_then(|active| active.target)
    }

    pub(crate) fn active_thread_for_drop(&self) -> Option<ThreadId> {
        let thread = self.at.thread()?;
        (self.side.thread == Some(thread)).then_some(thread)
    }

    pub(crate) fn can_pin_artifact(&self, artifact: ArtifactId, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let Some(summary) = index.artifacts.get(&artifact) else {
            return false;
        };
        hub.may(Scope::Operate)
            && summary.archived_at_ms.is_none()
            && index.state.artifacts_pinned.get(&artifact) != Some(&true)
    }

    pub(crate) fn pinnable_dragged_artifact(
        &self,
        drag: &DraggedTab,
        cx: &App,
    ) -> Option<ArtifactId> {
        let id = drag.artifact_id()?;
        self.can_pin_artifact(id, cx).then_some(id)
    }

    pub(crate) fn is_dragging_pinnable_artifact(&self, cx: &App) -> bool {
        self.active_tab_drag(cx)
            .and_then(|active| self.pinnable_dragged_artifact(&active.drag, cx))
            .is_some()
    }

    fn move_targets_of_drag(&self, drag: &DraggedTab, cx: &App) -> BTreeSet<ThreadId> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        if let Some(thread) = drag.moved_thread() {
            return match hub.may(Scope::Operate) {
                true => meh_client::spaces::adopters(index, thread),
                false => BTreeSet::new(),
            };
        }
        drag.artifact_id()
            .filter(|_| hub.may(Scope::Operate))
            .and_then(|id| index.artifacts.get(&id))
            .map(|summary| move_targets(index, summary))
            .unwrap_or_default()
            .into_iter()
            .map(|target| target.thread)
            .collect()
    }

    pub(crate) fn is_drop_target_valid(
        &self,
        drag: &DraggedTab,
        target: DropTarget,
        window: &Window,
        cx: &App,
    ) -> bool {
        let has_room = !self.is_narrow_workspace(window);
        let current_thread = self.active_thread_for_drop();
        match target {
            DropTarget::Row(_) => drag.can_drop_row(current_thread, has_room),
            DropTarget::SplitBar(_) => drag.can_drop_split_bar(current_thread, has_room),
            DropTarget::MainBar(_) => {
                drag.can_drop_main_bar(current_thread, has_room, self.is_split_expanded())
            }
            DropTarget::Main => drag.can_drop_main(current_thread, has_room),
            DropTarget::Side => {
                drag.can_drop_side(current_thread, has_room, self.is_split_expanded())
            }
            DropTarget::Composer(pane) => self.takes_tabs_in_composer(pane, window, cx),
            DropTarget::SidebarPin => self.pinnable_dragged_artifact(drag, cx).is_some(),
            DropTarget::SidebarThread(thread) => {
                self.move_targets_of_drag(drag, cx).contains(&thread)
            }
            DropTarget::SidebarRow(_) => true,
        }
    }

    pub(crate) fn is_sidebar_pin_lit(&self, cx: &App) -> bool {
        self.active_tab_drag(cx).is_some_and(|active| {
            active.target == Some(DropTarget::SidebarPin)
                && self.pinnable_dragged_artifact(&active.drag, cx).is_some()
        })
    }

    pub(crate) fn is_sidebar_thread_drop_lit(&self, thread: ThreadId, cx: &App) -> bool {
        self.active_tab_drag(cx)
            .is_some_and(|active| active.target == Some(DropTarget::SidebarThread(thread)))
    }

    pub(crate) fn record_sidebar_thread_bounds(
        &self,
        thread: ThreadId,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        self.active_tab_drag(cx)
            .filter(|active| active.move_targets.contains(&thread))?;
        let rects = self.sidebar_thread_rects.clone();
        Some(
            canvas(
                move |bounds, window, _| {
                    let shown = bounds.intersect(&window.content_mask().bounds);
                    rects.borrow_mut().push((thread, shown));
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(crate) fn record_sidebar_pin_bounds(&self) -> impl IntoElement + use<> {
        let bounds_cell = self.sidebar_pin_bounds.clone();
        canvas(
            move |bounds, _, _| {
                let next = match bounds_cell.get() {
                    Some(prev) => Bounds::from_corners(
                        point(prev.left().min(bounds.left()), prev.top().min(bounds.top())),
                        point(
                            prev.right().max(bounds.right()),
                            prev.bottom().max(bounds.bottom()),
                        ),
                    ),
                    None => bounds,
                };
                bounds_cell.set(Some(next));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(crate) fn is_side_drop_lit(&self, window: &Window, cx: &App) -> bool {
        self.active_tab_drag(cx).is_some_and(|active| {
            active.target == Some(DropTarget::Side)
                && self.is_drop_target_valid(&active.drag, DropTarget::Side, window, cx)
        })
    }

    pub(crate) fn is_main_drop_lit(&self, window: &Window, cx: &App) -> bool {
        self.active_tab_drag(cx).is_some_and(|active| {
            active.target == Some(DropTarget::Main)
                && self.is_drop_target_valid(&active.drag, DropTarget::Main, window, cx)
        })
    }

    fn takes_tabs_in_composer(&self, pane: Pane, window: &Window, cx: &App) -> bool {
        let is_shown = match pane {
            Pane::Main => {
                self.active_thread_for_drop().is_some() && !self.is_conversation_covered(window)
            }
            Pane::Split => self.beside.thread.is_some(),
        };
        is_shown && self.expired(pane, cx).is_none()
    }

    pub(crate) fn is_composer_drop_lit(&self, pane: Pane, window: &Window, cx: &App) -> bool {
        let target = DropTarget::Composer(pane);
        self.active_tab_drag(cx).is_some_and(|active| {
            active.target == Some(target)
                && self.is_drop_target_valid(&active.drag, target, window, cx)
        })
    }

    pub(crate) fn make_artifact_drag(
        &self,
        artifact: ArtifactId,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let summary = self.hub.read(cx).index.artifacts.get(&artifact)?;
        if summary.archived_at_ms.is_some() {
            return None;
        }
        let tab = Tab::artifact(summary);
        let title = self.tab_title(&tab, cx);
        let draft_name = draft_name_for(&tab, &title);
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            kind: DragKind::Artifact { tab },
            from: DragFrom::Artifact,
            initial_at: None,
            title,
            draft_name,
            pr: None,
        })
    }

    pub(crate) fn make_dragged_tab(
        &self,
        mut tab: Tab,
        from: DragFrom,
        initial_at: Option<Value>,
        custom_title: Option<String>,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let thread = self.side.thread?;
        let root = root_of(&self.hub.read(cx).index, thread);
        let title = custom_title.unwrap_or_else(|| self.tab_title(&tab, cx));
        tab.icon = self.tab_icon(&tab, cx);
        let draft_name = draft_name_for(&tab, &title);
        let pr = self.pull_request_of(thread, &tab.key, cx);
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            kind: DragKind::Tab {
                root,
                thread,
                owner: thread,
                tab,
            },
            from,
            initial_at,
            title,
            draft_name,
            pr,
        })
    }

    pub(crate) fn make_dragged_subthread(
        &self,
        sub: ThreadId,
        title: String,
        mark: Option<State>,
        from: DragFrom,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let thread = self.side.thread?;
        let root = root_of(&self.hub.read(cx).index, thread);
        if sub == root {
            return None;
        }
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            kind: DragKind::Subthread {
                root,
                thread,
                subthread: sub,
                mark,
            },
            from,
            initial_at: None,
            draft_name: title.clone(),
            title,
            pr: None,
        })
    }

    pub(crate) fn tab_drag_constructor(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<DragGhost> + 'static
    {
        let shell = cx.weak_entity();
        let holes = self.holes.clone();
        move |drag: &DraggedTab, cursor_offset: Point<Pixels>, window: &mut Window, cx: &mut App| {
            let leading = match (&drag.kind, drag.pr) {
                (_, Some((icon, tone))) => GhostLeading::Pr(icon, tone),
                (DragKind::Tab { tab, .. } | DragKind::Artifact { tab }, None) => {
                    GhostLeading::Icon(tab.icon.clone())
                }
                (DragKind::Subthread { mark: Some(s), .. }, None) => GhostLeading::Mark(*s),
                (DragKind::Subthread { mark: None, .. } | DragKind::SidebarRow { .. }, None) => {
                    GhostLeading::None
                }
            };
            let ghost = cx.new(|_| DragGhost {
                title: drag.title.clone(),
                leading,
                cursor_offset,
                holes: holes.clone(),
            });
            let weak = ghost.downgrade();
            let started = drag.clone();
            let _ = shell.update(cx, |shell, cx| {
                shell.begin_tab_drag(started, weak, window, cx);
            });
            ghost
        }
    }

    fn begin_tab_drag(
        &mut self,
        drag: DraggedTab,
        ghost: WeakEntity<DragGhost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.let_go_of_page(cx);
        self.let_go_of_cards(cx);
        window.focus(&self.focus, cx);
        let target = self.tab_drop_target(window.mouse_position(), &drag, window, cx);
        let move_targets = self.move_targets_of_drag(&drag, cx);
        self.tab_drag = Some(ActiveTabDrag {
            drag,
            move_targets,
            target,
            ghost,
            was_active: window.is_window_active(),
        });
        cx.notify();
    }

    pub(crate) fn sync_tab_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = &mut self.tab_drag else {
            return;
        };
        if !cx.has_active_drag() || active.ghost.upgrade().is_none() {
            self.tab_drag = None;
            return;
        }
        let is_active = window.is_window_active();
        if is_active {
            active.was_active = true;
        }
        let lost_focus = active.was_active && !is_active;
        let drag = active.drag.clone();
        if lost_focus || !self.is_tab_drag_valid(&drag, cx) {
            self.tab_drag = None;
            cx.stop_active_drag(window);
            return;
        }
        if let Some(target) = self.tab_drag.as_ref().and_then(|it| it.target)
            && !self.is_drop_target_valid(&drag, target, window, cx)
            && let Some(active) = &mut self.tab_drag
        {
            active.target = None;
        }
        cx.on_next_frame(window, |shell, window, cx| {
            let pos = window.mouse_position();
            if shell.spots.has("threads", pos) {
                shell.retarget_tab_drag(pos, window, cx);
            }
        });
    }

    fn retarget_tab_drag(&mut self, pos: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_tab_drag(cx) else {
            return;
        };
        let next = self.tab_drop_target(pos, &active.drag, window, cx);
        if let Some(active) = &mut self.tab_drag
            && active.target != next
        {
            active.target = next;
            cx.notify();
        }
    }

    pub(crate) fn cancel_tab_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.active_tab_drag(cx).is_none() {
            self.tab_drag = None;
            return false;
        }
        self.tab_drag = None;
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    pub(crate) fn drag_tab_move(
        &mut self,
        event: &DragMoveEvent<DraggedTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx).clone();
        if drag.window != window.window_handle().window_id() {
            return;
        }
        if !self.is_tab_drag_valid(&drag, cx) {
            self.cancel_tab_drag(window, cx);
            return;
        }
        self.retarget_tab_drag(event.event.position, window, cx);
    }

    pub(crate) fn finish_tab_drag(
        &mut self,
        released_at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(active) = self.active_tab_drag(cx) else {
            return false;
        };
        if active.drag.window != window.window_handle().window_id() {
            return false;
        }
        let is_over = self.tab_drop_target(released_at, &active.drag, window, cx);
        let Some(active) = self.tab_drag.take() else {
            return false;
        };
        cx.stop_active_drag(window);
        let scrolled_away = |target: &DropTarget| {
            matches!(
                target,
                DropTarget::SidebarThread(_) | DropTarget::SidebarRow(_)
            ) && is_over != Some(*target)
        };
        if let Some(target) = active.target.filter(|target| !scrolled_away(target)) {
            self.apply_tab_drop(&active.drag, target, window, cx);
        }
        cx.notify();
        true
    }

    fn is_tab_drag_valid(&self, drag: &DraggedTab, cx: &App) -> bool {
        let is_row = matches!(drag.kind, DragKind::SidebarRow { .. });
        if self.is_covered(cx) || (self.shows_trouble && !is_row) {
            return false;
        }
        let hub = self.hub.read(cx);
        match &drag.kind {
            DragKind::SidebarRow {
                thread,
                item,
                section,
            } => {
                top_of(&hub.index, &self.showing, *thread) == Some(*thread)
                    && item.object().section(&hub.index) == *section
            }
            DragKind::Artifact { tab } => matches!(
                &tab.key,
                Key::Artifact(id)
                    if hub
                        .index
                        .artifacts
                        .get(id)
                        .is_some_and(|s| s.archived_at_ms.is_none())
            ),
            DragKind::Subthread {
                root,
                thread,
                subthread,
                ..
            } => {
                self.at == At::Thread(*thread)
                    && self.side.thread == Some(*thread)
                    && root_of(&hub.index, *thread) == *root
                    && hub.index.threads.contains_key(subthread)
                    && root_of(&hub.index, *subthread) == *root
                    && (drag.from == DragFrom::Overview
                        || self
                            .tabs_of_thread(*root, hub)
                            .is_some_and(|tabs| tabs.has_subthread(*subthread)))
            }
            DragKind::Tab {
                root,
                thread,
                owner,
                tab,
            } => {
                if self.at != At::Thread(*thread)
                    || self.side.thread != Some(*thread)
                    || root_of(&hub.index, *thread) != *root
                    || root_of(&hub.index, *owner) != *root
                {
                    return false;
                }
                let pane = match drag.from {
                    DragFrom::MainTab => Some(Pane::Main),
                    DragFrom::SplitTab => Some(Pane::Split),
                    _ => None,
                };
                let is_where_it_was = |pane| {
                    self.tabs_of_thread(*owner, hub)
                        .is_some_and(|tabs| tabs.pane_of(&tab.key) == Some(pane))
                };
                if pane.is_some_and(|pane| !is_where_it_was(pane)) {
                    return false;
                }
                if *owner == *thread
                    && let Key::Screen { by, id } = &tab.key
                    && !self
                        .side
                        .on_screen
                        .iter()
                        .any(|screen| (&screen.by, &screen.id) == (by, id))
                {
                    return false;
                }
                true
            }
        }
    }

    fn dragged_row_index(&self, drag: &DraggedTab, cx: &App) -> Option<usize> {
        let hub = self.hub.read(cx);
        match &drag.kind {
            DragKind::Subthread {
                root, subthread, ..
            } => self
                .tabs_of_thread(*root, hub)?
                .subthreads
                .iter()
                .position(|it| it.thread == *subthread),
            DragKind::Tab { .. } => self.dragged_tab_index(drag, Pane::Main, cx),
            DragKind::Artifact { .. } | DragKind::SidebarRow { .. } => None,
        }
    }

    fn dragged_tab_index(&self, drag: &DraggedTab, pane: Pane, cx: &App) -> Option<usize> {
        let from = match pane {
            Pane::Main => DragFrom::MainTab,
            Pane::Split => DragFrom::SplitTab,
        };
        if drag.from != from {
            return None;
        }
        let DragKind::Tab { owner, tab, .. } = &drag.kind else {
            return None;
        };
        self.tabs_of_thread(*owner, self.hub.read(cx))?
            .of(pane)
            .iter()
            .position(|t| is_same_key(&t.key, &tab.key))
    }

    fn tab_drop_target(
        &self,
        pos: Point<Pixels>,
        drag: &DraggedTab,
        window: &Window,
        cx: &App,
    ) -> Option<DropTarget> {
        if let DragKind::SidebarRow { item, .. } = drag.kind {
            let rects = self.sidebar_thread_rects.borrow();
            if let Some((space, _)) = rects.iter().find(|(_, row)| row.contains(&pos)) {
                return Some(DropTarget::SidebarThread(*space));
            }
            return self.row_drop_at(item, pos, cx).map(DropTarget::SidebarRow);
        }
        let narrow = self.is_narrow_workspace(window);
        let current_thread = self.active_thread_for_drop();
        let rects = self.tab_drag_rects.borrow();
        let (slot, split_row) = (self.tab_drag_slot.get(), self.split_drag_row.get());
        let row_mids = drag
            .row_scope(current_thread)
            .map(|scope| {
                let dragged_row = self.dragged_row_index(drag, cx);
                let tabs = merged_scope_rects(&rects, scope, dragged_row);
                tab_mids(&tabs, slot.filter(|_| dragged_row.is_none()), split_row)
            })
            .unwrap_or_default();
        let split_mids = drag
            .split_scope(current_thread)
            .map(|scope| {
                let dragged_split = self.dragged_tab_index(drag, Pane::Split, cx);
                let tabs = merged_scope_rects(&rects, scope, dragged_split);
                tab_mids(&tabs, slot.filter(|_| dragged_split.is_none()), split_row)
            })
            .unwrap_or_default();
        drop(rects);

        let composers = [Pane::Main, Pane::Split]
            .into_iter()
            .filter(|pane| self.takes_tabs_in_composer(*pane, window, cx))
            .filter_map(|pane| Some((pane, self.composer_in(pane).bounds.get()?)))
            .collect();
        let sidebar_pin = self
            .pinnable_dragged_artifact(drag, cx)
            .and_then(|_| self.sidebar_pin_bounds.get());
        let pane_open = self.is_right_pane_visible(window);
        let is_expanded = self.is_split_expanded();
        let takes_main_tabs = drag.can_drop_main_bar(current_thread, !narrow, is_expanded);
        let allow_row = takes_main_tabs || drag.can_drop_row(current_thread, !narrow);
        let allow_split_bar = drag.can_drop_split_bar(current_thread, !narrow);
        let allow_side = drag.can_drop_side(current_thread, !narrow, is_expanded);
        let viewport = window.viewport_size();
        let widths = self.widths(window);
        let top = px(titlebar::HEADER + if pane_open { 0. } else { CLOSED_SIDE_TOP_SLACK });
        let side_zone = allow_side.then(|| {
            let width = px(widths.side_drop_width(pane_open));
            Bounds::from_corners(
                point((viewport.width - width).max(px(0.)), top),
                point(viewport.width, viewport.height),
            )
        });
        let allow_main = drag.can_drop_main(current_thread, !narrow);
        let main_zone = allow_main.then(|| {
            let split = match (pane_open, is_expanded) {
                (true, _) => widths.right_pane(),
                (false, true) => widths.beside_sidebar() * 0.5,
                (false, false) => 0.,
            };
            let left = viewport.width - px(widths.beside_sidebar());
            Bounds::from_corners(
                point(left, px(titlebar::HEADER + CLOSED_SIDE_TOP_SLACK)),
                point(viewport.width - px(split), viewport.height),
            )
        });
        compute_drop_target(
            pos,
            &DropGeometry {
                top_row: allow_row.then(|| self.tab_drag_row.get()).flatten(),
                strict_top_row: drag.from != DragFrom::TopTab,
                takes_main_tabs,
                split_row: allow_split_bar.then(|| self.split_drag_row.get()).flatten(),
                row_mids,
                split_mids,
                composers,
                sidebar_pin,
                sidebar_threads: self.sidebar_thread_rects.borrow().clone(),
                side_zone,
                main_zone,
                allow_side,
            },
        )
    }

    pub(crate) fn apply_tab_drop(
        &mut self,
        drag: &DraggedTab,
        target: DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_tab_drag_valid(drag, cx) || !self.is_drop_target_valid(drag, target, window, cx)
        {
            return;
        }
        let current_thread = self.active_thread_for_drop();
        match target {
            DropTarget::SplitBar(_) | DropTarget::Side if drag.subthread_in_row().is_some() => {
                let slot = match target {
                    DropTarget::SplitBar(slot) => Some(self.split_place(drag, slot, cx)),
                    _ => None,
                };
                if let Some(subthread) = drag.subthread_in_row() {
                    self.open_subthread_beside(subthread, slot, window, cx);
                }
            }
            DropTarget::MainBar(_) | DropTarget::Main if drag.subthread().is_some() => {
                if let Some(subthread) = drag.subthread() {
                    self.open_beside_as_tab(subthread, window, cx);
                }
            }
            DropTarget::SplitBar(slot) => {
                let Some(tab) = drag.tab() else {
                    return;
                };
                let dest = self.split_place(drag, slot, cx);
                match drag.from {
                    DragFrom::SplitTab => {
                        let pinned = self.side.tabs.pin_preview(&tab.key);
                        let moved = self.side.tabs.move_split(&tab.key, dest);
                        if moved || pinned {
                            self.keep_tabs(cx);
                            cx.notify();
                        }
                    }
                    DragFrom::TopTab | DragFrom::SidebarRow => {}
                    DragFrom::MainTab | DragFrom::Overview | DragFrom::Artifact => {
                        self.open_dropped_tab(drag, tab, (Pane::Split, dest), window, cx);
                    }
                }
            }
            DropTarget::MainBar(slot) => {
                let (Some(tab), Some(owner)) = (drag.tab(), current_thread) else {
                    return;
                };
                let dragged_idx = self.dragged_tab_index(drag, Pane::Main, cx);
                let rects = merged_scope_rects(
                    &self.tab_drag_rects.borrow(),
                    DragScope::Main(owner),
                    dragged_idx,
                );
                let visible: Vec<usize> = rects.into_iter().map(|(idx, _)| idx).collect();
                let dest = insert_index(&visible, dragged_idx, slot, self.side.tabs.main.len());
                if drag.from != DragFrom::MainTab {
                    self.open_dropped_tab(drag, tab, (Pane::Main, dest), window, cx);
                } else if self.side.tabs.move_main(&tab.key, dest) {
                    self.keep_tabs(cx);
                    cx.notify();
                }
            }
            DropTarget::Main => {
                if let Some(tab) = drag.tab() {
                    let last = self.side.tabs.main.len();
                    self.open_dropped_tab(drag, tab, (Pane::Main, last), window, cx);
                }
            }
            DropTarget::Row(slot) => {
                let DragKind::Subthread {
                    root, subthread, ..
                } = drag.kind
                else {
                    return;
                };
                let dragged_idx = self.dragged_row_index(drag, cx);
                let scope = DragScope::Subthreads(root);
                let visible: Vec<usize> =
                    merged_scope_rects(&self.tab_drag_rects.borrow(), scope, dragged_idx)
                        .into_iter()
                        .map(|(idx, _)| idx)
                        .collect();
                let total = self
                    .tabs_of_thread(root, self.hub.read(cx))
                    .map_or(0, |t| t.subthreads.len());
                let dest = insert_index(&visible, dragged_idx, slot, total);
                let moved =
                    self.update_thread_tabs(root, |tabs| tabs.move_subthread(subthread, dest), cx);
                if moved {
                    cx.notify();
                }
            }
            DropTarget::Side => {
                let Some(tab) = drag.tab() else {
                    return;
                };
                if drag.from == DragFrom::SplitTab {
                    self.side.tabs.select_split(&tab.key);
                    self.side.tabs.zoom_split(false);
                    self.tab_opened(tab.key.clone(), None, window, cx);
                } else {
                    let last = self.side.tabs.split.len();
                    self.side.tabs.zoom_split(false);
                    self.open_dropped_tab(drag, tab, (Pane::Split, last), window, cx);
                }
            }
            DropTarget::Composer(pane) => {
                self.append_to_composer(pane, &drag.draft_name, window, cx);
            }
            DropTarget::SidebarPin => {
                if let Some(id) = self.pinnable_dragged_artifact(drag, cx) {
                    self.pin_artifact(id, true, window, cx);
                }
            }
            DropTarget::SidebarThread(thread) => {
                if let Some(id) = drag.artifact_id() {
                    self.move_artifact(id, thread, cx);
                } else if let Some(moved) = drag.moved_thread() {
                    self.move_thread_to_space(moved, thread, cx);
                }
            }
            DropTarget::SidebarRow(drop) => {
                if let DragKind::SidebarRow { thread, .. } = drag.kind {
                    self.drop_row(thread, drop, window, cx);
                }
            }
        }
    }

    fn split_place(&self, drag: &DraggedTab, slot: usize, cx: &App) -> usize {
        let Some(scope) = drag.split_scope(self.active_thread_for_drop()) else {
            return slot;
        };
        let dragged = self.dragged_tab_index(drag, Pane::Split, cx);
        let rects = merged_scope_rects(&self.tab_drag_rects.borrow(), scope, dragged);
        let visible: Vec<usize> = rects.into_iter().map(|(idx, _)| idx).collect();
        insert_index(&visible, dragged, slot, self.side.tabs.split.len())
    }

    fn open_dropped_tab(
        &mut self,
        drag: &DraggedTab,
        tab: &Tab,
        (pane, at): (Pane, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_moved = matches!(drag.from, DragFrom::MainTab | DragFrom::SplitTab);
        if !is_moved && !self.prepare_open_dropped_tab(&tab.key, window, cx) {
            return;
        }
        let key = match pane {
            Pane::Main => self.side.tabs.open_main_at(tab.clone(), at),
            Pane::Split => self.side.tabs.open_split_at(tab.clone(), at),
        };
        self.tab_opened(key, drag.initial_at.clone(), window, cx);
    }

    fn prepare_open_dropped_tab(
        &mut self,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(existing) = self.existing_sibling_tab(key, cx) {
            self.activate_sibling_tab(existing, None, window, cx);
            return false;
        }
        if let Key::Tool(id) = key {
            self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn compute_drop_target_picks_row_slot_composer_and_side_zones() {
        let geo = DropGeometry {
            top_row: Some(rect(280., 0., 820., 44.)),
            strict_top_row: false,
            takes_main_tabs: false,
            split_row: None,
            row_mids: vec![560., 700.],
            split_mids: vec![],
            composers: vec![(Pane::Main, rect(340., 680., 460., 80.))],
            sidebar_pin: None,
            sidebar_threads: vec![],
            side_zone: Some(rect(832., 44., 268., 756.)),
            main_zone: None,
            allow_side: true,
        };

        assert_eq!(
            compute_drop_target(point(px(320.), px(20.)), &geo),
            Some(DropTarget::Row(0)),
            "pointing over the thread tab still lands after it at slot 0"
        );
        assert_eq!(
            compute_drop_target(point(px(620.), px(20.)), &geo),
            Some(DropTarget::Row(1))
        );
        assert_eq!(
            compute_drop_target(point(px(820.), px(20.)), &geo),
            Some(DropTarget::Row(2))
        );
        assert_eq!(
            compute_drop_target(point(px(500.), px(710.)), &geo),
            Some(DropTarget::Composer(Pane::Main))
        );
        assert_eq!(
            compute_drop_target(point(px(950.), px(300.)), &geo),
            Some(DropTarget::Side)
        );
        assert_eq!(
            compute_drop_target(point(px(500.), px(300.)), &geo),
            None,
            "neutral main area drops nowhere"
        );
        assert_eq!(
            compute_drop_target(point(px(120.), px(20.)), &geo),
            None,
            "sidebar area above sidebar drops nowhere"
        );

        let strict = DropGeometry {
            strict_top_row: true,
            ..geo
        };
        assert_eq!(
            compute_drop_target(point(px(500.), px(47.)), &strict),
            None,
            "strict top row requires pointer clearly inside titlebar before promoting"
        );
        assert_eq!(
            compute_drop_target(point(px(500.), px(20.)), &strict),
            Some(DropTarget::Row(0))
        );

        let narrow = DropGeometry {
            allow_side: false,
            ..strict
        };
        assert_eq!(
            compute_drop_target(point(px(950.), px(300.)), &narrow),
            None,
            "narrow window disables side drop"
        );

        let with_pin = DropGeometry {
            sidebar_pin: Some(rect(8., 64., 240., 48.)),
            ..narrow
        };
        assert_eq!(
            compute_drop_target(point(px(120.), px(84.)), &with_pin),
            Some(DropTarget::SidebarPin)
        );

        let thread = ThreadId::made_at(7);
        let with_thread = DropGeometry {
            sidebar_threads: vec![(thread, rect(8., 120., 240., 30.))],
            ..with_pin
        };
        assert_eq!(
            compute_drop_target(point(px(120.), px(130.)), &with_thread),
            Some(DropTarget::SidebarThread(thread))
        );
        assert_eq!(
            compute_drop_target(point(px(120.), px(160.)), &with_thread),
            None
        );
    }

    #[test]
    fn a_tab_from_elsewhere_is_placed_by_where_tabs_were_without_its_slot() {
        let overview = |left| vec![(0, rect(left, 10., 118., 28.))];
        let split_row = Some(rect(840., 0., 440., 48.));
        let slot = Some(rect(848., 10., 112., 28.));
        let without_slot = tab_mids(&overview(848.), None, split_row);
        assert_eq!(without_slot, [907.]);
        assert_eq!(
            tab_mids(&overview(964.), slot, split_row),
            without_slot,
            "the slot pushes Overview aside, but its place stays"
        );
        let after = Some(rect(970., 10., 112., 28.));
        assert_eq!(tab_mids(&overview(848.), after, split_row), without_slot);
        let on_the_left = Some(rect(400., 10., 112., 28.));
        assert_eq!(
            tab_mids(&overview(848.), on_the_left, split_row),
            without_slot,
            "a slot in the other pane moves nothing here"
        );
    }

    #[test]
    fn merged_scope_rects_combines_subthread_and_its_attached_tabs_into_one_span() {
        let root = ThreadId::made_at(1);
        let sub = ThreadId::made_at(2);
        let rects = vec![
            (DragScope::Subthreads(root), 0, rect(300., 7., 100., 30.)),
            (DragScope::Subthreads(root), 1, rect(404., 7., 110., 30.)),
            (DragScope::Subthreads(root), 1, rect(518., 7., 90., 30.)),
            (DragScope::Split(sub), 0, rect(518., 7., 90., 30.)),
            (DragScope::Subthreads(root), 2, rect(612., 7., 100., 30.)),
        ];

        let root_merged = merged_scope_rects(&rects, DragScope::Subthreads(root), None);
        assert_eq!(root_merged.len(), 3);
        assert_eq!(root_merged[1].0, 1);
        assert_eq!(root_merged[1].1.left(), px(404.));
        assert_eq!(root_merged[1].1.right(), px(608.));

        let sub_only = merged_scope_rects(&rects, DragScope::Split(sub), None);
        assert_eq!(sub_only.len(), 1);
        assert_eq!(sub_only[0].0, 0);
        assert_eq!(sub_only[0].1.left(), px(518.));
    }

    #[test]
    fn append_to_draft_adds_space_only_when_needed() {
        assert_eq!(append_to_draft("", "banner.tsx"), "banner.tsx");
        assert_eq!(
            append_to_draft("Check", "src/banner.tsx"),
            "Check src/banner.tsx"
        );
        assert_eq!(
            append_to_draft("Check ", "src/banner.tsx"),
            "Check src/banner.tsx"
        );
        assert_eq!(append_to_draft("Check\n", "Terminal"), "Check\nTerminal");
        assert_eq!(append_to_draft("Check", ""), "Check");
    }

    #[test]
    fn sidebar_artifact_drag_targets_whichever_thread_is_active() {
        let active = ThreadId::made_at(1);
        let other = ThreadId::made_at(2);
        let artifact = ArtifactId::made_at(3);
        let tab = Tab::new(Key::Artifact(artifact), "Budget", "layout-grid");
        let drag = DraggedTab {
            window: WindowId::from(1u64),
            kind: DragKind::Artifact { tab },
            from: DragFrom::Artifact,
            initial_at: None,
            title: "Budget".to_owned(),
            draft_name: "Budget".to_owned(),
            pr: None,
        };
        assert_eq!(drag.artifact_id(), Some(artifact));
        assert_eq!(drag.target_owner(Some(active)), Some(active));
        assert_eq!(drag.target_owner(Some(other)), Some(other));
        assert_eq!(drag.target_owner(None), None);
        assert_eq!(drag.row_scope(Some(active)), Some(DragScope::Main(active)));
        assert_eq!(
            drag.split_scope(Some(active)),
            Some(DragScope::Split(active))
        );
        assert!(!drag.can_drop_row(Some(active), true));
        assert!(drag.can_drop_side(Some(active), true, false));
        assert!(drag.can_drop_side(Some(other), true, false));
        assert!(!drag.can_drop_side(None, true, false));
        assert!(!drag.can_drop_side(Some(active), false, false));
        let from_its_row = DraggedTab {
            from: DragFrom::SplitTab,
            ..drag.clone()
        };
        assert!(from_its_row.can_drop_side(Some(active), true, true));
        assert!(!from_its_row.can_drop_side(Some(active), true, false));
        assert!(!from_its_row.can_drop_side(Some(active), false, true));
        assert!(drag.can_drop_split_bar(Some(active), true));
        assert!(drag.can_drop_split_bar(Some(other), true));
        assert!(!drag.can_drop_split_bar(None, true));

        let sub_drag = DraggedTab {
            window: WindowId::from(1u64),
            kind: DragKind::Subthread {
                root: active,
                thread: active,
                subthread: other,
                mark: None,
            },
            from: DragFrom::TopTab,
            initial_at: None,
            title: "Sub".to_owned(),
            draft_name: "Sub".to_owned(),
            pr: None,
        };
        assert!(sub_drag.can_drop_row(Some(active), true));
        assert!(!sub_drag.can_drop_row(None, true));
        assert!(sub_drag.can_drop_side(Some(active), true, false));
        assert!(!sub_drag.can_drop_side(None, true, false));
        assert!(sub_drag.can_drop_split_bar(Some(active), true));
    }
}
