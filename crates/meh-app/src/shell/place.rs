use super::{At, Shell};
use crate::{
    logos,
    look::look,
    names::Named as _,
    over::Kind,
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::pull_request::Drawn;
use meh_proto::id::ThreadId;

const AROUND: f32 = 4.;

impl Shell {
    pub fn pull_request(&self, thread: Option<ThreadId>, cx: &App) -> Option<Drawn> {
        let threads = &self.hub.read(cx).index.threads;
        let pr = threads.get(&thread?)?.summary.pr.as_ref();
        pr.map(Drawn::from)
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
        let small = |name| ui::icon(name).size(px(12.)).text_color(look.faint);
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
        let device = (index.workers.len() > 1).then(|| {
            let device = listed.worker;
            let name = hub.device_name(device);
            let aloud = format!("{name} settings");
            let icon = small(logos::device(hub, device));
            let part = part("on", icon, name, aloud);
            (part.flex_none().max_w(relative(0.35)), At::Device(device))
        });
        let pr = self.pull_request(Some(thread), cx).map(|pr| {
            let icon = ui::pr(&pr, &look).size(px(12.));
            part("pull-request-of", icon, format!("#{}", pr.number), pr.says)
                .flex_none()
                .font_features(ui::even_digits())
        });
        let go = |part: Stateful<Div>, to: At| {
            self.lead(part, cx)
                .on_click(cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)))
        };
        let within = match opens {
            Some(to) => go(within, to),
            None => within,
        };
        let device = device.map(|(part, to)| go(part, to));
        let pr = pr.map(|part| {
            self.lead(part, cx)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.open_pull_request(window, cx);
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
            At::PageOfAccount(_) => return Some(line.child("All projects")),
            _ => return None,
        };
        let small = |name| ui::icon(name).size(px(12.)).text_color(look.faint);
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
        .min_w_0()
        .gap(px(5.))
        .px(px(AROUND))
        .rounded(px(5.))
        .child(icon)
        .child(div().min_w_0().truncate().child(name))
}
