use super::{At, Shell};
use crate::{
    icon_tiles, logos,
    overlays::{Kind, Line},
    theme::look,
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::{project_icon, pull_request::Together, spaces};
use meh_link::habitat::HabitatKind;
use meh_proto::{id::ThreadId, thread::ThreadTarget};

const AROUND: f32 = 4.;
const ICON: f32 = 12.;
const PROJECT_ICON: f32 = 14.;
const LABEL_GAP: f32 = 5.;
const MIN_PART: f32 = 52.;
const PART_GAP: f32 = 12. - 2. * AROUND;
const WHERE_GAP: f32 = 12.;
const OVERHANG: f32 = AROUND + 1.;
const PULL_REQUESTS: &str = "pull-request-of";

pub(super) struct ThreadPlace {
    pub line: Div,
    pub width: f32,
    pub least: f32,
}

impl Shell {
    pub fn pull_requests(&self, thread: ThreadId, cx: &App) -> Option<Together> {
        let index = &self.hub.read(cx).index;
        Together::of(&index.threads.get(&thread)?.summary)
    }

    pub fn pull_request_lines(&self, thread: ThreadId, cx: &App) -> Vec<Line> {
        let Some(all) = self.pull_requests(thread, cx).filter(Together::has_several) else {
            return vec![];
        };
        let is_here = self.at == At::Thread(thread);
        let lines = all.each.into_iter().map(|pr| {
            let url = pr.url;
            let open = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                match is_here {
                    true => shell.open_pull_request(&url, window, cx),
                    false => shell.open_link(&url, window, cx),
                }
            };
            Line {
                pr: Some((pr.icon, pr.tone)),
                right: format!("#{}", pr.number),
                ..Line::new(pr.title, open)
            }
        });
        let lines: Vec<_> = lines.collect();
        match all.is_many {
            true => vec![Line::opens("Pull requests", lines)],
            false => lines,
        }
    }

    pub(super) fn render_place(
        &self,
        thread: ThreadId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<ThreadPlace> {
        let look = look(cx);
        let index = &self.hub.read(cx).index;
        let is_root = meh_client::tabs::root_of(index, thread) == thread;
        let parent = meh_client::parent(index, thread)
            .filter(|_| is_root && spaces::of_thread(index, thread).is_none());
        let pr = self.pull_requests(thread, cx);
        if parent.is_none() && pr.is_none() {
            return None;
        }
        let mut width = -PART_GAP;
        let mut least = -PART_GAP;
        let parent = parent.map(|(parent, title)| {
            let its = part_width(&title, window);
            width += PART_GAP + its;
            least += PART_GAP + its.min(MIN_PART);
            let icon = ui::icon("corner-left-up")
                .size(px(ICON))
                .text_color(look.faint)
                .flex_none();
            let aloud = format!("Back to {title}");
            self.lead(part("within", icon, title, aloud), cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(At::Thread(parent), window, cx);
                }))
        });
        let pr = pr.map(|pr| {
            let its = part_width(&pr.words, window);
            width += PART_GAP + its;
            least += PART_GAP + its;
            let icon = ui::pr(pr.icon, pr.tone, &look).size(px(ICON)).flex_none();
            let has_several = pr.has_several();
            let part = part(PULL_REQUESTS, icon, pr.words, pr.says)
                .flex_none()
                .relative()
                .font_features(ui::even_digits())
                .child(self.spots.record(PULL_REQUESTS.into()));
            self.lead(part, cx).on_click(cx.listener(
                move |shell, event: &ClickEvent, window, cx| {
                    if has_several && !shell.has_each_pull_request(cx) {
                        let at = shell.spots.menu_from_the_left(PULL_REQUESTS);
                        let lines = shell.pull_request_lines(thread, cx);
                        shell.show_menu_of(PULL_REQUESTS, at, lines, window, cx);
                    } else {
                        shell.open_pull_requests_where(event.modifiers().secondary(cx), window, cx);
                    }
                },
            ))
        });
        let line = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(PART_GAP))
            .mx(px(-OVERHANG))
            .text_size(ui::text::NOTE)
            .line_height(px(16.))
            .text_color(look.quiet)
            .children(parent)
            .children(pr);
        Some(ThreadPlace { line, width, least })
    }

    pub(crate) fn render_where_it_runs(&self, thread: ThreadId, cx: &App) -> Option<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let listed = index.threads.get(&thread)?;
        let small = |name| ui::icon(name).size(px(ICON)).text_color(look.quiet);
        let named = |icon: AnyElement, name: String| {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(LABEL_GAP))
                .child(div().flex().flex_none().child(icon))
                .child(div().min_w_0().truncate().child(name))
        };
        let project = |target: ThreadTarget| {
            let icon = project_icon::of_target(&index.state.projects, target).map_or_else(
                || small(meh_client::target_icon(target)).into_any_element(),
                |icon| {
                    icon_tiles::project_tile_sized(&icon, px(PROJECT_ICON), hub, cx)
                        .into_any_element()
                },
            );
            named(icon, meh_client::project_name(index, target))
        };
        let parts = match spaces::of_thread(index, thread) {
            Some((_, its)) => {
                let icon = small(logos::device(hub, its.owner_device_id)).into_any_element();
                vec![named(icon, spaces::where_it_is(index, its))]
            }
            None => {
                let elsewhere = meh_client::target_elsewhere(index, thread).map(project);
                let device = (index.workers.len() > 1).then(|| {
                    let icon = small(logos::device(hub, listed.worker)).into_any_element();
                    named(icon, hub.device_name(listed.worker))
                });
                let parts = [Some(project(listed.target)), elsewhere, device];
                parts.into_iter().flatten().collect()
            }
        };
        let is_in_a_sandbox = index.thread_habitat(thread) == Some(HabitatKind::Sandbox);
        let sandbox = is_in_a_sandbox.then(|| {
            div()
                .id("in-a-sandbox")
                .named("In a sandbox")
                .flex_none()
                .child(small(meh_client::icons::SANDBOX))
                .tooltip(ui::tip("In a sandbox", &self.holes))
        });
        let line = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(WHERE_GAP))
            .text_size(ui::text::NOTE)
            .line_height(px(16.))
            .text_color(look.quiet)
            .children(parts)
            .children(sandbox);
        Some(line.into_any_element())
    }

    pub(crate) fn render_whose_page(&self, at: At, cx: &mut Context<Self>) -> Option<Div> {
        let look = look(cx);
        let line = div()
            .flex()
            .text_size(ui::text::NOTE)
            .line_height(px(16.))
            .text_color(look.quiet);
        let project = match at {
            At::Extension(project, ..) => project,
            At::PageOfAccount(id, page) => {
                let pages = self.pages(cx);
                let by = pages
                    .of_account(id, page)
                    .map(|page| page.by.clone())
                    .filter(|by| !by.is_empty())?;
                return Some(line.child(by));
            }
            _ => return None,
        };
        let small = |name| ui::icon(name).size(px(ICON)).text_color(look.faint);
        let hub = self.hub.read(cx);
        let name = meh_client::project_name(&hub.index, project);
        let aloud = format!("Project: {name}");
        let icon = project_icon::of(&hub.index.state.projects, project)
            .map(|icon| {
                icon_tiles::project_tile_sized(&icon, px(PROJECT_ICON), hub, cx).into_any_element()
            })
            .unwrap_or_else(|| {
                small(meh_client::icons::PROJECT)
                    .flex_none()
                    .into_any_element()
            });
        let whose = part("project", icon, name, aloud)
            .relative()
            .child(small("chevron-down"))
            .child(self.spots.record("project".into()));
        let whose = self.lead(whose, cx).role(Role::Button).on_click(
            cx.listener(|shell, _, window, cx| shell.open_picker(Kind::Projects, window, cx)),
        );
        Some(line.child(whose))
    }

    fn lead(&self, part: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        ui::text_link(part, &look).occlude()
    }
}

fn part_width(name: &str, window: &Window) -> f32 {
    PROJECT_ICON
        + LABEL_GAP
        + 2. * AROUND
        + ui::width_of(name, ui::text::NOTE, FontWeight::NORMAL, window)
}

fn part(id: &'static str, icon: impl IntoElement, name: String, aloud: String) -> Stateful<Div> {
    div()
        .id(id)
        .named(aloud)
        .flex()
        .items_center()
        .min_w(px(ICON + 2. * AROUND))
        .overflow_hidden()
        .gap(px(LABEL_GAP))
        .px(px(AROUND))
        .rounded(ui::corner::CONTROL)
        .child(icon)
        .child(div().min_w_0().truncate().child(name))
}
