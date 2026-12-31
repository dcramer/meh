use crate::{
    mascot::Mascot,
    mascot_renderer::Sky,
    setup::{Setup, Step},
    shell::Shell,
    theme::SLAB,
    ui::{self, Ring as _, Weight},
    ui_inspector::Named as _,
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
        matches!(step, Some(Step::Welcome))
    }

    pub fn render_welcome(
        &self,
        face: &Entity<Mascot>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = window.viewport_size();
        let (sky, is_day) = (face.read(cx).sky(cx), face.read(cx).is_day());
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
                    .occlude()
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
                            .rounded(ui::corner::CARD)
                            .bg(sky.ink)
                            .text_color(sky.ground)
                            .text_size(ui::text::BODY)
                            .focus_visible(|style| style.shadow(focus_ring(sky)))
                            .on_click(
                                cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub fn shares_anyway(&self, setup: &Setup, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        let shares = hub.index.state.diagnostics.is_on() && setup.shares == Some(false);
        shares.then(|| {
            format!(
                "{} already shares diagnostics, so this app does too. You can turn that off in Settings.",
                hub.gateway_name()
            )
        })
    }
}
