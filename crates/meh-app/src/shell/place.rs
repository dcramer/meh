use super::{At, Shell};
use crate::{
    logos,
    look::look,
    names::Named as _,
    over::{Kind, Line},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::pull_request::Together;
use meh_link::habitat::HabitatKind;
use meh_proto::id::ThreadId;

const AROUND: f32 = 4.;
const ICON: f32 = 12.;
const PULL_REQUESTS: &str = "pull-request-of";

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
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let listed = index.threads.get(&thread)?;
        let project = listed.project;
        let small = |name| ui::icon(name).size(px(ICON)).text_color(look.faint);
        let (within, opens) = match meh_client::parent(index, thread) {
            Some((parent, title)) => {
                let aloud = format!("Back to {title}");
                let within = part("within", small("corner-left-up"), title, aloud);
                (within, Some(At::Thread(parent)))
            }
            None => {
                let name = meh_client::project_name(index, project);
                let aloud = format!("{name} settings");
                let is_chat = index.state.is_for_chats(project);
                let icon = small(meh_client::project_icon(index, project));
                let within = part("within", icon, name, aloud);
                (within, (!is_chat).then_some(At::Project(project)))
            }
        };
        let elsewhere = meh_client::project_elsewhere(index, thread).map(|project| {
            let name = meh_client::project_name(index, project);
            let aloud = format!("{name} settings");
            let icon = small(meh_client::project_icon(index, project));
            let part = part("project", icon, name, aloud);
            (part.flex_none().max_w(relative(0.35)), At::Project(project))
        });
        let is_in_one = index.lives_in(thread) == Some(HabitatKind::Sandbox);
        let room = is_in_one.then(|| {
            div()
                .id("in-a-sandbox")
                .named("In a sandbox")
                .flex_none()
                .px(px(AROUND))
                .child(small("box"))
                .tooltip(ui::tip("In a sandbox", &self.holes))
        });
        let device = (index.workers.len() > 1).then(|| {
            let device = listed.worker;
            let name = hub.device_name(device);
            let aloud = format!("{name} settings");
            let icon = small(logos::device(hub, device));
            let part = part("on", icon, name, aloud);
            (part.flex_none().max_w(relative(0.35)), At::Device(device))
        });
        let pr = self.pull_requests(thread, cx).map(|pr| {
            let icon = ui::pr(pr.icon, pr.tone, &look).size(px(ICON));
            let has_several = pr.has_several();
            let part = part(PULL_REQUESTS, icon, pr.words, pr.says)
                .flex_none()
                .relative()
                .font_features(ui::even_digits())
                .child(self.spots.record(PULL_REQUESTS.into()));
            (part, has_several)
        });
        let go = |part: Stateful<Div>, to: At| {
            self.lead(part, cx)
                .on_click(cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)))
        };
        let within = match opens {
            Some(to) => go(within, to),
            None => within,
        };
        let elsewhere = elsewhere.map(|(part, to)| go(part, to));
        let device = device.map(|(part, to)| go(part, to));
        let pr = pr.map(|(part, has_several)| {
            self.lead(part, cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if has_several && !shell.has_each_pull_request(cx) {
                        let at = shell.spots.menu_from_the_left(PULL_REQUESTS);
                        let lines = shell.pull_request_lines(thread, cx);
                        shell.show_menu_of(PULL_REQUESTS, at, lines, window, cx);
                    } else {
                        shell.open_pull_requests(window, cx);
                    }
                }))
        });
        let line = div()
            .flex()
            .items_center()
            .gap(px(12. - 2. * AROUND))
            .mx(px(-AROUND - 1.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(look.quiet)
            .child(within)
            .children(elsewhere)
            .children(room)
            .children(device)
            .children(pr);
        Some(line)
    }

    pub(super) fn render_whose_page(&self, at: At, cx: &mut Context<Self>) -> Option<Div> {
        let look = look(cx);
        let line = div()
            .flex()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(look.quiet);
        let project = match at {
            At::Extension(project, _) => project,
            At::PageOfAccount(id) => {
                let pages = self.pages(cx);
                return Some(line.children(pages.of_account(id).map(|page| page.by.clone())));
            }
            _ => return None,
        };
        let small = |name| ui::icon(name).size(px(ICON)).text_color(look.faint);
        let name = meh_client::project_name(&self.hub.read(cx).index, project);
        let aloud = format!("Project: {name}");
        let whose = part("project", small("folder"), name, aloud)
            .relative()
            .child(small("chevron-down"))
            .child(self.spots.record("project".into()));
        let whose = self.lead(whose, cx).role(Role::Button).on_click(
            cx.listener(|shell, _, window, cx| shell.open_picker(Kind::Projects, window, cx)),
        );
        Some(line.mx(px(-AROUND - 1.)).child(whose))
    }

    fn lead(&self, part: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        part.role(Role::Link)
            .tab_index(0)
            .occlude()
            .cursor_pointer()
            .hover(|style| style.text_color(look.text))
            .ring(look.focus)
    }
}

fn part(id: &'static str, icon: Svg, name: String, aloud: String) -> Stateful<Div> {
    div()
        .id(id)
        .named(aloud)
        .flex()
        .items_center()
        .min_w(px(ICON + 2. * AROUND))
        .overflow_hidden()
        .gap(px(5.))
        .px(px(AROUND))
        .rounded(px(5.))
        .child(icon.flex_none())
        .child(div().min_w_0().truncate().child(name))
}
