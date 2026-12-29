use super::{extension_pages::Rendered, html_page::why_not, view::uses_card_rows};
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
    query::{LiveQuery, Shows},
    views::{SelectControl, place},
};
use meh_link::api::views::{Inside, LookAtPage, Looked, PageOf, Saw};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ProjectId,
    ui::{Button, Step, View},
};
use serde_json::Value;
use std::collections::BTreeMap;

const PAGE_SIDES: f32 = 24.;
pub const WIDEST_TEXT: Pixels = px(748.);
pub const WIDEST_DATA: Pixels = px(960.);
const WIDEST_PICK: Pixels = px(200.);
const SCROLLED_STATUS_THRESHOLD: Pixels = px(-16.);

#[derive(Default)]
struct Left {
    looking: Value,
    shown_at: Option<Value>,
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
    look: Option<LiveQuery<LookAtPage>>,
    picked: Option<PickedProject>,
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

    fn note_now(&mut self, page: (ProjectId, ExtensionId, Option<PageId>), now: &Shows<Looked>) {
        match now {
            Shows::Here { .. } => {
                if let Some(left) = self.left.get_mut(&page) {
                    left.shown_at = Some(left.looking.clone());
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
            At::Thread(thread) => threads.get(&thread).map(|its| its.project),
            At::New(project) => project,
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
        self.in_projects.note_now((project, id, page), &now);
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
        let now = self.in_projects.now();
        self.in_projects.note_now((project, id, page), &now);
        let Some(left) = self.in_projects.left.get(&(project, id, page)) else {
            return div().into_any_element();
        };
        let (scroll, looking, shown_at) = (
            left.scroll.clone(),
            left.looking.clone(),
            left.shown_at.clone(),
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
        let back = match self.html_back(up.as_ref(), cx) {
            Some(to) => to.map(|_| self.back_in_html(up, cx)),
            None => has_step.then(|| self.back_to(up.unwrap_or_default(), cx)),
        };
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
                    whose,
                    status,
                    max_width: WIDEST_DATA,
                    padded: true,
                },
                window,
                cx,
            );
            return fills_a_page(header, self.render_html_page(cx));
        }
        self.render_native_extension_page(
            NativePage {
                scroll_id: format!("page-{project}-{id:?}-{page:?}"),
                key,
                view,
                picks_view: view,
                back,
                trail,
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

    fn page_nav_bar(
        &self,
        nav: PageNav<'_>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let PageNav {
            back,
            trail,
            whose,
            status,
            max_width,
            padded,
        } = nav;
        if !has_nav_bar_content(back.is_some(), trail, whose.is_some(), status.is_some()) {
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
            + if status.is_some() { 96. } else { 0. };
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
                            .rounded(px(4.))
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
        let divider = (back.is_some() && trail_row.is_some())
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
            .children(leading_whose);
        let right = (trailing_whose.is_some() || status.is_some()).then(|| {
            div()
                .flex()
                .flex_shrink(1.)
                .min_w_0()
                .max_w(relative(0.5))
                .items_center()
                .gap(px(12.))
                .children(trailing_whose.map(|el| div().min_w_0().overflow_hidden().child(el)))
                .children(status.map(|el| div().min_w_0().overflow_hidden().child(el)))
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

    fn render_picks_of(
        &self,
        view: Option<&View>,
        at: At,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let picks = view.map(View::on_top).unwrap_or_default().iter();
        let picks: Vec<_> = picks.filter_map(SelectControl::of).enumerate().collect();
        picks
            .into_iter()
            .map(|(number, pick)| {
                self.render_select(pick, format!("{at:?}.top.{number}"), cx)
                    .max_w(WIDEST_PICK)
            })
            .collect()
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
        let mut status = self.page_status(page.is_slow_loading, page.dim_body, page.why_old, cx);
        let picks = self.render_picks_of(page.picks_view.or(page.view), self.at, cx);
        let filter_bar = (!picks.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(picks)
        });
        let is_detail = page.back.is_some() || !page.trail.is_empty();
        let (pinned_nav, floating_status, header, rendered_view) = if is_detail {
            let whose = matches!(self.at, At::Extension(..))
                .then(|| self.render_whose_page(self.at, cx))
                .flatten();
            let nav = self.page_nav_bar(
                PageNav {
                    back: page.back,
                    trail: page.trail,
                    whose,
                    status: status.take(),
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
            let title_row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .min_h(px(32.))
                .child(title_left)
                .children(status.take());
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
        }) = self.drawn_page(id, page, cx)
        else {
            return div().into_any_element();
        };
        let is_slow_loading = self.fields.its_view.is_slow_to_open();
        let dim_body = self.fields.its_view.is_slow();
        let why_old = self.why_page_is_old();
        let shown = self.fields.its_view.shown().map(|(looked, _)| looked);
        if Self::is_html_page(shown.as_ref()) {
            let page_up = shown.as_ref().and_then(|its| its.around.up.clone());
            let back = match self.html_back(page_up.as_ref(), cx) {
                Some(to) => to.map(|_| self.back_in_html(page_up, cx)),
                None => up.map(|up| self.back_to(up, cx)),
            };
            let status = self.page_status(is_slow_loading, dim_body, why_old, cx);
            let nav = self.page_nav_bar(
                PageNav {
                    back,
                    trail: &trail,
                    whose: None,
                    status,
                    max_width: WIDEST_DATA,
                    padded: true,
                },
                window,
                cx,
            );
            let row = row.map(|row| div().px(px(PAGE_SIDES)).pb(px(16.)).child(group([row])));
            let above = (nav.is_some() || row.is_some())
                .then(|| div().flex().flex_col().children(nav).children(row));
            return fills_a_page(above, self.render_html_page(cx));
        }
        let back = up.map(|up| self.back_to(up, cx));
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
    whose: Option<Div>,
    status: Option<AnyElement>,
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
        .child(ui::quiet("Loading", cx).text_size(px(12.)))
}

fn uses_wide_layout(view: &View) -> bool {
    match view {
        View::Stats { .. } | View::Chart { .. } | View::Table { .. } | View::Shares { .. } => true,
        View::Rows { rows, .. } => uses_card_rows(rows),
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
        state.note_now(page_key, &slow_before);
        assert!(state.waits());
        assert_eq!(
            state.left[&page_key].shown_at,
            Some(json!({"range": "24h"}))
        );

        let settled = Shows::Here {
            answer: answer.clone(),
            is: Fresh::Now,
        };
        state.note_now(page_key, &settled);
        assert!(!state.waits());
        assert_eq!(state.picked_in("top.0"), None);
        assert_eq!(state.left[&page_key].shown_at, Some(json!({"range": "7d"})));
        assert!(state.is_slow_to_open(&Shows::Before {
            answer,
            is_slow: true,
        }));
    }
}
