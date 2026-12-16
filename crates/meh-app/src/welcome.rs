use crate::{
    engraving::Sky,
    face::Face,
    look::SLAB,
    names::Named as _,
    setup::{Setup, Step, text},
    shell::{Shell, heading},
    ui::{self, Ring as _, Weight},
};
use gpui_kit::*;

fn focus_ring(sky: Sky) -> Vec<BoxShadow> {
    let around = |colour: Rgba, far| BoxShadow {
        color: colour.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(far),
        inset: false,
    };
    vec![around(sky.ink, 4.), around(sky.ground, 2.)]
}

impl Shell {
    pub fn is_welcoming(&self) -> bool {
        let step = self.setup.as_ref().map(|setup| &setup.step);
        matches!(step, Some(Step::Welcome(_)))
    }

    pub fn render_welcome(
        &self,
        face: &Entity<Face>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = window.viewport_size();
        let (sky, is_day) = (face.read(cx).sky(), face.read(cx).is_day());
        let (center, radius) = face.read(cx).center_and_radius(size);
        let ring_radius = radius * face.read(cx).reach_in_radii() + px(5.);
        let swap = if is_day {
            "Show the moon"
        } else {
            "Show the sun"
        };
        let swapped = face.clone();
        div()
            .relative()
            .size_full()
            .bg(sky.ground)
            .text_color(sky.ink)
            .child(div().absolute().inset_0().child(face.clone()))
            .child(
                div()
                    .id("face")
                    .role(Role::Button)
                    .named(swap)
                    .tab_index(1)
                    .absolute()
                    .left(center.x - ring_radius)
                    .top(center.y - ring_radius)
                    .size(ring_radius * 2.)
                    .rounded_full()
                    .cursor_pointer()
                    .ring(sky.ink)
                    .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                        swapped.update(cx, |face, cx| face.swap(cx));
                        if !event.is_keyboard() {
                            shell.focus_main(window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(36.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(18.))
                    .child(
                        div()
                            .font_family(SLAB)
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_size(px(44.))
                            .line_height(relative(1.))
                            .child("meh"),
                    )
                    .child(
                        ui::button("welcome", "Continue", Weight::Main, cx)
                            .h(px(36.))
                            .px(px(20.))
                            .rounded(px(8.))
                            .bg(sky.ink)
                            .text_color(sky.ground)
                            .text_size(px(15.))
                            .focus_visible(|style| style.shadow(focus_ring(sky)))
                            .on_click(
                                cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub fn render_diagnostics_question(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kind = |name: &'static str, what: &'static str| {
            div()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(text(what, cx))
        };
        let kinds = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(kind(
                "Crash reports",
                "When the app or mehd stops unexpectedly.",
            ))
            .child(kind("Errors", "Something that failed and shouldn't have."))
            .child(kind(
                "Traces",
                "How long turns, tool calls and requests take.",
            ));
        let answers = [(false, "Don't share"), (true, "Share diagnostics")];
        let answers = answers.map(|(share, words)| {
            ui::button(words, words, Weight::Plain, cx)
                .w(px(142.))
                .justify_center()
                .on_click(cx.listener(move |shell, _, _, cx| shell.answer_diagnostics(share, cx)))
                .into_any_element()
        });
        vec![
            heading("Share diagnostics?").into_any_element(),
            text(
                "Anonymized reports that help us find and fix problems in meh.",
                cx,
            )
            .into_any_element(),
            kinds.into_any_element(),
            text(
                "Never your messages, code, commands or their output, or file and computer names.",
                cx,
            )
            .into_any_element(),
            self.foot(
                Some(text("Change it any time in Settings.", cx).into_any_element()),
                answers.into(),
                cx,
            ),
        ]
    }

    fn answer_diagnostics(&mut self, share: bool, cx: &mut Context<Self>) {
        self.hub
            .update(cx, |hub, cx| hub.answer_diagnostics(share, cx));
        if let Some(setup) = &mut self.setup {
            setup.declined_diagnostics = !share;
            setup.step = Step::Choose(setup.usual());
        }
        cx.notify();
    }

    pub fn shares_anyway(&self, setup: &Setup, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        let shares = hub.index.state.diagnostics.is_on() && setup.declined_diagnostics;
        shares.then(|| {
            format!(
                "{} already shares diagnostics, so this app does too. You can turn that off in Settings.",
                hub.gateway_name()
            )
        })
    }
}
