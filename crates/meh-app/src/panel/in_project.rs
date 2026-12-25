use super::{html_page::why_not, its_view::Rendered, looks::seen};
use crate::{
    hub::Status,
    look::look,
    rows::group,
    shell::{At, Shell},
    ui::{self, Hangs as _, sentence},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    extensions::Pages,
    query::{LiveQuery, Shows},
    views::{Pick, place},
};
use meh_link::api::views::{Inside, LookAtPage, Looked, PageOf, Saw};
use meh_proto::{extension::ExtensionId, id::ProjectId, ui::View};
use serde_json::Value;
use std::collections::BTreeMap;

const AROUND: f32 = 20.;
pub const WIDEST_TEXT: Pixels = px(748.);
const WIDEST_PICK: Pixels = px(200.);

#[derive(Default)]
struct Left {
    looking: Value,
    scroll: ScrollHandle,
}

#[derive(Default)]
pub struct InProjects {
    left: BTreeMap<(ProjectId, ExtensionId), Left>,
    look: Option<LiveQuery<LookAtPage>>,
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
}

impl Shell {
    pub fn pages(&self, cx: &App) -> Pages {
        let index = &self.hub.read(cx).index;
        let threads = &index.threads;
        let here = match self.at {
            At::Thread(thread) => threads.get(&thread).map(|its| its.project),
            At::New(project) => project,
            At::Extension(project, _) | At::Project(project) => Some(project),
            _ => None,
        };
        Pages::of(index, here)
    }

    pub fn name_of_page(&self, cx: &App) -> Option<String> {
        let pages = self.pages(cx);
        match self.at {
            At::Extension(_, id) => pages.get(id).map(|page| page.name.clone()),
            At::PageOfAccount(id) => pages.of_account(id).map(|page| page.name.clone()),
            _ => None,
        }
    }

    pub(super) fn leaves_a_page_thats_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hub.read(cx).status == Status::Online {
            self.at = At::Nothing;
            self.new_thread(window, cx);
        }
    }

    pub fn page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(project, id) = self.at else {
            self.in_projects.look = None;
            return;
        };
        let hub = self.hub.read(cx);
        let is_there = hub.index.state.projects.contains_key(&project);
        let its = place(&hub.index, id.as_str(), Inside::Project).filter(|_| is_there);
        let Some(its) = its else {
            return self.leaves_a_page_thats_gone(window, cx);
        };
        let left = self.in_projects.left.entry((project, id)).or_default();
        let next = LookAtPage {
            extension: its.extension.clone(),
            of: PageOf::Project { project },
            at: Some(left.looking.clone()).filter(|at| !at.is_null()),
            page_hash: None,
        };
        let is_the_same =
            |look: &LookAtPage| (&look.extension, look.of) == (&next.extension, next.of);
        match &mut self.in_projects.look {
            Some(look) if *look.of() == next => {}
            Some(look) if is_the_same(look.of()) => look.turns_to(next),
            look => *look = Some(hub.board.shows(next)),
        }
        self.project_page_stays((project, id), window, cx);
    }

    fn project_page_stays(
        &mut self,
        page: (ProjectId, ExtensionId),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = why_not(&self.in_projects.shown());
        let left = self.in_projects.left.get(&page);
        let left = left.map(|its| its.looking.clone());
        let Some((why, at)) = why.zip(left) else {
            return;
        };
        if self.html_step_failed(&at, &sentence(&why), cx) {
            let before = self.html.at().cloned().unwrap_or_default();
            let history = self.html.history.take();
            self.look_in_page(before, window, cx);
            self.html.history = history;
        }
    }

    pub(super) fn look_in_page(
        &mut self,
        open: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let At::Extension(project, id) = self.at else {
            return;
        };
        self.fields.in_view.clear();
        self.html.history = None;
        let looking = Left {
            looking: open,
            scroll: ScrollHandle::new(),
        };
        self.in_projects.left.insert((project, id), looking);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(left) = self.in_projects.left.get(&(project, id)) else {
            return div().into_any_element();
        };
        let (scroll, is_deep) = (left.scroll.clone(), !left.looking.is_null());
        let now = self.in_projects.now();
        let shown = now.answer().cloned();
        let up = shown.as_ref().and_then(|its| its.around.up.clone());
        let back = match self.html_back(up.as_ref(), cx) {
            Some(to) => to.map(|_| self.back_in_html(up, cx)),
            None => is_deep.then(|| self.back_to(up.unwrap_or_default(), cx)),
        };
        let trouble = match shown.as_ref().map(|its| &its.is) {
            Some(Saw::Failed(why)) => Some(sentence(why)),
            Some(Saw::View(_)) => None,
            None => now.why_not().map(|why| sentence(&why)),
        };
        let view = shown.as_deref().and_then(seen);
        let key = format!("{project}:{id:?}");
        if trouble.is_none() && Self::is_html_page(shown.as_ref()) {
            return fills_a_page(back, self.render_html_page(cx));
        }
        let body = match (view, trouble) {
            (_, Some(trouble)) => ui::quiet(trouble, cx).into_any_element(),
            (Some(view), None) => {
                let widest = (!fills_the_page(view)).then_some(WIDEST_TEXT);
                let view = self.render_view(&view.below_the_top(), key, window, cx);
                let body = div().child(view);
                let body = match widest {
                    Some(widest) => body.max_w(widest),
                    None => body,
                };
                body.into_any_element()
            }
            (None, None) if matches!(now, Shows::NotYet { is_slow: true }) => {
                ui::busy("Loading", cx)
            }
            (None, None) => div().into_any_element(),
        };
        on_a_page(format!("page-{project}-{id:?}"), back, body, &scroll)
    }

    fn back_to(&self, up: Value, cx: &mut Context<Self>) -> Div {
        let clicked = self.view_now();
        let go = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.look_at(up.clone(), &clicked, window, cx);
        };
        Self::render_back(go, cx)
    }

    fn back_in_html(&self, up: Option<Value>, cx: &mut Context<Self>) -> Div {
        let go = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.go_back_in_html(up.as_ref(), window, cx);
        };
        Self::render_back(go, cx)
    }

    fn render_back(
        go: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let quiet = look(cx).quiet;
        let back = ui::button("page-back", "Back", ui::Weight::Quiet, cx)
            .flex_row_reverse()
            .justify_end()
            .hangs_left()
            .text_color(quiet)
            .child(ui::icon("arrow-left").text_color(quiet))
            .on_click(cx.listener(move |shell, _, window, cx| {
                go(shell, window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .px(px(AROUND))
            .pb(px(6.))
            .child(back)
    }

    pub fn render_picks_on_top(&self, at: At, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let now = self.in_projects.now();
        let view = match at {
            At::Extension(..) => now.answer().and_then(|its| seen(its)),
            At::PageOfAccount(_) => self.fields.its_view.view(),
            _ => None,
        };
        let picks = view.map(View::on_top).unwrap_or_default().iter();
        let picks: Vec<_> = picks.filter_map(Pick::of).enumerate().collect();
        let picks = picks.into_iter().map(|(number, pick)| {
            let select = self.render_select(pick, format!("{at:?}.top.{number}"), cx);
            select.occlude().max_w(WIDEST_PICK)
        });
        picks.collect()
    }

    pub fn render_page_of_account(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Rendered {
            view,
            row,
            says,
            up,
        }) = self.drawn_page(id, cx)
        else {
            return div().into_any_element();
        };
        let back = up.map(|up| self.back_to(up, cx));
        let shown = self.fields.its_view.shown().map(|(looked, _)| looked);
        if Self::is_html_page(shown.as_ref()) {
            let row = row.map(|row| div().px(px(AROUND)).pb(px(AROUND)).child(group([row])));
            let above = div().flex().flex_col().children(back).children(row);
            return fills_a_page(Some(above), self.render_html_page(cx));
        }
        let view = view.map(|view| view.below_the_top());
        let view = view.map(|view| self.render_view(&view, id.to_string(), window, cx));
        let waits = self.fields.its_view.is_slow_to_open().then(|| {
            let spinner = ui::spinner(&look(cx));
            div()
                .absolute()
                .top(px(8.))
                .right(px(AROUND))
                .child(spinner)
        });
        let body = div()
            .max_w(WIDEST_TEXT)
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(self.fields.its_view.is_slow(), |body| body.opacity(ui::OLD))
            .children(says.map(|says| ui::quiet(says, cx)))
            .children(view)
            .children(row.map(|row| group([row])));
        let scroll = self.fields.scroll.clone();
        let page = on_a_page(format!("page-{id}"), back, body, &scroll);
        div()
            .size_full()
            .relative()
            .child(page)
            .children(waits)
            .into_any_element()
    }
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

fn on_a_page(
    name: String,
    back: Option<Div>,
    body: impl IntoElement,
    scroll: &ScrollHandle,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .pt(px(8.))
        .children(back)
        .child(
            div().flex_1().min_h_0().child(
                div()
                    .id(SharedString::from(name))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .vertical_scrollbar(scroll)
                    .px(px(AROUND))
                    .pb(px(AROUND))
                    .child(body),
            ),
        )
        .into_any_element()
}

fn fills_the_page(view: &View) -> bool {
    match view {
        View::Nothing { .. } => true,
        View::Column { children } => children.iter().any(fills_the_page),
        _ => false,
    }
}
