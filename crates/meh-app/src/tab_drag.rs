use crate::{
    panel::subthreads::AllSubthreads,
    shell::{At, Shell},
    theme::look,
    titlebar, ui,
};
use gpui_kit::*;
use meh_client::{
    cards::CardId,
    tabs::{Key, Tab, insert_index, is_same_key, root_of},
};
use meh_proto::{id::ThreadId, pr::display::Tone, thread::State};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragScope {
    Subthreads(ThreadId),
    MainTabs(ThreadId),
    Split(ThreadId),
}

pub(crate) type TabRects = Rc<RefCell<Vec<(DragScope, usize, Bounds<Pixels>)>>>;

const GHOST_OFFSET_X: f32 = 8.;
const GHOST_OFFSET_Y: f32 = 6.;
const ROW_TOP_SLACK: f32 = 12.;
const ROW_BOTTOM_SLACK: f32 = 6.;
const CLOSED_SIDE_TOP_SLACK: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFrom {
    TopTab,
    SplitTab,
    Overview,
    Sidebar,
}

#[derive(Clone, Debug)]
pub enum DragKind {
    Tab {
        owner: ThreadId,
        tab: Tab,
    },
    Subthread {
        thread: ThreadId,
        mark: Option<State>,
    },
}

#[derive(Clone, Debug)]
pub struct DraggedTab {
    pub window: WindowId,
    pub root: ThreadId,
    pub thread: ThreadId,
    pub kind: DragKind,
    pub from: DragFrom,
    pub initial_at: Option<Value>,
    pub title: String,
    pub draft_name: String,
    pub pr: Option<(&'static str, Tone)>,
}

impl DraggedTab {
    pub fn row_scope(&self) -> DragScope {
        match &self.kind {
            DragKind::Subthread { .. } => DragScope::Subthreads(self.root),
            DragKind::Tab { owner, .. } => DragScope::MainTabs(*owner),
        }
    }

    pub fn split_scope(&self) -> Option<DragScope> {
        match &self.kind {
            DragKind::Tab { owner, .. } => Some(DragScope::Split(*owner)),
            DragKind::Subthread { .. } => None,
        }
    }

    pub fn can_drop_side(&self, current_thread: Option<ThreadId>, has_room_for_both: bool) -> bool {
        has_room_for_both
            && matches!(
                self.from,
                DragFrom::Overview | DragFrom::TopTab | DragFrom::Sidebar
            )
            && matches!(&self.kind, DragKind::Tab { owner, .. } if Some(*owner) == current_thread)
    }

    pub fn can_drop_split_bar(
        &self,
        current_thread: Option<ThreadId>,
        has_room_for_both: bool,
    ) -> bool {
        has_room_for_both
            && matches!(&self.kind, DragKind::Tab { owner, .. } if Some(*owner) == current_thread)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Row(usize),
    SplitBar(usize),
    Side,
    Composer,
    SidebarPin,
}

pub struct ActiveTabDrag {
    pub drag: DraggedTab,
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
            .rounded(px(9.))
            .bg(look.raise_3)
            .text_color(look.text)
            .font_family(crate::theme::SANS)
            .text_size(px(13.))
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
    pub split_row: Option<Bounds<Pixels>>,
    pub row_mids: Vec<f32>,
    pub split_mids: Vec<f32>,
    pub composer: Option<Bounds<Pixels>>,
    pub sidebar_pin: Option<Bounds<Pixels>>,
    pub side_zone: Option<Bounds<Pixels>>,
    pub allow_side: bool,
}

pub(crate) fn compute_drop_target(pos: Point<Pixels>, geo: &DropGeometry) -> Option<DropTarget> {
    if let Some(pin) = geo.sidebar_pin
        && pin.contains(&pos)
    {
        return Some(DropTarget::SidebarPin);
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
        return Some(DropTarget::Row(slot));
    }
    if let Some(composer) = geo.composer
        && composer.contains(&pos)
    {
        return Some(DropTarget::Composer);
    }
    if geo.allow_side
        && let Some(side) = geo.side_zone
        && side.contains(&pos)
    {
        return Some(DropTarget::Side);
    }
    None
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

    pub(crate) fn tab_drag_target(&self, cx: &App) -> Option<DropTarget> {
        self.active_tab_drag(cx).and_then(|active| active.target)
    }

    fn drop_thread_for(&self, drag: &DraggedTab) -> Option<ThreadId> {
        if drag.from == DragFrom::Sidebar && self.at != At::Thread(drag.thread) {
            return None;
        }
        self.side.thread
    }

    pub(crate) fn is_side_drop_lit(&self, window: &Window, cx: &App) -> bool {
        let has_room = !self.is_narrow_workspace(window);
        self.active_tab_drag(cx).is_some_and(|active| {
            active
                .drag
                .can_drop_side(self.drop_thread_for(&active.drag), has_room)
                && active.target == Some(DropTarget::Side)
        })
    }

    pub(crate) fn make_sidebar_artifact_drag(
        &self,
        owner: ThreadId,
        artifact: meh_proto::id::ArtifactId,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let index = &self.hub.read(cx).index;
        let summary = index.artifacts.get(&artifact)?;
        if summary.archived_at_ms.is_some() {
            return None;
        }
        let tab = Tab::artifact(summary);
        let root = root_of(index, owner);
        let title = self.tab_title(&tab);
        let draft_name = draft_name_for(&tab, &title);
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            root,
            thread: owner,
            kind: DragKind::Tab { owner, tab },
            from: DragFrom::Sidebar,
            initial_at: None,
            title,
            draft_name,
            pr: None,
        })
    }

    pub(crate) fn make_dragged_tab(
        &self,
        tab: Tab,
        from: DragFrom,
        initial_at: Option<Value>,
        custom_title: Option<String>,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let thread = self.side.thread?;
        let root = root_of(&self.hub.read(cx).index, thread);
        let title = custom_title.unwrap_or_else(|| self.tab_title(&tab));
        let draft_name = draft_name_for(&tab, &title);
        let pr = self.pull_request_of(thread, &tab.key, cx);
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            root,
            thread,
            kind: DragKind::Tab { owner: thread, tab },
            from,
            initial_at,
            title,
            draft_name,
            pr,
        })
    }

    pub(crate) fn make_row_tab_drag(
        &self,
        owner: ThreadId,
        tab: Tab,
        title: String,
        window: &Window,
        cx: &App,
    ) -> Option<DraggedTab> {
        let thread = self.side.thread?;
        let root = root_of(&self.hub.read(cx).index, thread);
        let draft_name = draft_name_for(&tab, &title);
        let pr = self.pull_request_of(owner, &tab.key, cx);
        Some(DraggedTab {
            window: window.window_handle().window_id(),
            root,
            thread,
            kind: DragKind::Tab { owner, tab },
            from: DragFrom::TopTab,
            initial_at: None,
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
            root,
            thread,
            kind: DragKind::Subthread { thread: sub, mark },
            from: DragFrom::TopTab,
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
                (DragKind::Tab { tab, .. }, None) => GhostLeading::Icon(tab.icon.clone()),
                (DragKind::Subthread { mark: Some(s), .. }, None) => GhostLeading::Mark(*s),
                (DragKind::Subthread { mark: None, .. }, None) => GhostLeading::None,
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
        self.tab_drag = Some(ActiveTabDrag {
            drag,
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
        if !drag.can_drop_side(
            self.drop_thread_for(&drag),
            !self.is_narrow_workspace(window),
        ) && self
            .tab_drag
            .as_ref()
            .is_some_and(|it| it.target == Some(DropTarget::Side))
            && let Some(active) = &mut self.tab_drag
        {
            active.target = None;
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
        let next = self.tab_drop_target(event.event.position, &drag, window, cx);
        if let Some(active) = &mut self.tab_drag
            && active.target != next
        {
            active.target = next;
            cx.notify();
        }
    }

    pub(crate) fn finish_tab_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active_tab_drag(cx) else {
            return false;
        };
        if active.drag.window != window.window_handle().window_id() {
            return false;
        }
        let Some(active) = self.tab_drag.take() else {
            return false;
        };
        cx.stop_active_drag(window);
        if let Some(target) = active.target {
            self.apply_tab_drop(&active.drag, target, window, cx);
        }
        cx.notify();
        true
    }

    fn is_tab_drag_valid(&self, drag: &DraggedTab, cx: &App) -> bool {
        if self.shows_trouble || self.is_covered(cx) {
            return false;
        }
        let hub = self.hub.read(cx);
        if drag.from == DragFrom::Sidebar {
            return matches!(
                &drag.kind,
                DragKind::Tab {
                    tab: Tab {
                        key: Key::Artifact(id),
                        ..
                    },
                    ..
                } if hub
                    .index
                    .artifacts
                    .get(id)
                    .is_some_and(|s| s.archived_at_ms.is_none())
            );
        }
        if self.at != At::Thread(drag.thread) || self.side.thread != Some(drag.thread) {
            return false;
        }
        if root_of(&hub.index, drag.thread) != drag.root {
            return false;
        }
        match &drag.kind {
            DragKind::Subthread { thread: sub, .. } => {
                hub.index.threads.contains_key(sub)
                    && root_of(&hub.index, *sub) == drag.root
                    && self
                        .tabs_of_thread(drag.root, hub)
                        .is_some_and(|tabs| tabs.has_subthread(*sub))
            }
            DragKind::Tab { owner, tab } => {
                if drag.from == DragFrom::TopTab
                    && !self
                        .tabs_of_thread(*owner, hub)
                        .is_some_and(|tabs| tabs.has_main(&tab.key))
                {
                    return false;
                }
                if drag.from == DragFrom::SplitTab
                    && !self
                        .tabs_of_thread(*owner, hub)
                        .is_some_and(|tabs| tabs.has_split_key(&tab.key))
                {
                    return false;
                }
                if *owner == drag.thread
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
            DragKind::Subthread { thread: sub, .. } => self
                .tabs_of_thread(drag.root, hub)?
                .subthreads
                .iter()
                .position(|it| it.thread == *sub),
            DragKind::Tab { owner, tab } if drag.from == DragFrom::TopTab => self
                .tabs_of_thread(*owner, hub)?
                .main
                .iter()
                .position(|t| is_same_key(&t.key, &tab.key)),
            DragKind::Tab { .. } => None,
        }
    }

    fn dragged_split_index(&self, drag: &DraggedTab, cx: &App) -> Option<usize> {
        if drag.from != DragFrom::SplitTab {
            return None;
        }
        let DragKind::Tab { owner, tab } = &drag.kind else {
            return None;
        };
        self.tabs_of_thread(*owner, self.hub.read(cx))?
            .split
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
        let narrow = self.is_narrow_workspace(window);
        let rects = self.tab_drag_rects.borrow();
        let row_scope = drag.row_scope();
        let dragged_row = self.dragged_row_index(drag, cx);
        let row_mids = merged_scope_rects(&rects, row_scope, dragged_row)
            .into_iter()
            .map(|(_, bounds)| f32::from(bounds.left() + bounds.size.width / 2.))
            .collect();
        let split_mids = drag
            .split_scope()
            .map(|scope| {
                let dragged_split = self.dragged_split_index(drag, cx);
                merged_scope_rects(&rects, scope, dragged_split)
                    .into_iter()
                    .map(|(_, bounds)| f32::from(bounds.left() + bounds.size.width / 2.))
                    .collect()
            })
            .unwrap_or_default();
        drop(rects);

        let drop_thread = self.drop_thread_for(drag);
        let allow_thread_targets =
            drag.from != DragFrom::Sidebar || drop_thread == Some(drag.thread);
        let composer =
            (allow_thread_targets && !self.is_side_alone(window) && self.expired(cx).is_none())
                .then(|| self.composer_bounds.get())
                .flatten();
        let sidebar_pin = matches!(
            &drag.kind,
            DragKind::Tab {
                tab: Tab {
                    key: Key::Artifact(_),
                    ..
                },
                ..
            }
        )
        .then(|| self.sidebar_pin_bounds.get())
        .flatten();
        let pane_open = self.is_right_pane_visible(window);
        let allow_split_bar = drag.can_drop_split_bar(drop_thread, !narrow);
        let allow_side = drag.can_drop_side(drop_thread, !narrow);
        let side_zone = allow_side.then(|| {
            let viewport = window.viewport_size();
            let width = px(self.widths(window).side_drop_width(pane_open));
            let top = px(titlebar::HEADER + if pane_open { 0. } else { CLOSED_SIDE_TOP_SLACK });
            Bounds::from_corners(
                point((viewport.width - width).max(px(0.)), top),
                point(viewport.width, viewport.height),
            )
        });
        compute_drop_target(
            pos,
            &DropGeometry {
                top_row: (!narrow && allow_thread_targets)
                    .then(|| self.tab_drag_row.get())
                    .flatten(),
                strict_top_row: matches!(
                    drag.from,
                    DragFrom::SplitTab | DragFrom::Overview | DragFrom::Sidebar
                ),
                split_row: allow_split_bar.then(|| self.split_drag_row.get()).flatten(),
                row_mids,
                split_mids,
                composer,
                sidebar_pin,
                side_zone,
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
        if !self.is_tab_drag_valid(drag, cx) {
            return;
        }
        match target {
            DropTarget::SplitBar(slot) => {
                let DragKind::Tab { owner, tab } = &drag.kind else {
                    return;
                };
                if Some(*owner) != self.drop_thread_for(drag) {
                    return;
                }
                let scope = DragScope::Split(*owner);
                let dragged_idx = self.dragged_split_index(drag, cx);
                let visible: Vec<usize> =
                    merged_scope_rects(&self.tab_drag_rects.borrow(), scope, dragged_idx)
                        .into_iter()
                        .map(|(idx, _)| idx)
                        .collect();
                let total = self.side.tabs.split.len();
                let dest = insert_index(&visible, dragged_idx, slot, total);
                match drag.from {
                    DragFrom::SplitTab => {
                        let pinned = self.side.tabs.pin_preview(&tab.key);
                        let moved = self.side.tabs.move_split(&tab.key, dest);
                        if moved || pinned {
                            self.keep_tabs(cx);
                            cx.notify();
                        }
                    }
                    DragFrom::TopTab => {
                        self.move_main_tab_to_split(&tab.key, Some(dest), window, cx);
                    }
                    DragFrom::Overview | DragFrom::Sidebar => {
                        if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
                            self.activate_sibling_tab(existing, None, window, cx);
                            return;
                        }
                        if let Key::Tool(id) = &tab.key {
                            self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
                        }
                        self.side.clicked = None;
                        self.side.subthreads = AllSubthreads::default();
                        let key = self.side.tabs.open_split_at(tab.clone(), dest);
                        self.finish_open_dropped_split(drag, key, window, cx);
                    }
                }
            }
            DropTarget::Row(slot) => {
                let scope = drag.row_scope();
                let dragged_idx = self.dragged_row_index(drag, cx);
                let visible: Vec<usize> =
                    merged_scope_rects(&self.tab_drag_rects.borrow(), scope, dragged_idx)
                        .into_iter()
                        .map(|(idx, _)| idx)
                        .collect();
                match &drag.kind {
                    DragKind::Subthread { thread: sub, .. } => {
                        let total = self
                            .tabs_of_thread(drag.root, self.hub.read(cx))
                            .map_or(0, |t| t.subthreads.len());
                        let dest = insert_index(&visible, dragged_idx, slot, total);
                        let moved = self.update_thread_tabs(
                            drag.root,
                            |tabs| tabs.move_subthread(*sub, dest),
                            cx,
                        );
                        if moved {
                            cx.notify();
                        }
                    }
                    DragKind::Tab { owner, tab } => {
                        let total = self
                            .tabs_of_thread(*owner, self.hub.read(cx))
                            .map_or(0, |t| t.main.len());
                        let dest = insert_index(&visible, dragged_idx, slot, total);
                        match drag.from {
                            DragFrom::TopTab => {
                                let moved = self.update_thread_tabs(
                                    *owner,
                                    |tabs| tabs.move_main(&tab.key, dest),
                                    cx,
                                );
                                if moved {
                                    cx.notify();
                                }
                            }
                            DragFrom::SplitTab => {
                                if Some(*owner) != self.side.thread {
                                    return;
                                }
                                let key = self.side.tabs.open_in_main_at(tab.clone(), dest);
                                if !self.side.tabs.has_split() {
                                    self.side.temp_right_open = false;
                                }
                                self.finish_open_dropped_main(drag, key, window, cx);
                            }
                            DragFrom::Overview | DragFrom::Sidebar => {
                                if Some(*owner) != self.drop_thread_for(drag) {
                                    return;
                                }
                                if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
                                    self.activate_sibling_tab(existing, None, window, cx);
                                    return;
                                }
                                if let Key::Tool(id) = &tab.key {
                                    self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
                                }
                                self.side.clicked = None;
                                self.side.subthreads = AllSubthreads::default();
                                let key = self.side.tabs.open_in_main_at(tab.clone(), dest);
                                self.finish_open_dropped_main(drag, key, window, cx);
                            }
                        }
                    }
                }
            }
            DropTarget::Side => {
                if !drag.can_drop_side(
                    self.drop_thread_for(drag),
                    !self.is_narrow_workspace(window),
                ) {
                    return;
                }
                let DragKind::Tab { tab, .. } = &drag.kind else {
                    return;
                };
                match drag.from {
                    DragFrom::TopTab => {
                        self.move_main_tab_to_split(&tab.key, None, window, cx);
                    }
                    DragFrom::Overview | DragFrom::Sidebar => {
                        if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
                            self.activate_sibling_tab(existing, None, window, cx);
                            return;
                        }
                        if let Key::Tool(id) = &tab.key {
                            self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
                        }
                        self.side.clicked = None;
                        self.side.subthreads = AllSubthreads::default();
                        let key = self.side.tabs.open_in_split(tab.clone());
                        self.finish_open_dropped_split(drag, key, window, cx);
                    }
                    DragFrom::SplitTab => {}
                }
            }
            DropTarget::Composer => {
                if (drag.from != DragFrom::Sidebar
                    || self.drop_thread_for(drag) == Some(drag.thread))
                    && !self.is_side_alone(window)
                    && self.expired(cx).is_none()
                {
                    self.append_to_composer(&drag.draft_name, window, cx);
                }
            }
            DropTarget::SidebarPin => {
                if let DragKind::Tab {
                    tab:
                        Tab {
                            key: Key::Artifact(id),
                            ..
                        },
                    ..
                } = &drag.kind
                {
                    self.pin_artifact(*id, true, window, cx);
                }
            }
        }
    }

    fn finish_open_dropped_split(
        &mut self,
        drag: &DraggedTab,
        key: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let narrow = self.is_narrow_workspace(window);
        if !self.kept.panel_open {
            self.side.temp_right_open = true;
        }
        if narrow {
            self.side.narrow_pane_open = true;
        }
        let id = CardId::new(drag.thread, key);
        self.ensure_card(&id, drag.initial_at.clone(), false, window, cx);
        if let Some(card) = self.cards.get_mut(&id) {
            card.set_in_tab(narrow, cx);
        }
        if self.is_side_alone(window) {
            self.let_go_of_page(cx);
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
    }

    fn finish_open_dropped_main(
        &mut self,
        drag: &DraggedTab,
        key: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = CardId::new(drag.thread, key);
        self.ensure_card(&id, drag.initial_at.clone(), false, window, cx);
        if let Some(card) = self.cards.get_mut(&id) {
            card.set_in_tab(true, cx);
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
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
            split_row: None,
            row_mids: vec![560., 700.],
            split_mids: vec![],
            composer: Some(rect(340., 680., 460., 80.)),
            sidebar_pin: None,
            side_zone: Some(rect(832., 44., 268., 756.)),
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
            Some(DropTarget::Composer)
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
    }

    #[test]
    fn merged_scope_rects_combines_subthread_and_its_attached_tabs_into_one_span() {
        let root = ThreadId::made_at(1);
        let sub = ThreadId::made_at(2);
        let rects = vec![
            (DragScope::Subthreads(root), 0, rect(300., 7., 100., 30.)),
            (DragScope::Subthreads(root), 1, rect(404., 7., 110., 30.)),
            (DragScope::Subthreads(root), 1, rect(518., 7., 90., 30.)),
            (DragScope::MainTabs(sub), 0, rect(518., 7., 90., 30.)),
            (DragScope::Subthreads(root), 2, rect(612., 7., 100., 30.)),
        ];

        let root_merged = merged_scope_rects(&rects, DragScope::Subthreads(root), None);
        assert_eq!(root_merged.len(), 3);
        assert_eq!(root_merged[1].0, 1);
        assert_eq!(root_merged[1].1.left(), px(404.));
        assert_eq!(root_merged[1].1.right(), px(608.));

        let sub_only = merged_scope_rects(&rects, DragScope::MainTabs(sub), None);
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
    fn sidebar_artifact_drag_only_drops_into_its_owning_thread() {
        let owner = ThreadId::made_at(1);
        let other = ThreadId::made_at(2);
        let tab = Tab::new(
            Key::Artifact(meh_proto::id::ArtifactId::made_at(3)),
            "Budget",
            "layout-grid",
        );
        let drag = DraggedTab {
            window: WindowId::from(1u64),
            root: owner,
            thread: owner,
            kind: DragKind::Tab { owner, tab },
            from: DragFrom::Sidebar,
            initial_at: None,
            title: "Budget".to_owned(),
            draft_name: "Budget".to_owned(),
            pr: None,
        };
        assert!(drag.can_drop_side(Some(owner), true));
        assert!(!drag.can_drop_side(Some(other), true));
        assert!(!drag.can_drop_side(None, true));
        assert!(drag.can_drop_split_bar(Some(owner), true));
        assert!(!drag.can_drop_split_bar(Some(other), true));
        assert!(!drag.can_drop_split_bar(None, true));
    }
}
