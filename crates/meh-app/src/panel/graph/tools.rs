use super::moves::STEP;
use crate::{
    look::look,
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{graph::Kind, views::place};
use meh_link::api::views::Inside;
use meh_proto::{extension::ExtensionId, id::ProjectId};

const EDGE: f32 = 10.;

pub fn picks_an_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Thread => "asterisk",
        Kind::Edits => "pencil",
        Kind::Runs => "terminal",
        Kind::Reads => "file-text",
        Kind::Helper => "bot",
        Kind::Uses => "wrench",
        Kind::Plain => "circle",
    }
}

impl Shell {
    pub(super) fn render_tools(&self, key: &SharedString, cx: &mut Context<Self>) -> Vec<Div> {
        let look = look(cx);
        let only_what_runs = self.canvas(key).only_what_runs;
        let group = || {
            div()
                .absolute()
                .flex()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(9.))
                .bg(look.raise_2)
                .occlude()
        };
        let one = |icon: &'static str, label: &'static str| {
            let id = SharedString::from(format!("{icon}-{key}"));
            ui::icon_button(id, icon, label, &self.holes, cx)
        };
        let only = one("list-filter", "Only what runs")
            .aria_selected(only_what_runs)
            .on_click(self.on(key, cx, |shell, key, _, cx| {
                if let Some(canvas) = shell.canvas_mut(key) {
                    canvas.only_what_runs ^= true;
                }
                shell.goes_to_what_runs(key, cx);
            }));
        let only = if only_what_runs {
            only.bg(look.raise_3)
        } else {
            only
        };
        let whole = self.its_page(cx).map(|(project, id)| {
            one("network", "The whole project").on_click(cx.listener(
                move |shell, _, window, cx| {
                    shell.go(At::Extension(project, id), window, cx);
                },
            ))
        });
        let runs = one("locate-fixed", "Go to what runs (J)").on_click(self.on(
            key,
            cx,
            |shell, key, _, cx| shell.goes_to_what_runs(key, cx),
        ));
        let all =
            one("maximize", "See it all (0)")
                .on_click(self.on(key, cx, |shell, key, _, cx| shell.sees_it_all(key, cx)));
        let zooms = |by: f32| {
            self.on(key, cx, move |shell, key, _, cx| {
                shell.zooms(key, by, None, cx);
            })
        };
        let away = one("minus", "Further away").on_click(zooms(1. / STEP));
        let closer = one("plus", "Closer").on_click(zooms(STEP));
        vec![
            group()
                .left(px(EDGE))
                .top(px(EDGE))
                .children(whole)
                .child(only),
            group()
                .right(px(EDGE))
                .bottom(px(EDGE))
                .child(runs)
                .child(all)
                .child(away)
                .child(closer),
        ]
    }

    pub(super) fn on(
        &self,
        key: &SharedString,
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let key = key.clone();
        cx.listener(move |shell, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            does(shell, &key, window, cx);
        })
    }

    fn its_page(&self, cx: &App) -> Option<(ProjectId, ExtensionId)> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let tool = self.side.tool()?;
        let index = &self.hub.read(cx).index;
        place(index, &tool, Inside::Project)?;
        let project = index.threads.get(&thread)?.project;
        Some((project, tool.parse().ok()?))
    }
}
