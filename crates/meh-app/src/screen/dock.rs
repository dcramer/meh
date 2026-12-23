use super::{Did, Holds, Screen, paint::tones, sight::GLIDES_FOR};
use crate::{look::look, names::Named as _, rows, ui};
use gpui_kit::*;
use meh_link::api::Input;
use meh_screens::view::Keeps;

pub const HIGH: Pixels = px(60.);
const MAP: Size<Pixels> = size(px(120.), px(44.));

impl Screen {
    pub(super) fn render_dock(&self, cx: &mut Context<Self>) -> Div {
        let holes = &self.holes;
        let segment = |id: &'static str, icon, label, observes: bool, cx: &mut Context<Self>| {
            let on = self.is_observing == observes;
            rows::icon_segment(id, icon, label, on, holes, cx).on_click(
                cx.listener(move |screen, _, window, cx| screen.observes(observes, window, cx)),
            )
        };
        let modes = (!self.its.looks).then(|| {
            let observe = segment("screen-observe", "eye", "Observe", true, cx);
            let interact = segment("screen-interact", "mouse-pointer-2", "Interact", false, cx);
            rows::segments([observe, interact], cx)
        });
        let map = self.render_map(cx);
        let follows = ui::icon_toggle(
            "screen-follow",
            "locate-fixed",
            "Follow the agent",
            self.is_following(),
            holes,
            cx,
        )
        .on_click(cx.listener(|screen, _, window, cx| screen.keeps(Keeps::Agent, window, cx)));
        let sees_all = ui::icon_toggle(
            "screen-whole",
            "scan",
            "See it all",
            self.sight.keeps == Keeps::All && !self.is_with_the_agent(),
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
            .children(modes)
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
            .children(self.can_follow().then_some(follows))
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

    fn is_with_the_agent(&self) -> bool {
        self.its.looks && {
            let mut buttons = self.its.buttons.iter();
            let its = buttons.find(|button| Some(&button.id) == self.its.follow.as_ref());
            its.is_some_and(|button| button.on)
        }
    }

    fn can_follow(&self) -> bool {
        !self.its.looks || self.its.follow.is_some()
    }

    fn is_following(&self) -> bool {
        match self.its.follow.is_some() {
            true => self.is_with_the_agent(),
            false => self.sight.keeps == Keeps::Agent,
        }
    }

    pub(super) fn keeps(&mut self, keeps: Keeps, window: &mut Window, cx: &mut Context<Self>) {
        self.closes_note(window, cx);
        self.sight.keeps = keeps;
        let button = match keeps {
            Keeps::Agent => self.its.follow.clone(),
            Keeps::All => self.its.whole.clone(),
            Keeps::Still => None,
        };
        if let Some(button) =
            button.filter(|_| !(keeps == Keeps::Agent && self.is_with_the_agent()))
        {
            let choice = None;
            self.does(Input::Press { button, choice }, window, cx);
        }
        self.settles(GLIDES_FOR / 2, cx);
        cx.notify();
    }
}
