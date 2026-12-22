use super::{extensions::draw_page, its_view::Rendered, pick::Pick};
use crate::{
    hub::Status,
    look::look,
    rows::group,
    shell::{At, Shell},
    ui::{self, Hangs as _, sentence},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use meh_client::extensions::{Id, Page, PageOfAccount, Pages};
use meh_extensions::{Extension, Project, ThreadInList};
use meh_proto::{extension::ExtensionId, id::ProjectId, ui::View};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

const AROUND: f32 = 20.;
const SMALL: f32 = 8.;
pub const WIDEST_TEXT: Pixels = px(748.);
const WIDEST_PICK: Pixels = px(200.);

#[derive(PartialEq)]
struct DrawnFor {
    mark: String,
    project: Project,
    listed: Vec<ThreadInList>,
}

#[derive(Default)]
pub struct InProject {
    view: Option<View>,
    trouble: Option<String>,
    looking: Value,
    up: Value,
    drawn_for: Option<DrawnFor>,
    asked: usize,
    shown: usize,
    scroll: ScrollHandle,
}

pub type InProjects = BTreeMap<(ProjectId, Id), InProject>;

impl Shell {
    fn has_page(&self, id: Id, cx: &App) -> Option<Arc<Extension>> {
        let is_it =
            |it: &Arc<Extension>| it.is.page_of_a_project().is_some() && Id::of(&it.id) == id;
        self.those_on(cx).into_iter().find(is_it)
    }

    pub fn pages(&self, cx: &App) -> Pages {
        let those_on = self.those_on(cx);
        let of_accounts = those_on.iter().filter_map(|it| {
            let page = it.is.page_of_its_account()?;
            Some(PageOfAccount {
                id: it.id.parse().ok()?,
                by: it.is.shown_as().name.clone(),
                name: page.name.clone(),
                icon: ui::known_icon(&page.icon),
            })
        });
        let all = those_on.iter().filter_map(|it| {
            let page = it.is.page_of_a_project()?;
            Some(Page {
                id: Id::of(&it.id),
                name: page.name.clone(),
                icon: ui::known_icon(&page.icon),
            })
        });
        let threads = &self.hub.read(cx).index.threads;
        let here = match self.at {
            At::Thread(thread) => threads.get(&thread).map(|its| its.project),
            At::New(project) => project,
            At::Extension(project, _) | At::Project(project) => Some(project),
            _ => None,
        };
        Pages {
            all: all.collect(),
            of_accounts: of_accounts.collect(),
            here,
        }
    }

    pub fn name_of_page(&self, cx: &App) -> Option<String> {
        let pages = self.pages(cx);
        match self.at {
            At::Extension(_, id) => pages.get(id).map(|page| page.name.clone()),
            At::PageOfAccount(id) => pages.of_account(id).map(|page| page.name.clone()),
            _ => None,
        }
    }

    pub(super) fn leaves_a_page_thats_gone(
        &mut self,
        id: Id,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = self.hub.read(cx).index.state.extensions.keys();
        let is_coming = kept
            .filter(|kept| Id::of(kept) == id)
            .any(|kept| self.is_extension_coming(kept, cx));
        if self.hub.read(cx).status == Status::Online && !is_coming {
            self.at = At::Nothing;
            self.new_thread(window, cx);
        }
    }

    pub fn page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(project, id) = self.at else {
            return;
        };
        let known = self.known_project(project, cx);
        let (Some(it), Some(project)) = (self.has_page(id, cx), known) else {
            return self.leaves_a_page_thats_gone(id, window, cx);
        };
        let now = DrawnFor {
            mark: it.mark.clone(),
            listed: self.threads_for(&it, project.id, cx),
            project,
        };
        let page = self.in_projects.entry((now.project.id, id)).or_default();
        if page.drawn_for.as_ref() != Some(&now) {
            page.drawn_for = Some(now);
            self.draw_page_again(it, window, cx);
        }
    }

    pub(super) fn page_on_screen(&mut self) -> Option<&mut InProject> {
        match self.at {
            At::Extension(project, id) => self.in_projects.get_mut(&(project, id)),
            _ => None,
        }
    }

    fn draw_page_again(&mut self, it: Arc<Extension>, window: &mut Window, cx: &mut Context<Self>) {
        let (at, link) = (self.at, self.link(cx));
        let (Some(link), Some(page)) = (link, self.page_on_screen()) else {
            return;
        };
        let Some(DrawnFor {
            project, listed, ..
        }) = &page.drawn_for
        else {
            return;
        };
        page.asked += 1;
        let (project, listed, asked) = (project.clone(), listed.clone(), page.asked);
        let looking = page.looking.clone();
        let asked_for =
            link.run(async move { Ok(draw_page(&it, &project, &listed, looking).await) });
        self.ask_either(asked_for, window, cx, move |shell, drawn, _, _| {
            let At::Extension(project, id) = at else {
                return;
            };
            let Some(page) = shell.in_projects.get_mut(&(project, id)) else {
                return;
            };
            if asked <= page.shown {
                return;
            }
            page.shown = asked;
            match drawn.flatten() {
                Ok(drawn) => {
                    (page.view, page.up) = (Some(drawn.view), drawn.up);
                    page.trouble = None;
                }
                Err(why) => page.trouble = Some(sentence(&why)),
            }
        });
    }

    pub(super) fn look_in_page(
        &mut self,
        open: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let At::Extension(_, id) = self.at else {
            return;
        };
        self.fields.in_view.clear();
        let Some(it) = self.has_page(id, cx) else {
            return;
        };
        if let Some(page) = self.page_on_screen() {
            page.looking = open;
            page.shown = page.asked;
            page.scroll = ScrollHandle::new();
            self.draw_page_again(it, window, cx);
        }
    }

    pub fn render_in_project(
        &mut self,
        project: ProjectId,
        id: Id,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(page) = self.in_projects.get(&(project, id)) else {
            return div().into_any_element();
        };
        let up = page.up.clone();
        let back = (!page.looking.is_null()).then(|| self.back_to(up, cx));
        let (scroll, trouble) = (page.scroll.clone(), page.trouble.clone());
        if let (Some(view @ View::Graph { .. }), None) = (&page.view, &trouble) {
            let (view, key) = (view.clone(), format!("{project}:{id:?}"));
            let graph = self.render_view(&view, key, window, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(back)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .px(px(SMALL))
                        .pb(px(SMALL))
                        .child(graph),
                )
                .into_any_element();
        }
        let body = match (page.view.clone(), trouble) {
            (_, Some(trouble)) => ui::quiet(trouble, cx).into_any_element(),
            (Some(view), None) => {
                let key = format!("{project}:{id:?}");
                let widest = (!fills_the_page(&view)).then_some(WIDEST_TEXT);
                let view = self.render_view(&view.below_the_top(), key, window, cx);
                let body = div().child(view);
                let body = match widest {
                    Some(widest) => body.max_w(widest),
                    None => body,
                };
                body.into_any_element()
            }
            (None, None) => div().into_any_element(),
        };
        on_a_page(format!("page-{project}-{id:?}"), back, body, &scroll)
    }

    fn back_to(&self, up: Value, cx: &mut Context<Self>) -> Div {
        let (quiet, clicked) = (look(cx).quiet, self.view_now());
        let back = ui::button("page-back", "Back", ui::Weight::Quiet, cx)
            .flex_row_reverse()
            .justify_end()
            .hangs_left()
            .text_color(quiet)
            .child(ui::icon("arrow-left").text_color(quiet))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.look_at(up.clone(), &clicked, window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .px(px(AROUND))
            .pb(px(6.))
            .child(back)
    }

    pub fn render_picks_on_top(&self, at: At, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let view = match at {
            At::Extension(project, id) => {
                let page = self.in_projects.get(&(project, id));
                let page = page.filter(|page| page.trouble.is_none());
                page.and_then(|page| page.view.as_ref())
            }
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
        let Some(Rendered { view, row, up }) = self.drawn_page(id, cx) else {
            return div().into_any_element();
        };
        let back = up.map(|up| self.back_to(up, cx));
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
        View::Graph { .. } | View::Nothing { .. } => true,
        View::Column { children } => children.iter().any(fills_the_page),
        _ => false,
    }
}
