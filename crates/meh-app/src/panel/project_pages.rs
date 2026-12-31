use super::{
    extension_pages::Rendered, html_page::why_not, select::estimated_segmented_width,
    view::uses_card_rows,
};
use crate::cards::panel::{first_that_fits, seen_view as seen};
use crate::{
    app_state::Status,
    rows::group,
    shell::{At, Shell},
    theme::look,
    ui::{self, Hangs as _, Ring as _, mono, sentence},
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    extensions::Pages,
    now_ms,
    query::{LiveQuery, Shows},
    views::{
        PageHistory, PageHistoryEntry, SelectControl, is_segmented_pick, place, updated_label,
    },
};
use meh_link::api::views::{Inside, LookAtPage, Looked, PageOf, Saw};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ProjectId,
    ui::{Button, PageDestination, Step, View},
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const FRESHNESS_TICK: Duration = Duration::from_secs(30);

const PAGE_SIDES: f32 = 24.;
pub const WIDEST_TEXT: Pixels = px(748.);
pub const WIDEST_DATA: Pixels = px(960.);
const WIDEST_PICK: Pixels = px(200.);
const SCROLLED_STATUS_THRESHOLD: Pixels = px(-16.);
const MAX_CACHED_LAST_GOOD: usize = 8;

#[derive(Default)]
struct Left {
    looking: Value,
    shown_at: Option<Value>,
    last_good: Option<Arc<Looked>>,
    last_good_use: u64,
    pending_scroll: Option<f32>,
    scroll: ScrollHandle,
}

#[derive(Clone, Debug, PartialEq)]
struct PickedProject {
    key: String,
    value: Option<Value>,
}

#[derive(Default)]
pub struct InProjects {
    left: BTreeMap<(ProjectId, ExtensionId, Option<PageId>), Left>,
    last_good_uses: u64,
    look: Option<LiveQuery<LookAtPage>>,
    picked: Option<PickedProject>,
    freshness_tick: Option<Task<()>>,
    pub(super) project_history: PageHistory<f32>,
}

impl InProjects {
    fn now(&self) -> Shows<Looked> {
        let nothing = Shows::NotYet { is_slow: false };
        self.look.as_ref().map_or(nothing, LiveQuery::now)
    }

    pub(super) fn shown(&self) -> Shows<Looked> {
        let nothing = Shows::NotYet { is_slow: false };
        let look = self.look.as_ref();
        look.map_or(nothing, LiveQuery::without_drawing)
    }

    pub(super) fn asked(&self) -> Option<&LookAtPage> {
        self.look.as_ref().map(LiveQuery::of)
    }

    pub(super) fn asks_again(&self) -> bool {
        let Some(look) = &self.look else {
            return false;
        };
        look.asks_again();
        true
    }

    pub(super) fn reload(&self) -> bool {
        let Some(look) = &self.look else {
            return false;
        };
        look.reload();
        true
    }

    pub(super) fn is_reloading(&self) -> bool {
        self.look.as_ref().is_some_and(LiveQuery::is_reloading)
    }

    pub(super) fn has_failed(&self) -> bool {
        let now = self.shown();
        matches!(now, Shows::Not { .. })
            || matches!(now.answer().map(|its| &its.is), Some(Saw::Failed(_)))
    }

    pub(crate) fn clear_history(&mut self) {
        self.project_history.clear();
    }

    pub(super) fn waits(&self) -> bool {
        self.picked.is_some()
    }

    pub(super) fn is_slow(&self) -> bool {
        matches!(self.shown(), Shows::Before { is_slow: true, .. })
    }

    fn is_slow_to_open(&self, now: &Shows<Looked>) -> bool {
        matches!(now, Shows::Before { is_slow: true, .. }) && self.picked.is_none()
    }

    pub(super) fn picked_in(&self, key: &str) -> Option<Option<&Value>> {
        let picked = self.picked.as_ref().filter(|picked| picked.key == key)?;
        Some(picked.value.as_ref())
    }

    fn sync_identity(
        &mut self,
        page: (ProjectId, ExtensionId, Option<PageId>),
        current_from: &str,
    ) {
        for (&(project, ext, _), left) in &mut self.left {
            if (project, ext) == (page.0, page.1)
                && left
                    .last_good
                    .as_ref()
                    .is_some_and(|good| good.from != current_from)
            {
                left.last_good = None;
                left.last_good_use = 0;
            }
        }
    }

    fn trim_last_good(&mut self) {
        let cached: Vec<_> = self
            .left
            .iter()
            .filter_map(|(&key, left)| left.last_good.as_ref().map(|_| (left.last_good_use, key)))
            .collect();
        if cached.len() <= MAX_CACHED_LAST_GOOD {
            return;
        }
        let mut by_age = cached;
        by_age.sort_by_key(|(used, _)| *used);
        let drop_count = by_age.len() - MAX_CACHED_LAST_GOOD;
        for (_, key) in by_age.into_iter().take(drop_count) {
            if let Some(left) = self.left.get_mut(&key) {
                left.last_good = None;
                left.last_good_use = 0;
            }
        }
    }

    fn note_now(
        &mut self,
        page: (ProjectId, ExtensionId, Option<PageId>),
        current_from: Option<&str>,
        now: &Shows<Looked>,
    ) {
        if let Some(from) = current_from {
            self.sync_identity(page, from);
        }
        match now {
            Shows::Here { answer, .. } => {
                let matches_from = current_from.is_none_or(|from| answer.from == from);
                if matches_from
                    && seen(answer).is_some()
                    && let Some(left) = self.left.get_mut(&page)
                {
                    self.last_good_uses += 1;
                    left.shown_at = Some(left.looking.clone());
                    left.last_good = Some(answer.clone());
                    left.last_good_use = self.last_good_uses;
                    if let Some(scroll) = left.pending_scroll.take() {
                        left.scroll.set_offset(point(px(0.), px(scroll)));
                    }
                    self.trim_last_good();
                }
                self.picked = None;
            }
            Shows::Not { .. } => {
                self.picked = None;
            }
            Shows::Before { .. } | Shows::NotYet { .. } => {}
        }
    }
}

impl Shell {
    pub fn pages(&self, cx: &App) -> Pages {
        let index = &self.hub.read(cx).index;
        let threads = &index.threads;
        let here = match self.at {
            At::Thread(thread) => threads.get(&thread).and_then(|its| its.target.project()),
            At::New(target) => target.and_then(|its| its.project()),
            At::Extension(project, ..) | At::Project(project) => Some(project),
            _ => None,
        };
        Pages::of(index, here)
    }

    pub fn page_tab(&self, cx: &App) -> Option<(&'static str, String)> {
        let pages = self.pages(cx);
        match self.at {
            At::Extension(_, id, page) => pages
                .get(id, page)
                .map(|page| (ui::known_icon(&page.icon), page.name.clone())),
            At::PageOfAccount(id, page) => pages
                .of_account(id, page)
                .map(|page| (ui::known_icon(&page.icon), page.name.clone())),
            _ => None,
        }
    }

    pub fn name_of_page(&self, cx: &App) -> Option<String> {
        self.page_tab(cx).map(|(_, name)| name)
    }

    pub(super) fn leaves_a_page_thats_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hub.read(cx).status == Status::Online {
            self.at = At::Nothing;
            self.new_thread(window, cx);
        }
    }

    pub fn page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(project, id, page) = self.at else {
            self.in_projects.look = None;
            self.in_projects.picked = None;
            return;
        };
        let hub = self.hub.read(cx);
        let is_there = hub.index.state.projects.contains_key(&project);
        let its = place(&hub.index, id.as_str(), page, Inside::Project).filter(|_| is_there);
        let Some(its) = its else {
            return self.leaves_a_page_thats_gone(window, cx);
        };
        let current_from = its.from.clone();
        self.in_projects
            .sync_identity((project, id, page), &current_from);
        let left = self
            .in_projects
            .left
            .entry((project, id, page))
            .or_default();
        let next = LookAtPage {
            extension: its.extension.clone(),
            page,
            of: PageOf::Project { project },
            at: Some(left.looking.clone()).filter(|at| !at.is_null()),
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        };
        let is_the_same = |look: &LookAtPage| {
            (&look.extension, look.page, look.of) == (&next.extension, next.page, next.of)
        };
        match &mut self.in_projects.look {
            Some(look) if *look.of() == next => {}
            Some(look) if is_the_same(look.of()) => look.turns_to(next),
            look => {
                self.in_projects.picked = None;
                *look = Some(hub.board.shows(next));
            }
        }
        let now = self.in_projects.shown();
        self.in_projects
            .note_now((project, id, page), Some(&current_from), &now);
        self.project_page_stays((project, id, page), window, cx);
    }

    fn project_page_stays(
        &mut self,
        page: (ProjectId, ExtensionId, Option<PageId>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = why_not(&self.in_projects.shown()).or_else(|| self.why_in_project_is_old());
        let left = self.in_projects.left.get(&page);
        let left = left.map(|its| its.looking.clone());
        let Some((why, at)) = why.zip(left) else {
            return;
        };
        let why = sentence(&why);
        self.html_refresh_failed(&why, cx);
        if self.html_step_failed(&at, &why, cx) {
            let before = self.html.read(cx).at().cloned().unwrap_or_default();
            let history = self.html.update(cx, |html, _| html.history.take());
            self.look_in_page(before, window, cx);
            self.html.update(cx, |html, _| html.history = history);
        }
    }

    pub(super) fn look_in_page(
        &mut self,
        open: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.in_projects.picked = None;
        self.set_project_page_at(open, window, cx);
    }

    pub(super) fn look_in_page_picked(
        &mut self,
        open: Value,
        key: &str,
        value: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.in_projects.picked = Some(PickedProject {
            key: key.to_owned(),
            value,
        });
        self.set_project_page_at(open, window, cx);
    }

    fn set_project_page_at(&mut self, open: Value, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(project, id, page) = self.at else {
            return;
        };
        self.fields.in_view.clear();
        self.html.update(cx, |html, _| html.history = None);
        let left = self
            .in_projects
            .left
            .entry((project, id, page))
            .or_default();
        left.looking = open;
        left.scroll = ScrollHandle::new();
        self.page_changed(window, cx);
        cx.notify();
    }

    pub(super) fn why_in_project_is_old(&self) -> Option<String> {
        let now = self.in_projects.now();
        now.here().and_then(|_| now.why_not())
    }

    pub fn render_in_project(
        &mut self,
        project: ProjectId,
        id: ExtensionId,
        page: Option<PageId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.in_projects.left.contains_key(&(project, id, page)) {
            return div().into_any_element();
        }
        let current_from = place(&self.hub.read(cx).index, id.as_str(), page, Inside::Project)
            .map(|its| its.from.clone());
        let now = self.in_projects.now();
        self.in_projects
            .note_now((project, id, page), current_from.as_deref(), &now);
        let Some(left) = self.in_projects.left.get(&(project, id, page)) else {
            return div().into_any_element();
        };
        let (scroll, looking, shown_at, last_good) = (
            left.scroll.clone(),
            left.looking.clone(),
            left.shown_at.clone(),
            left.last_good
                .clone()
                .filter(|good| current_from.as_deref().is_none_or(|from| good.from == from)),
        );
        let shown = now.answer().cloned();
        let up = shown.as_ref().and_then(|its| its.around.up.clone());
        let trail: &[Step] = shown
            .as_ref()
            .map(|its| its.around.trail.as_slice())
            .unwrap_or_default();
        let trouble = match shown.as_ref().map(|its| &its.is) {
            Some(Saw::Failed(why)) => Some(sentence(why)),
            Some(Saw::View(_)) => None,
            None => now.why_not().map(|why| sentence(&why)),
        };
        let view = shown
            .as_deref()
            .and_then(seen)
            .filter(|_| trouble.is_none());
        let picks_view = view.or_else(|| last_good.as_deref().and_then(seen));
        let updated_ms = shown
            .as_ref()
            .and_then(|its| its.around.updated_ms)
            .or_else(|| last_good.as_ref().and_then(|its| its.around.updated_ms));
        let is_before = matches!(now, Shows::Before { .. });
        let is_failed = matches!(now, Shows::Not { .. });
        let has_step = project_has_step(
            shown.as_deref(),
            view,
            shown_at.as_ref(),
            &looking,
            is_before,
            is_failed,
        );
        let history_back = history_back_state(
            &self.in_projects.project_history,
            page,
            Some(&looking),
            has_step,
        );
        let html_step = self.html_back(up.as_ref(), cx).map(|to| to.is_some());
        let back_kind = resolve_page_back(
            html_step,
            has_step,
            history_back.at_landing,
            history_back.pops_history,
        );
        let from_label = history_back.from_label;
        let back = match back_kind {
            PageBackKind::Html => Some(self.back_in_html(up, cx)),
            PageBackKind::History => Some(Self::render_back(
                |shell, window, cx| {
                    shell.pop_project_history(window, cx);
                },
                cx,
            )),
            PageBackKind::Up => Some(self.back_to(up.unwrap_or_default(), cx)),
            PageBackKind::None => None,
        };
        let is_reloading = self.in_projects.is_reloading();
        let is_slow_loading = self.in_projects.is_slow_to_open(&now);
        let dim_body = matches!(now, Shows::Before { is_slow: true, .. });
        let show_cold_loading = matches!(now, Shows::NotYet { is_slow: true });
        let why_old = self.why_page_is_old();
        let key = format!("{project}:{id:?}:{page:?}");
        if trouble.is_none() && Self::is_html_page(shown.as_ref()) {
            let status = self.page_status(is_slow_loading, dim_body, why_old, cx);
            let whose = self.render_whose_page(self.at, cx);
            let header = self.page_nav_bar(
                PageNav {
                    back,
                    trail,
                    from_label: (back_kind == PageBackKind::History)
                        .then_some(from_label)
                        .flatten(),
                    whose,
                    status,
                    freshness: None,
                    max_width: WIDEST_DATA,
                    padded: true,
                },
                window,
                cx,
            );
            self.sync_freshness_tick(false, cx);
            return fills_a_page(header, self.render_html_page(cx));
        }
        self.render_native_extension_page(
            NativePage {
                scroll_id: format!("page-{project}-{id:?}-{page:?}"),
                key,
                view,
                picks_view,
                back,
                trail,
                from_label,
                updated_ms,
                is_reloading,
                is_slow_loading,
                dim_body,
                show_cold_loading,
                why_old,
                says: trouble,
                row: None,
                scroll,
            },
            window,
            cx,
        )
    }

    pub(crate) fn reload_current_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.at {
            At::Extension(..) => {
                if Self::is_html_page(self.in_projects.shown().answer()) {
                    return false;
                }
                let ok = self.in_projects.reload();
                if ok {
                    cx.notify();
                }
                ok
            }
            At::PageOfAccount(..) => {
                let shown = self.fields.its_view.shown().map(|(looked, _)| looked);
                if Self::is_html_page(shown.as_ref()) {
                    return false;
                }
                self.reload_account_page(cx)
            }
            _ => false,
        }
    }

    pub(crate) fn open_destination(
        &mut self,
        dest: PageDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.at {
            At::Extension(project, ext_id, current_page) => {
                let has_target = {
                    let index = &self.hub.read(cx).index;
                    index.state.projects.contains_key(&project)
                        && place(index, ext_id.as_str(), dest.page, Inside::Project).is_some()
                };
                if !has_target {
                    return;
                }
                let (origin_at, origin_scroll) = self
                    .in_projects
                    .left
                    .get(&(project, ext_id, current_page))
                    .map(|left| {
                        (
                            Some(left.looking.clone()).filter(|at| !at.is_null()),
                            f32::from(left.scroll.offset().y),
                        )
                    })
                    .unwrap_or((None, 0.0));
                let landed_at = Some(dest.at.clone()).filter(|at| !at.is_null());
                let label = self.name_of_page(cx);
                self.in_projects.project_history.push(PageHistoryEntry {
                    page: current_page,
                    at: origin_at,
                    scroll: origin_scroll,
                    label,
                    takes_a_step: false,
                    landed_page: dest.page,
                    landed_at,
                });
                self.in_projects.picked = None;
                self.fields.in_view.clear();
                let target_left = self
                    .in_projects
                    .left
                    .entry((project, ext_id, dest.page))
                    .or_default();
                target_left.looking = dest.at;
                target_left.pending_scroll = None;
                target_left.scroll = ScrollHandle::new();
                if dest.page == current_page {
                    self.page_changed(window, cx);
                    cx.notify();
                } else {
                    self.move_to_page_destination(
                        At::Extension(project, ext_id, dest.page),
                        window,
                        cx,
                    );
                }
            }
            At::PageOfAccount(ext_id, current_page) => {
                let has_target = place(
                    &self.hub.read(cx).index,
                    ext_id.as_str(),
                    dest.page,
                    Inside::Account,
                )
                .is_some();
                if !has_target {
                    return;
                }
                let origin_at = self
                    .fields
                    .its_view
                    .looking_at()
                    .cloned()
                    .filter(|at| !at.is_null());
                let origin_scroll = f32::from(self.fields.scroll.offset().y);
                let landed_at = Some(dest.at.clone()).filter(|at| !at.is_null());
                let label = self.name_of_page(cx);
                let takes_a_step = self.fields.its_view.is_taking_a_step();
                self.fields.account_nav.history.push(PageHistoryEntry {
                    page: current_page,
                    at: origin_at,
                    scroll: origin_scroll,
                    label,
                    takes_a_step,
                    landed_page: dest.page,
                    landed_at: landed_at.clone(),
                });
                if dest.page == current_page {
                    self.look_in_its_view(landed_at, window, cx);
                } else {
                    self.fields.account_nav.pending_at = Some(landed_at);
                    self.fields.account_nav.pending_step = None;
                    self.fields.account_nav.pending_scroll = None;
                    self.move_to_page_destination(At::PageOfAccount(ext_id, dest.page), window, cx);
                }
            }
            _ => {}
        }
    }

    fn pop_project_history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let At::Extension(project, ext_id, current_page) = self.at else {
            return false;
        };
        let Some(entry) = self.in_projects.project_history.pop() else {
            return false;
        };
        self.in_projects.picked = None;
        self.fields.in_view.clear();
        let left = self
            .in_projects
            .left
            .entry((project, ext_id, entry.page))
            .or_default();
        left.looking = entry.at.unwrap_or(Value::Null);
        left.pending_scroll = Some(entry.scroll);
        left.scroll.set_offset(point(px(0.), px(entry.scroll)));
        if entry.page == current_page {
            self.page_changed(window, cx);
            cx.notify();
        } else {
            self.move_to_page_destination(At::Extension(project, ext_id, entry.page), window, cx);
        }
        true
    }

    fn pop_account_history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let At::PageOfAccount(ext_id, current_page) = self.at else {
            return false;
        };
        let Some(entry) = self.fields.account_nav.history.pop() else {
            return false;
        };
        self.fields.account_nav.pending_scroll = Some(entry.scroll);
        if entry.page == current_page {
            self.fields.its_view.set_takes_a_step(entry.takes_a_step);
            self.look_in_its_view(entry.at, window, cx);
        } else {
            self.fields.account_nav.pending_at = Some(entry.at);
            self.fields.account_nav.pending_step = Some(entry.takes_a_step);
            self.move_to_page_destination(At::PageOfAccount(ext_id, entry.page), window, cx);
        }
        true
    }

    pub(crate) fn is_on_native_page(&self, cx: &App) -> bool {
        if self.over.is_some()
            || self.setup.is_some()
            || self.is_covered(cx)
            || self.has_extension_dialog()
            || self.has_artifact_extension_dialog()
        {
            return false;
        }
        match self.at {
            At::Extension(..) => !Self::is_html_page(self.in_projects.shown().answer()),
            At::PageOfAccount(..) => {
                let shown = self.fields.its_view.shown().map(|(looked, _)| looked);
                !Self::is_html_page(shown.as_ref())
            }
            _ => false,
        }
    }

    pub(crate) fn has_focused_page_input(&self, window: &Window, cx: &App) -> bool {
        self.fields
            .in_view
            .values()
            .any(|field| field.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(crate) fn handle_native_page_shortcut(
        &mut self,
        pressed: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_on_native_page(cx) {
            return false;
        }
        let has_focused_input = self.has_focused_page_input(window, cx);
        match native_page_shortcut_action(pressed, has_focused_input) {
            Some(NativePageShortcut::Reload) => self.reload_current_page(window, cx),
            Some(NativePageShortcut::FocusSearch) => self.focus_page_search(window, cx),
            Some(NativePageShortcut::Back) => self.go_back_in_page(window, cx),
            None => false,
        }
    }

    pub(crate) fn focus_page_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let find = self
            .fields
            .in_view
            .iter()
            .find(|(key, _)| key.starts_with("find-"))
            .map(|(_, field)| field.clone());
        let Some(field) = find else {
            return false;
        };
        field.update(cx, |state, cx| state.focus(window, cx));
        true
    }

    pub(crate) fn clear_page_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let find_fields: Vec<_> = self
            .fields
            .in_view
            .iter()
            .filter(|(key, _)| key.starts_with("find-"))
            .map(|(_, field)| field.clone())
            .collect();
        let mut handled = false;
        for field in find_fields {
            let (is_focused, is_non_empty) = {
                let state = field.read(cx);
                (
                    state.focus_handle(cx).is_focused(window),
                    !state.value().is_empty(),
                )
            };
            if is_non_empty {
                field.update(cx, |state, cx| state.set_value("", window, cx));
                handled = true;
            }
            if is_focused {
                self.focus_main(window, cx);
                handled = true;
            }
        }
        if handled {
            cx.notify();
        }
        handled
    }

    pub(crate) fn go_back_in_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.at {
            At::Extension(project, id, page) => {
                let now = self.in_projects.shown();
                let Some(left) = self.in_projects.left.get(&(project, id, page)) else {
                    return false;
                };
                let (looking, shown_at) = (left.looking.clone(), left.shown_at.clone());
                let shown = now.answer().cloned();
                let up = shown.as_ref().and_then(|its| its.around.up.clone());
                let view = shown.as_deref().and_then(seen);
                let has_step = project_has_step(
                    shown.as_deref(),
                    view,
                    shown_at.as_ref(),
                    &looking,
                    matches!(now, Shows::Before { .. }),
                    matches!(now, Shows::Not { .. }),
                );
                let history_back = history_back_state(
                    &self.in_projects.project_history,
                    page,
                    Some(&looking),
                    has_step,
                );
                if history_back.pops_history {
                    return self.pop_project_history(window, cx);
                }
                if has_step {
                    let clicked = self.view_now();
                    self.look_at(up.unwrap_or_default(), &clicked, window, cx);
                    return true;
                }
                false
            }
            At::PageOfAccount(_, page) => {
                let looking = self.fields.its_view.looking_at().cloned();
                let up = self.fields.its_view.current_up();
                let history_back = history_back_state(
                    &self.fields.account_nav.history,
                    page,
                    looking.as_ref(),
                    up.is_some(),
                );
                if history_back.pops_history {
                    return self.pop_account_history(window, cx);
                }
                if let Some(up) = up {
                    let clicked = self.view_now();
                    return self.look_at(up, &clicked, window, cx);
                }
                false
            }
            _ => false,
        }
    }

    fn back_to(&self, up: Value, cx: &mut Context<Self>) -> Stateful<Div> {
        let clicked = self.view_now();
        let go = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.look_at(up.clone(), &clicked, window, cx);
        };
        Self::render_back(go, cx)
    }

    fn back_in_html(&self, up: Option<Value>, cx: &mut Context<Self>) -> Stateful<Div> {
        let go = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.go_back_in_html(up.as_ref(), window, cx);
        };
        Self::render_back(go, cx)
    }

    fn render_back(
        go: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let quiet = look(cx).quiet;
        ui::button("page-back", "Back", ui::Weight::Quiet, cx)
            .flex_row_reverse()
            .justify_end()
            .hangs_left()
            .text_color(quiet)
            .child(ui::icon("arrow-left").text_color(quiet))
            .on_click(cx.listener(move |shell, _, window, cx| {
                go(shell, window, cx);
            }))
    }

    fn page_status(
        &self,
        is_slow_loading: bool,
        is_dimmed: bool,
        why_old: Option<String>,
        cx: &App,
    ) -> Option<AnyElement> {
        if is_slow_loading {
            Some(render_loading_badge(cx).into_any_element())
        } else if !is_dimmed {
            why_old.map(|why| ui::why_old(why, &self.holes, cx).into_any_element())
        } else {
            None
        }
    }

    fn render_freshness_chrome(
        &self,
        updated_ms: Option<u64>,
        spinning: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let tip = if cfg!(target_os = "macos") {
            "Reload (⌘R)"
        } else {
            "Reload (Ctrl+R)"
        };
        let icon: AnyElement = if spinning {
            ui::turning(ui::icon("rotate-cw").size(px(14.)), look.quiet)
        } else {
            ui::icon("rotate-cw")
                .size(px(14.))
                .text_color(look.quiet)
                .into_any_element()
        };
        let reload = div()
            .id("page-reload")
            .role(Role::Button)
            .named("Reload")
            .aria_label("Reload")
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(ui::corner::CONTROL)
            .cursor_pointer()
            .hover(|style| style.bg(look.hover))
            .active(|style| style.opacity(ui::PRESSED))
            .ring(look.focus)
            .tooltip(ui::tip(tip, &self.holes))
            .child(icon)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.reload_current_page(window, cx);
            }));
        let updated = updated_ms.map(|ms| updated_label(ms, now_ms()));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .when_some(updated, |row, label| {
                row.child(
                    div()
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(ui::text::NOTE)
                        .text_color(look.faint)
                        .child("·"),
                )
            })
            .child(reload)
    }

    fn page_nav_bar(
        &self,
        nav: PageNav<'_>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let PageNav {
            back,
            trail,
            from_label,
            whose,
            status,
            freshness,
            max_width,
            padded,
        } = nav;
        if !has_nav_bar_content(
            back.is_some(),
            trail,
            whose.is_some(),
            status.is_some() || freshness.is_some(),
        ) {
            return None;
        }
        let look = look(cx);
        let clicked = self.view_now();
        let has_crumb = back.is_some() || !trail.is_empty();
        let letters: Vec<_> = trail
            .iter()
            .map(|step| step.label.chars().count())
            .collect();
        let widths = self.widths(window);
        let sidebar = if self.is_sidebar_hidden(window) || widths.is_narrow() {
            0.
        } else {
            widths.sidebar()
        };
        let available =
            (f32::from(window.viewport_size().width) - sidebar - PAGE_SIDES * 2.).max(0.);
        let content_max = (f32::from(max_width) - PAGE_SIDES * 2.).max(0.);
        let reserved = if back.is_some() { 96. } else { 0. }
            + if whose.is_some() { 112. } else { 0. }
            + if status.is_some() { 96. } else { 0. }
            + if freshness.is_some() { 160. } else { 0. };
        let room = available.min(content_max) - reserved;
        let first = first_that_fits(&letters, room.max(0.));
        let more = first
            .checked_sub(1)
            .and_then(|at| trail.get(at))
            .map(|step| ("…".to_owned(), step));
        let shown: Vec<_> = more
            .into_iter()
            .chain(trail[first..].iter().map(|step| (step.label.clone(), step)))
            .collect();
        let last = shown.len().saturating_sub(1);
        let steps: Vec<_> = shown
            .into_iter()
            .enumerate()
            .map(|(at, (label, step))| {
                let is_last = at == last;
                let slash = (at > 0).then(|| mono("/").px(px(3.)).text_color(look.faint));
                let name = mono(label).truncate();
                let open = step.open.clone().filter(|_| !is_last);
                let its = match open {
                    None => name.text_color(look.text).into_any_element(),
                    Some(open) => {
                        let clicked = clicked.clone();
                        name.id(("page-step", at))
                            .role(Role::Button)
                            .named(step.label.clone())
                            .relative()
                            .tab_index(0)
                            .rounded(ui::corner::SMALL)
                            .cursor_pointer()
                            .text_color(look.quiet)
                            .hover(|style| style.text_color(look.text))
                            .ring(look.focus)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.look_at(open.clone(), &clicked, window, cx);
                            }))
                            .into_any_element()
                    }
                };
                div()
                    .flex()
                    .items_center()
                    .map(|el| match is_last {
                        true => el.min_w_0(),
                        false => el.flex_none(),
                    })
                    .children(slash)
                    .child(its)
            })
            .collect();
        let trail_row = (!steps.is_empty()).then(|| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .children(steps)
        });
        let from_row = (trail_row.is_none())
            .then_some(from_label)
            .flatten()
            .map(|label| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .child(format!("From {label}"))
            });
        let divider = (back.is_some() && (trail_row.is_some() || from_row.is_some()))
            .then(|| div().w(px(1.)).h(px(14.)).bg(look.line).flex_none());
        let (leading_whose, trailing_whose) = match has_crumb {
            true => (None, whose),
            false => (whose, None),
        };
        let left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .children(back)
            .children(divider)
            .children(trail_row)
            .children(from_row)
            .children(leading_whose);
        let right =
            (trailing_whose.is_some() || status.is_some() || freshness.is_some()).then(|| {
                div()
                    .flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .children(trailing_whose.map(|el| div().min_w_0().overflow_hidden().child(el)))
                    .children(status.map(|el| div().min_w_0().overflow_hidden().child(el)))
                    .children(freshness)
            });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .when(padded, |bar| bar.px(px(PAGE_SIDES)).pt(px(8.)).pb(px(6.)))
                .child(left)
                .children(right),
        )
    }

    fn render_picks_bar(
        &self,
        view: Option<&View>,
        at: At,
        max_width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picks = view.map(View::on_top).unwrap_or_default().iter();
        let picks: Vec<_> = picks.filter_map(SelectControl::of).enumerate().collect();
        if picks.is_empty() {
            return None;
        }
        let widths = self.widths(window);
        let sidebar = if self.is_sidebar_hidden(window) || widths.is_narrow() {
            0.
        } else {
            widths.sidebar()
        };
        let available = (f32::from(window.viewport_size().width) - sidebar - PAGE_SIDES * 2.)
            .max(0.)
            .min((f32::from(max_width) - PAGE_SIDES * 2.).max(0.));
        let mut dropdowns = Vec::new();
        let mut segmented = Vec::new();
        for (number, pick) in picks {
            let key = format!("{at:?}.top.{number}");
            if is_segmented_pick(&pick) && estimated_segmented_width(&pick) <= available {
                segmented.push(self.render_segmented_pick(pick, key, cx));
            } else {
                dropdowns.push(self.render_select(pick, key, cx).max_w(WIDEST_PICK));
            }
        }
        if !dropdowns.is_empty() && !segmented.is_empty() {
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(dropdowns),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(segmented),
                    ),
            )
        } else {
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(dropdowns)
                    .children(segmented),
            )
        }
    }

    fn render_detail_head(
        &mut self,
        head: DetailHead,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let left = div()
            .flex_1()
            .min_w(px(220.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(ui::heading(head.title))
            .children(
                head.subtitle
                    .map(|text| ui::quiet(text, cx).line_height(relative(1.4))),
            );
        let actions = head.buttons.map(|buttons| {
            div().flex_none().pt(px(2.)).child(self.render_view(
                &View::Buttons { buttons },
                format!("{key}.head-actions"),
                window,
                cx,
            ))
        });
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_x(px(16.))
            .gap_y(px(10.))
            .pb(px(14.))
            .border_b_1()
            .border_color(look.line)
            .child(left)
            .children(actions)
    }

    fn sync_freshness_tick(&mut self, active: bool, cx: &mut Context<Self>) {
        if !active {
            self.in_projects.freshness_tick = None;
            return;
        }
        if self.in_projects.freshness_tick.is_some() {
            return;
        }
        self.in_projects.freshness_tick = Some(cx.spawn(async move |shell, cx| {
            loop {
                cx.background_executor().timer(FRESHNESS_TICK).await;
                let keep = shell
                    .update(cx, |shell, cx| {
                        let on_page = matches!(shell.at, At::Extension(..) | At::PageOfAccount(..));
                        if on_page {
                            cx.notify();
                        } else {
                            shell.in_projects.freshness_tick = None;
                        }
                        on_page
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn render_native_extension_page(
        &mut self,
        page: NativePage<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let widest = page
            .view
            .or(page.picks_view)
            .filter(|view| uses_wide_layout(view))
            .map_or(WIDEST_TEXT, |_| WIDEST_DATA);
        let is_cold_open = page.view.is_none() && page.says.is_none() && page.row.is_none();
        self.sync_freshness_tick(!is_cold_open && page.updated_ms.is_some(), cx);
        let spinning = page.is_reloading || page.is_slow_loading;
        let show_loading_badge = page.is_slow_loading && !page.is_reloading && is_cold_open;
        let mut status = self.page_status(show_loading_badge, page.dim_body, page.why_old, cx);
        let mut freshness =
            (!is_cold_open).then(|| self.render_freshness_chrome(page.updated_ms, spinning, cx));
        let filter_bar =
            self.render_picks_bar(page.picks_view.or(page.view), self.at, widest, window, cx);
        let is_detail = page.back.is_some() || !page.trail.is_empty();
        let (pinned_nav, floating_status, header, rendered_view) = if is_detail {
            let whose = matches!(self.at, At::Extension(..))
                .then(|| self.render_whose_page(self.at, cx))
                .flatten();
            let nav = self.page_nav_bar(
                PageNav {
                    back: page.back,
                    trail: page.trail,
                    from_label: page.from_label,
                    whose,
                    status: status.take(),
                    freshness: freshness.take(),
                    max_width: widest,
                    padded: false,
                },
                window,
                cx,
            );
            let pinned_nav = nav.map(|nav| {
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .justify_center()
                    .pt(px(12.))
                    .pb(px(8.))
                    .child(div().w_full().max_w(widest).px(px(PAGE_SIDES)).child(nav))
            });
            let (detail_head, rest_view) = match page.view {
                Some(view) => {
                    let (head, rest) = take_detail_head(view.below_the_top());
                    let head_el = head.map(|head| {
                        self.render_detail_head(head, &page.key, window, cx)
                            .when(page.dim_body, |el| el.opacity(ui::OLD))
                    });
                    let rest_el = (!is_empty_view(&rest))
                        .then(|| self.render_view(&rest, page.key.clone(), window, cx));
                    (head_el, rest_el)
                }
                None => (None, None),
            };
            let header = (detail_head.is_some() || filter_bar.is_some()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(detail_head)
                    .children(filter_bar)
            });
            (pinned_nav, None, header, rest_view)
        } else {
            let show_floating =
                should_float_overview_status(page.scroll.offset().y, status.is_some());
            let floating_status = show_floating.then(|| {
                let look = look(cx);
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(PAGE_SIDES))
                    .max_w(px(320.))
                    .bg(look.panel)
                    .border_1()
                    .border_color(look.line)
                    .rounded_full()
                    .px(px(10.))
                    .py(px(4.))
                    .children(status.take())
            });
            let title = self.name_of_page(cx).unwrap_or_default();
            let whose = self.render_whose_page(self.at, cx);
            let title_left = div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(10.))
                .when(!title.is_empty(), |row| {
                    row.child(ui::heading(title).min_w_0().truncate())
                })
                .children(whose);
            let title_right = (status.is_some() || freshness.is_some()).then(|| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .children(status.take())
                    .children(freshness.take())
            });
            let title_row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .min_h(px(32.))
                .child(title_left)
                .children(title_right);
            let header = Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(title_row)
                    .children(filter_bar),
            );
            let rendered_view = page.view.and_then(|view| {
                let below = view.below_the_top();
                (!is_empty_view(&below))
                    .then(|| self.render_view(&below, page.key.clone(), window, cx))
            });
            (None, floating_status, header, rendered_view)
        };
        let cold_loading = (page.view.is_none()
            && page.says.is_none()
            && page.row.is_none()
            && page.show_cold_loading)
            .then(|| {
                div()
                    .w_full()
                    .pt(px(48.))
                    .flex()
                    .justify_center()
                    .child(ui::busy("Loading", cx))
            });
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(page.dim_body, |body| body.opacity(ui::OLD))
            .children(page.says.map(|says| ui::quiet(says, cx)))
            .children(rendered_view)
            .children(page.row.map(|row| group([row])))
            .children(cold_loading);
        let top_pad = if pinned_nav.is_some() {
            px(12.)
        } else {
            px(24.)
        };
        let column = div().w_full().flex().flex_col().items_center().child(
            div()
                .flex_none()
                .w_full()
                .max_w(widest)
                .px(px(PAGE_SIDES))
                .pt(top_pad)
                .pb(px(40.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .children(header)
                .child(body),
        );
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .children(pinned_nav)
            .child(
                ui::vertical_scroll(SharedString::from(page.scroll_id), &page.scroll, column)
                    .flex_1()
                    .w_full(),
            )
            .children(floating_status)
            .into_any_element()
    }

    pub fn render_page_of_account(
        &mut self,
        id: ExtensionId,
        page: Option<PageId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Rendered {
            view,
            picks_view,
            row,
            says,
            up,
            trail,
            updated_ms,
        }) = self.drawn_page(id, page, cx)
        else {
            return div().into_any_element();
        };
        let is_reloading = self.fields.its_view.is_reloading();
        let is_slow_loading = self.fields.its_view.is_slow_to_open();
        let dim_body = self.fields.its_view.is_slow();
        let why_old = self.why_page_is_old();
        let shown = self.fields.its_view.shown().map(|(looked, _)| looked);
        let looking = self.fields.its_view.looking_at();
        let history_back = history_back_state(
            &self.fields.account_nav.history,
            page,
            looking,
            up.is_some(),
        );
        let at_landing = history_back.at_landing;
        let pops_history = history_back.pops_history;
        let from_label = history_back.from_label;
        if Self::is_html_page(shown.as_ref()) {
            let page_up = shown.as_ref().and_then(|its| its.around.up.clone());
            let html_step = self.html_back(page_up.as_ref(), cx).map(|to| to.is_some());
            let back_kind = resolve_page_back(html_step, up.is_some(), at_landing, pops_history);
            let back = match back_kind {
                PageBackKind::Html => Some(self.back_in_html(page_up, cx)),
                PageBackKind::History => Some(Self::render_back(
                    |shell, window, cx| {
                        shell.pop_account_history(window, cx);
                    },
                    cx,
                )),
                PageBackKind::Up => up.map(|up| self.back_to(up, cx)),
                PageBackKind::None => None,
            };
            let status = self.page_status(is_slow_loading, dim_body, why_old, cx);
            let nav = self.page_nav_bar(
                PageNav {
                    back,
                    trail: &trail,
                    from_label: (back_kind == PageBackKind::History)
                        .then_some(from_label)
                        .flatten(),
                    whose: None,
                    status,
                    freshness: None,
                    max_width: WIDEST_DATA,
                    padded: true,
                },
                window,
                cx,
            );
            let row = row.map(|row| div().px(px(PAGE_SIDES)).pb(px(16.)).child(group([row])));
            let above = (nav.is_some() || row.is_some())
                .then(|| div().flex().flex_col().children(nav).children(row));
            self.sync_freshness_tick(false, cx);
            return fills_a_page(above, self.render_html_page(cx));
        }
        let back = if pops_history {
            Some(Self::render_back(
                |shell, window, cx| {
                    shell.pop_account_history(window, cx);
                },
                cx,
            ))
        } else {
            up.map(|up| self.back_to(up, cx))
        };
        let key = match page {
            None => id.to_string(),
            Some(page) => format!("{id}-{page}"),
        };
        let scroll = self.fields.scroll.clone();
        self.render_native_extension_page(
            NativePage {
                scroll_id: format!("page-{key}"),
                key,
                view: view.as_ref(),
                picks_view: picks_view.as_ref(),
                back,
                trail: &trail,
                from_label,
                updated_ms,
                is_reloading,
                is_slow_loading,
                dim_body,
                show_cold_loading: true,
                why_old,
                says,
                row,
                scroll,
            },
            window,
            cx,
        )
    }
}

struct PageNav<'a> {
    back: Option<Stateful<Div>>,
    trail: &'a [Step],
    from_label: Option<String>,
    whose: Option<Div>,
    status: Option<AnyElement>,
    freshness: Option<Div>,
    max_width: Pixels,
    padded: bool,
}

struct NativePage<'a> {
    scroll_id: String,
    key: String,
    view: Option<&'a View>,
    picks_view: Option<&'a View>,
    back: Option<Stateful<Div>>,
    trail: &'a [Step],
    from_label: Option<String>,
    updated_ms: Option<u64>,
    is_reloading: bool,
    is_slow_loading: bool,
    dim_body: bool,
    show_cold_loading: bool,
    why_old: Option<String>,
    says: Option<String>,
    row: Option<Stateful<Div>>,
    scroll: ScrollHandle,
}

#[derive(Debug, PartialEq)]
struct DetailHead {
    title: String,
    subtitle: Option<String>,
    buttons: Option<Vec<Button>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryBack {
    at_landing: bool,
    pops_history: bool,
    from_label: Option<String>,
}

fn history_back_state(
    history: &PageHistory<f32>,
    page: Option<PageId>,
    looking: Option<&Value>,
    has_step: bool,
) -> HistoryBack {
    let at_landing = history.matches_landing(page, looking);
    let pops_history = at_landing || (!has_step && !history.is_empty());
    let from_label = pops_history
        .then(|| history.last().and_then(|entry| entry.label.clone()))
        .flatten();
    HistoryBack {
        at_landing,
        pops_history,
        from_label,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageBackKind {
    Html,
    History,
    Up,
    None,
}

fn resolve_page_back(
    html_step: Option<bool>,
    has_up: bool,
    at_cross_page_landing: bool,
    pops_history: bool,
) -> PageBackKind {
    if at_cross_page_landing {
        return PageBackKind::History;
    }
    match html_step {
        Some(true) => PageBackKind::Html,
        _ if pops_history => PageBackKind::History,
        Some(false) => PageBackKind::None,
        None if has_up => PageBackKind::Up,
        None => PageBackKind::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativePageShortcut {
    Reload,
    FocusSearch,
    Back,
}

fn native_page_shortcut_action(
    pressed: &Keystroke,
    has_focused_input: bool,
) -> Option<NativePageShortcut> {
    if has_focused_input {
        return None;
    }
    let reload_mod = if cfg!(target_os = "macos") {
        pressed.modifiers.platform && !pressed.modifiers.control
    } else {
        pressed.modifiers.control && !pressed.modifiers.platform
    };
    if reload_mod
        && !pressed.modifiers.alt
        && !pressed.modifiers.shift
        && pressed.key.eq_ignore_ascii_case("r")
    {
        return Some(NativePageShortcut::Reload);
    }
    if !pressed.modifiers.control
        && !pressed.modifiers.platform
        && !pressed.modifiers.alt
        && pressed.key == "/"
    {
        return Some(NativePageShortcut::FocusSearch);
    }
    if pressed.modifiers.alt
        && !pressed.modifiers.control
        && !pressed.modifiers.platform
        && !pressed.modifiers.shift
        && pressed.key == "left"
    {
        return Some(NativePageShortcut::Back);
    }
    None
}

fn has_nav_bar_content(has_back: bool, trail: &[Step], has_whose: bool, has_status: bool) -> bool {
    has_back || !trail.is_empty() || has_whose || has_status
}

fn should_float_overview_status(scroll_y: Pixels, has_status: bool) -> bool {
    has_status && scroll_y < SCROLLED_STATUS_THRESHOLD
}

fn project_has_step(
    shown: Option<&Looked>,
    view: Option<&View>,
    shown_at: Option<&Value>,
    looking: &Value,
    is_before: bool,
    is_failed: bool,
) -> bool {
    let Some(shown) = shown else {
        return is_failed && !looking.is_null();
    };
    if shown.around.up.is_some() {
        return true;
    }
    let displayed_at = if is_before {
        shown_at.unwrap_or(&Value::Null)
    } else {
        looking
    };
    if displayed_at.is_null() {
        return false;
    }
    !view.is_some_and(|view| view.is_chosen_on_top(displayed_at))
}

fn render_loading_badge(cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(ui::spinner(&look(cx)))
        .child(ui::quiet("Loading", cx).text_size(ui::text::NOTE))
}

fn uses_wide_layout(view: &View) -> bool {
    match view {
        View::Stats { .. } | View::Chart { .. } | View::Table { .. } | View::Shares { .. } => true,
        View::Rows { rows, total_ms, .. } => total_ms.is_some() || uses_card_rows(rows),
        View::Column { children } => children.iter().any(uses_wide_layout),
        _ => false,
    }
}

fn take_detail_head(view: View) -> (Option<DetailHead>, View) {
    let View::Column { children } = view else {
        return (None, view);
    };
    if matches!(
        children.as_slice(),
        [View::Heading { .. }, View::Rows { find: Some(_), .. }, ..]
    ) {
        return (None, View::Column { children });
    }
    let mut iter = children.into_iter().peekable();
    let Some(View::Heading { text: title }) =
        iter.next_if(|child| matches!(child, View::Heading { .. }))
    else {
        return (
            None,
            View::Column {
                children: iter.collect(),
            },
        );
    };
    let subtitle = match iter.next_if(|child| matches!(child, View::Quiet { .. })) {
        Some(View::Quiet { text }) => Some(text),
        _ => None,
    };
    let buttons = match iter.next_if(|child| matches!(child, View::Buttons { .. })) {
        Some(View::Buttons { buttons }) => Some(buttons),
        _ => None,
    };
    let head = DetailHead {
        title,
        subtitle,
        buttons,
    };
    let rest = View::Column {
        children: iter.collect(),
    };
    (Some(head), rest)
}

fn is_empty_view(view: &View) -> bool {
    matches!(view, View::Column { children } if children.is_empty())
}

fn fills_a_page(above: Option<Div>, body: impl IntoElement) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .children(above)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::{Row, Stat, Tone};
    use std::prelude::v1::test;

    #[test]
    fn adaptive_width_detects_structured_data_views() {
        assert!(!uses_wide_layout(&View::Markdown {
            text: "Hello".into(),
        }));
        assert!(!uses_wide_layout(&View::rows(vec![Row {
            title: "Plain".into(),
            detail: "Note".into(),
            ..Row::default()
        }])));
        assert!(uses_wide_layout(&View::Column {
            children: vec![View::Stats {
                stats: vec![Stat {
                    label: "Errors".into(),
                    value: "12".into(),
                    detail: String::new(),
                    tone: None,
                }],
            }],
        }));
        assert!(uses_wide_layout(&View::rows(vec![Row {
            title: "Actionable".into(),
            buttons: vec![Button::link("Open", "https://example.com")],
            ..Row::default()
        }])));
        assert!(uses_wide_layout(&View::rows(vec![Row {
            title: "Toned".into(),
            tone: Some(Tone::Warn),
            ..Row::default()
        }])));
    }

    #[test]
    fn detail_head_extracts_leading_heading_subtitle_and_buttons() {
        let stats = View::Stats {
            stats: vec![Stat {
                label: "Status".into(),
                value: "Active".into(),
                detail: String::new(),
                tone: Some(Tone::Good),
            }],
        };
        let btn = Button::link("Open", "https://example.com");
        let full = View::Column {
            children: vec![
                View::Heading {
                    text: "POST /checkout".into(),
                },
                View::Quiet {
                    text: "http.server".into(),
                },
                View::Buttons {
                    buttons: vec![btn.clone()],
                },
                stats.clone(),
            ],
        };
        let (head, rest) = take_detail_head(full);
        assert_eq!(
            head,
            Some(DetailHead {
                title: "POST /checkout".into(),
                subtitle: Some("http.server".into()),
                buttons: Some(vec![btn.clone()]),
            })
        );
        assert_eq!(
            rest,
            View::Column {
                children: vec![stats.clone()],
            }
        );

        let no_subtitle = View::Column {
            children: vec![
                View::Heading {
                    text: "Issue".into(),
                },
                View::Buttons {
                    buttons: vec![btn.clone()],
                },
            ],
        };
        let (head, rest) = take_detail_head(no_subtitle);
        assert_eq!(
            head,
            Some(DetailHead {
                title: "Issue".into(),
                subtitle: None,
                buttons: Some(vec![btn]),
            })
        );
        assert!(is_empty_view(&rest));

        let non_heading = View::Column {
            children: vec![stats.clone()],
        };
        let (head, rest) = take_detail_head(non_heading.clone());
        assert_eq!(head, None);
        assert_eq!(rest, non_heading);

        let heading_with_search_rows = View::Column {
            children: vec![
                View::Heading {
                    text: "Findings".into(),
                },
                View::Rows {
                    rows: vec![],
                    find: Some("Filter findings".into()),
                    total_ms: None,
                },
            ],
        };
        let (head, rest) = take_detail_head(heading_with_search_rows.clone());
        assert_eq!(head, None);
        assert_eq!(rest, heading_with_search_rows);
    }

    #[test]
    fn nav_bar_stays_visible_for_html_overview_switcher_and_status() {
        let step = Step {
            label: "Root".into(),
            open: None,
        };
        assert!(!has_nav_bar_content(false, &[], false, false));
        assert!(has_nav_bar_content(false, &[], true, false));
        assert!(has_nav_bar_content(false, &[], false, true));
        assert!(has_nav_bar_content(true, &[], false, false));
        assert!(has_nav_bar_content(false, &[step], false, false));
    }

    #[test]
    fn overview_status_floats_only_when_scrolled_with_status() {
        assert!(!should_float_overview_status(px(0.), true));
        assert!(!should_float_overview_status(px(-16.), true));
        assert!(should_float_overview_status(px(-17.), true));
        assert!(should_float_overview_status(px(-200.), true));
        assert!(!should_float_overview_status(px(-200.), false));
    }

    #[test]
    fn project_step_derives_from_displayed_view_and_cold_open_state() {
        use meh_proto::ui::{Around, Choice};
        use serde_json::json;

        let pick_24h = View::Column {
            children: vec![View::Pick {
                label: "Range".into(),
                choices: vec![
                    Choice {
                        label: "Last 24h".into(),
                        value: json!({"range": "24h"}),
                    },
                    Choice {
                        label: "Last 7d".into(),
                        value: json!({"range": "7d"}),
                    },
                ],
                chosen: Some(json!({"range": "24h"})),
                does: None,
                none: None,
                create: None,
                detail: None,
            }],
        };
        let looked = |view: View, up: Option<Value>| Looked {
            is: Saw::View(Box::new(view)),
            around: Around {
                up,
                ..Around::default()
            },
            from: "a".into(),
            as_of: String::new(),
            page: None,
        };

        assert!(
            !project_has_step(None, None, None, &json!({"id": "remembered"}), false, false),
            "cold open with remembered location stays overview"
        );
        assert!(
            project_has_step(
                None,
                None,
                None,
                &json!({"id": "offline-detail"}),
                false,
                true
            ),
            "uncached non-null failure preserves Back recovery"
        );
        assert!(
            !project_has_step(None, None, None, &Value::Null, false, true),
            "null root failure stays overview"
        );

        let overview = looked(pick_24h.clone(), None);
        assert!(
            !project_has_step(
                Some(&overview),
                Some(&pick_24h),
                Some(&json!({"range": "24h"})),
                &json!({"range": "7d"}),
                true,
                false,
            ),
            "slow picker change from A to B keeps overview state"
        );
        assert!(
            !project_has_step(
                Some(&overview),
                Some(&pick_24h),
                Some(&Value::Null),
                &json!({"range": "7d"}),
                true,
                false,
            ),
            "slow picker change from initial null keeps overview state"
        );

        let plain = View::Text {
            text: "Detail".into(),
        };
        let detail_without_under = looked(plain.clone(), None);
        assert!(project_has_step(
            Some(&detail_without_under),
            Some(&plain),
            Some(&json!({"id": "CALC-4"})),
            &json!({"id": "CALC-4"}),
            false,
            false,
        ));
        assert!(project_has_step(
            Some(&detail_without_under),
            Some(&plain),
            Some(&json!({"id": "CALC-4"})),
            &Value::Null,
            true,
            false,
        ));

        let detail_with_under = looked(plain.clone(), Some(Value::Null));
        assert!(project_has_step(
            Some(&detail_with_under),
            Some(&plain),
            Some(&Value::Null),
            &Value::Null,
            false,
            false,
        ));
    }

    #[test]
    fn project_picker_tracking_matches_inline_spinner_and_clears_on_settle() {
        use meh_client::query::Fresh;
        use meh_proto::ui::Around;
        use serde_json::json;
        use std::sync::Arc;

        let project = ProjectId::made_at(1);
        let ext: ExtensionId = "ui-kit".parse().unwrap();
        let page_key = (project, ext, None);
        let mut state = InProjects::default();
        state.left.insert(
            page_key,
            Left {
                looking: json!({"range": "7d"}),
                shown_at: Some(json!({"range": "24h"})),
                last_good: None,
                last_good_use: 0,
                pending_scroll: None,
                scroll: ScrollHandle::new(),
            },
        );
        state.picked = Some(PickedProject {
            key: "top.0".into(),
            value: Some(json!({"range": "7d"})),
        });
        assert!(state.waits());
        assert_eq!(
            state.picked_in("top.0").flatten(),
            Some(&json!({"range": "7d"}))
        );
        assert_eq!(state.picked_in("top.1"), None);

        let answer = Arc::new(Looked {
            is: Saw::View(Box::new(View::Text { text: "ok".into() })),
            around: Around::default(),
            from: "a".into(),
            as_of: String::new(),
            page: None,
        });
        let slow_before = Shows::Before {
            answer: answer.clone(),
            is_slow: true,
        };
        assert!(!state.is_slow_to_open(&slow_before));
        state.note_now(page_key, Some("a"), &slow_before);
        assert!(state.waits());
        assert_eq!(
            state.left[&page_key].shown_at,
            Some(json!({"range": "24h"}))
        );

        let settled = Shows::Here {
            answer: answer.clone(),
            is: Fresh::Now,
        };
        state.note_now(page_key, Some("a"), &settled);
        assert!(!state.waits());
        assert_eq!(state.picked_in("top.0"), None);
        assert_eq!(state.left[&page_key].shown_at, Some(json!({"range": "7d"})));
        assert!(state.left[&page_key].last_good.is_some());
        assert!(state.is_slow_to_open(&Shows::Before {
            answer,
            is_slow: true,
        }));

        state.picked = Some(PickedProject {
            key: "top.0".into(),
            value: Some(json!({"range": "30d"})),
        });
        state.note_now(
            page_key,
            Some("a"),
            &Shows::Not {
                why: "Gateway timeout".into(),
            },
        );
        assert_eq!(
            state.picked_in("top.0"),
            None,
            "failure clears optimistic segment highlight"
        );
        assert!(
            state.left[&page_key].last_good.is_some(),
            "failure keeps last_good so filter bar stays visible"
        );

        state.sync_identity(page_key, "b");
        assert!(
            state.left[&page_key].last_good.is_none(),
            "extension identity change must clear cached last_good"
        );
    }

    #[test]
    fn last_good_cache_is_bounded_by_recent_use() {
        use meh_client::query::Fresh;
        use meh_proto::ui::Around;
        use std::sync::Arc;

        let ext: ExtensionId = "ui-kit".parse().unwrap();
        let mut state = InProjects::default();
        let answer = Arc::new(Looked {
            is: Saw::View(Box::new(View::Text { text: "ok".into() })),
            around: Around::default(),
            from: "a".into(),
            as_of: String::new(),
            page: None,
        });
        let mut keys = Vec::new();
        for i in 1..=(MAX_CACHED_LAST_GOOD + 4) {
            let key = (ProjectId::made_at(i as u64), ext, None);
            keys.push(key);
            state.left.insert(key, Left::default());
            state.note_now(
                key,
                Some("a"),
                &Shows::Here {
                    answer: answer.clone(),
                    is: Fresh::Now,
                },
            );
        }
        let retained = state
            .left
            .values()
            .filter(|left| left.last_good.is_some())
            .count();
        assert_eq!(retained, MAX_CACHED_LAST_GOOD);
        assert!(state.left[&keys[0]].last_good.is_none());
        assert!(state.left[keys.last().unwrap()].last_good.is_some());
    }

    #[test]
    fn html_destinations_keep_cross_page_back_when_html_has_no_internal_step() {
        assert_eq!(
            resolve_page_back(Some(true), false, false, true),
            PageBackKind::Html
        );
        assert_eq!(
            resolve_page_back(Some(true), false, true, true),
            PageBackKind::History
        );
        assert_eq!(
            resolve_page_back(Some(false), false, false, true),
            PageBackKind::History
        );
        assert_eq!(
            resolve_page_back(Some(false), false, false, false),
            PageBackKind::None
        );
        assert_eq!(
            resolve_page_back(None, false, false, true),
            PageBackKind::History
        );
        assert_eq!(
            resolve_page_back(None, true, false, false),
            PageBackKind::Up
        );
    }

    #[test]
    fn native_page_shortcuts_do_not_intercept_focused_text_inputs() {
        let reload_key = if cfg!(target_os = "macos") {
            "cmd-r"
        } else {
            "ctrl-r"
        };
        let reload = Keystroke::parse(reload_key).unwrap();
        let slash = Keystroke::parse("/").unwrap();
        let back = Keystroke::parse("alt-left").unwrap();

        assert_eq!(
            native_page_shortcut_action(&reload, false),
            Some(NativePageShortcut::Reload)
        );
        assert_eq!(
            native_page_shortcut_action(&slash, false),
            Some(NativePageShortcut::FocusSearch)
        );
        assert_eq!(
            native_page_shortcut_action(&back, false),
            Some(NativePageShortcut::Back)
        );

        assert_eq!(native_page_shortcut_action(&reload, true), None);
        assert_eq!(native_page_shortcut_action(&slash, true), None);
        assert_eq!(native_page_shortcut_action(&back, true), None);
    }

    #[test]
    fn waterfall_rows_use_wide_layout_and_segmented_width_estimates_fit() {
        use meh_proto::ui::{Choice, RowTiming};
        use serde_json::json;

        let waterfall = View::Rows {
            rows: vec![Row {
                title: "POST /checkout".into(),
                timing: Some(RowTiming {
                    start_ms: 0.0,
                    duration_ms: 1200.0,
                }),
                ..Row::default()
            }],
            find: None,
            total_ms: Some(1200.0),
        };
        assert!(uses_wide_layout(&waterfall));

        let pick = SelectControl {
            label: "Range".into(),
            choices: vec![
                Choice {
                    label: "Last 24h".into(),
                    value: json!("24h"),
                },
                Choice {
                    label: "Last 7d".into(),
                    value: json!("7d"),
                },
                Choice {
                    label: "Last 14d".into(),
                    value: json!("14d"),
                },
                Choice {
                    label: "Last 30d".into(),
                    value: json!("30d"),
                },
            ],
            chosen: Some(json!("7d")),
            does: None,
            none: None,
            create: None,
            detail: None,
        };
        let width = estimated_segmented_width(&pick);
        assert!(width > 200.0 && width < 500.0, "estimated width: {width}");
    }
}
