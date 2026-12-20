use super::Keeps;
use super::moves::STEP;
use crate::{
    look::look,
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{extensions::Id, graph::Kind};
use meh_proto::id::ProjectId;

const EDGE: f32 = 10.;

pub fn picks_an_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Thread => "asterisk",
        Kind::Edits => "pencil",
        Kind::Runs => "terminal",
        Kind::Reads => "file-text",
        Kind::Helper => "bot",
        Kind::Uses => "wrench",
        Kind::Done => "check",
        Kind::Earlier => "layers",
        Kind::Asked => "message-square",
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
        let folds = |is_folded: bool| {
            self.on(key, cx, move |shell, key, _, cx| {
                shell.folds_all(key, is_folded, cx);
            })
        };
        let collapse = one("fold-vertical", "Collapse").on_click(folds(true));
        let expand = one("unfold-vertical", "Expand").on_click(folds(false));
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
                .child(only)
                .child(collapse)
                .child(expand),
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

    fn its_page(&self, cx: &App) -> Option<(ProjectId, Id)> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let tool = self.side.tool()?;
        let its = self.extension(&tool, cx)?;
        its.is.page.as_ref()?;
        let project = self.hub.read(cx).index.threads.get(&thread)?.project;
        Some((project, Id::of(&its.id)))
    }

    fn folds_all(&mut self, key: &str, is_folded: bool, cx: &mut Context<Self>) {
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        let scene = canvas.scene.clone();
        for node in scene.nodes.iter().filter(|node| node.above.is_some()) {
            if node.is_folded.is_some() || node.kind == Kind::Earlier {
                canvas.folds.insert(node.id.clone(), is_folded);
            }
        }
        if is_folded {
            canvas.folds.retain(|_, is_folded| *is_folded);
        }
        if canvas.keeps == Keeps::WhatRuns {
            canvas.keeps = Keeps::Still;
        }
        cx.notify();
    }
}
