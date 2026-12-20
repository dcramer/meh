use super::extensions::draw_page;
use crate::{
    hub::Status,
    look::look,
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use meh_client::extensions::{Id, Page, Pages};
use meh_extensions::{Extension, Project, ThreadInList};
use meh_proto::{id::ProjectId, ui::View};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

const AROUND: f32 = 20.;
const WIDEST_TEXT: Pixels = px(748.);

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
    arrives: bool,
    scroll: ScrollHandle,
}

pub type InProjects = BTreeMap<(ProjectId, Id), InProject>;

impl Shell {
    fn has_page(&self, id: Id, cx: &App) -> Option<Arc<Extension>> {
        let is_it = |it: &Arc<Extension>| it.is.page.is_some() && Id::of(&it.id) == id;
        self.those_on(cx).into_iter().find(is_it)
    }

    pub fn pages(&self, cx: &App) -> Pages {
        let all = self.those_on(cx).into_iter();
        let all = all.filter_map(|it| {
            let page = it.is.page.as_ref()?;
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
            here,
        }
    }

    pub fn page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(project, id) = self.at else {
            return;
        };
        let known = self.known_project(project, cx);
        let (Some(it), Some(project)) = (self.has_page(id, cx), known) else {
            let kept = self.hub.read(cx).index.state.extensions.keys();
            let is_coming = kept
                .filter(|kept| Id::of(kept) == id)
                .any(|kept| self.is_extension_coming(kept, cx));
            if self.hub.read(cx).status == Status::Online && !is_coming {
                self.at = At::Nothing;
                self.new_thread(window, cx);
            }
            return;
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

    fn page_on_screen(&mut self) -> Option<&mut InProject> {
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
                    page.arrives |= page.view.is_none();
                    (page.view, page.up) = (Some(drawn.view), drawn.up);
                    page.trouble = None;
                }
                Err(why) => page.trouble = Some(sentence(&why)),
            }
        });
    }

    pub fn look_at(&mut self, open: Value, window: &mut Window, cx: &mut Context<Self>) {
        let At::Extension(_, id) = self.at else {
            return self.show_tool(open, window, cx);
        };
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

    pub(super) fn is_a_graph_of_threads(&self) -> bool {
        let At::Extension(project, id) = self.at else {
            return false;
        };
        let page = self.in_projects.get(&(project, id));
        let view = page.and_then(|page| page.view.as_ref());
        view.is_some_and(has_threads_in_a_graph)
    }

    pub(super) fn scroll_in_view(&mut self) -> ScrollHandle {
        let page = self.page_on_screen().map(|page| page.scroll.clone());
        page.unwrap_or_else(|| self.side.scroll.clone())
    }

    pub(super) fn arrives_in_view(&mut self) -> bool {
        let page = self.page_on_screen();
        page.is_some_and(|page| std::mem::take(&mut page.arrives))
    }

    pub(super) fn room_in_view(&self, window: &Window) -> f32 {
        let widths = self.widths(window);
        match self.at {
            At::Extension(..) => widths.beside_sidebar() - 2. * AROUND,
            _ if self.is_side_alone(window) => widths.beside_sidebar() - 2. * super::AROUND,
            _ => widths.panel() - 2. * super::AROUND,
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
        let (up, quiet) = (page.up.clone(), look(cx).quiet);
        let back = (!page.looking.is_null()).then(|| {
            let back = ui::button("page-back", "Back", ui::Weight::Quiet, cx)
                .flex_row_reverse()
                .justify_end()
                .px(px(6.))
                .text_color(quiet)
                .child(ui::icon("arrow-left").text_color(quiet))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.look_at(up.clone(), window, cx);
                }));
            div()
                .flex()
                .flex_none()
                .px(px(AROUND - 6.))
                .pb(px(6.))
                .child(back)
        });
        let (scroll, trouble) = (page.scroll.clone(), page.trouble.clone());
        let body = match (page.view.clone(), trouble) {
            (_, Some(trouble)) => ui::quiet(trouble, cx).into_any_element(),
            (Some(view), None) => {
                let key = format!("{project}:{id:?}");
                let widest = (!fills_the_page(&view)).then_some(WIDEST_TEXT);
                let view = self.render_view(&view, key, window, cx);
                let body = div().child(view);
                let body = match widest {
                    Some(widest) => body.max_w(widest),
                    None => body,
                };
                body.into_any_element()
            }
            (None, None) => div().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(8.))
            .children(back)
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id(SharedString::from(format!("page-{project}-{id:?}")))
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .vertical_scrollbar(&scroll)
                        .px(px(AROUND))
                        .pb(px(AROUND))
                        .child(body),
                ),
            )
            .into_any_element()
    }
}

fn has_threads_in_a_graph(view: &View) -> bool {
    match view {
        View::Graph { boxes } => boxes.iter().any(|it| it.thread.is_some()),
        View::Column { children } => children.iter().any(has_threads_in_a_graph),
        _ => false,
    }
}

fn fills_the_page(view: &View) -> bool {
    match view {
        View::Graph { .. } | View::Nothing { .. } => true,
        View::Column { children } => children.iter().any(fills_the_page),
        _ => false,
    }
}
