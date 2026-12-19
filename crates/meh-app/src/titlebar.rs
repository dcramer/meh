use crate::{engraving::Sky, look::look, names::Named as _, shell::GAP, ui};
use gpui_kit::component::GlobalState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_desktop::wsl;

pub const HEADER: f32 = 48.;
const GROUND: f32 = 28.;
const EACH: f32 = 34.;
const TO_THE_CORNER: f32 = 15.;
const BEFORE_THEM: f32 = 8.;
const ROOM: Pixels = px(BEFORE_THEM + EACH * 3. + TO_THE_CORNER - GAP);
const POINTED_AT: f32 = 0.14;

pub fn is_ours(window: &Window) -> bool {
    wsl::is_here() && !window.is_fullscreen()
}

pub fn room_for_buttons(window: &Window, usual: Pixels) -> Pixels {
    if is_ours(window) { ROOM } else { usual }
}

pub fn above_setup(window: &Window) -> Pixels {
    if cfg!(target_os = "macos") || is_ours(window) {
        px(GAP)
    } else {
        px(0.)
    }
}

pub fn drag_strip(window: &Window) -> Option<Div> {
    is_ours(window).then(|| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(GAP + HEADER))
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx);
            })
    })
}

pub fn render_buttons(on: Option<Sky>, window: &Window, cx: &App) -> Option<AnyElement> {
    if !is_ours(window) {
        return None;
    }
    let (size, icon) = if window.is_maximized() {
        ("Restore", "window-restore")
    } else {
        ("Maximize", "window-maximize")
    };
    let all = [
        ("Minimize", "window-minimize", WindowControlArea::Min),
        (size, icon, WindowControlArea::Max),
        ("Close", "window-close", WindowControlArea::Close),
    ];
    let all = all.map(|(name, icon, does)| button(name, icon, does, on, cx));
    let all = div().absolute().top_0().right_0().flex().children(all);
    Some(deferred(all).with_priority(50).into_any_element())
}

fn button(
    name: &'static str,
    icon: &'static str,
    does: WindowControlArea,
    on: Option<Sky>,
    cx: &App,
) -> impl IntoElement {
    let look = look(cx);
    let is_last = does == WindowControlArea::Close;
    let (ink, ground) = match on {
        Some(sky) => (
            sky.ink,
            Rgba {
                a: POINTED_AT,
                ..sky.ink
            },
        ),
        None => (look.quiet, look.raise_2),
    };
    let id = SharedString::from(format!("window-{name}"));
    div()
        .id(id.clone())
        .group(id.clone())
        .role(Role::Button)
        .named(name)
        .occlude()
        .window_control_area(does)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(GAP + HEADER))
        .pt(px(GAP))
        .w(px(EACH))
        .when(is_last, |last| {
            last.w(px(EACH + TO_THE_CORNER)).pr(px(TO_THE_CORNER))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(GROUND))
                .rounded(px(6.))
                .group_hover(id, |button| button.bg(ground))
                .child(ui::icon(icon).size(px(14.)).text_color(ink)),
        )
}
