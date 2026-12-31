use super::{Did, Holds, Screen, paint::tones};
use crate::{theme::look, ui, ui_inspector::Named as _};
use gpui_kit::*;
use meh_link::api::Input;
use meh_screens::{
    mode::Mode,
    view::Keeps,
    viewport::{GLIDES_FOR, button_for, can_follow, is_following, sees_it_all},
};

pub const HIGH: Pixels = px(60.);
const MAP: Size<Pixels> = size(px(64.), px(44.));

impl Screen {
    pub(super) fn render_dock(&self, cx: &mut Context<Self>) -> Div {
        let holes = &self.holes;
        let segment = |mode| {
            let (id, icon, label) = match mode {
                Mode::Observe => ("screen-observe", "eye", "Observe"),
                Mode::Annotate => ("screen-annotate", "message-square-plus", "Annotate"),
                Mode::Interact => ("screen-interact", "mouse-pointer-2", "Interact"),
            };
            ui::segments::icon_segment(id, icon, label, label, self.mode == mode, holes, cx)
                .on_click(
                    cx.listener(move |screen, _, window, cx| screen.switches(mode, window, cx)),
                )
        };
        let modes = Mode::all_of(&self.its).into_iter().map(segment);
        let modes = ui::segments::segments(modes.collect::<Vec<_>>(), cx);
        let map = self.render_map(cx);
        let follows = ui::icon_toggle(
            "screen-follow",
            "locate-fixed",
            "Follow the agent",
            is_following(&self.its, self.sight.keeps),
            holes,
            cx,
        )
        .on_click(cx.listener(|screen, _, window, cx| screen.keeps(Keeps::Agent, window, cx)));
        let sees_all = ui::icon_toggle(
            "screen-whole",
            "scan",
            "See it all",
            sees_it_all(&self.its, self.sight.keeps),
            holes,
            cx,
        )
        .on_click(cx.listener(|screen, _, window, cx| screen.keeps(Keeps::All, window, cx)));
        let takes = "Add a picture to your message";
        let takes = ui::icon_button("screen-picture", "camera", takes, holes, cx).on_click(
            cx.listener(|screen, _, _, cx| {
                if let Some(picture) = screen.picture() {
                    cx.emit(Did::Pictured(picture));
                }
            }),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(HIGH)
            .gap(px(4.))
            .child(modes)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .children(map),
            )
            .children(can_follow(&self.its).then_some(follows))
            .child(sees_all)
            .child(takes)
    }

    fn render_map(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let shown = self.shown.as_ref().filter(|_| !self.its.looks)?;
        let (its, image) = (shown.size, shown.image.clone());
        let by = (MAP.width / its.width).min(MAP.height / its.height);
        let map = its.map(|side| side * by);
        let (screen, part) = (cx.entity(), self.sight.sees());
        let tones = tones(&look(cx));
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            screen.update(cx, |screen, _| screen.map = bounds);
            let round = px(4.);
            let _ = window.paint_image(bounds, bounds, Corners::all(round), image, 0, false);
            let Some(part) = part else { return };
            let corner = point(px(part.x * by), px(part.y * by));
            let sides = size(px(part.width * by), px(part.height * by));
            let seen = Bounds::new(bounds.origin + corner, sides).intersect(&bounds);
            let veil = Rgba {
                a: 0.62,
                ..tones.dark
            };
            let (top, bottom) = (seen.top(), seen.bottom());
            let beside = [
                Bounds::from_corners(bounds.origin, point(bounds.right(), top)),
                Bounds::from_corners(point(bounds.left(), bottom), bounds.bottom_right()),
                Bounds::from_corners(point(bounds.left(), top), point(seen.left(), bottom)),
                Bounds::from_corners(point(seen.right(), top), point(bounds.right(), bottom)),
            ];
            for part in beside.into_iter().filter(|part| !part.is_empty()) {
                window.paint_quad(fill(part, veil));
            }
            let (clear, solid) = (transparent_black(), BorderStyle::Solid);
            window.paint_quad(quad(seen, px(3.), clear, px(1.5), tones.light, solid));
        };
        let map = div()
            .id("screen-map")
            .named("Map")
            .flex_none()
            .w(map.width)
            .h(map.height)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    screen.holds = Some(Holds::Map);
                    screen.goes_on_the_map(event.position, true, cx);
                }),
            )
            .child(canvas(|_, _, _| (), paint).size_full());
        Some(map)
    }

    pub(super) fn keeps(&mut self, keeps: Keeps, window: &mut Window, cx: &mut Context<Self>) {
        self.closes_note(window, cx);
        self.sight.keeps = keeps;
        if let Some(button) = button_for(&self.its, keeps) {
            let choice = None;
            self.does(Input::Press { button, choice }, window, cx);
        }
        self.settles(GLIDES_FOR / 2, cx);
        cx.notify();
    }
}
