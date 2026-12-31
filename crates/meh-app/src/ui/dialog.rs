use crate::{
    SubmitDialog,
    theme::look,
    titlebar::{self, Grip},
    ui::{self, Holes},
};
use gpui_kit::{
    component::{
        FocusTrapElement as _,
        scroll::{Scrollbar, ScrollbarMode},
    },
    prelude::FluentBuilder as _,
    *,
};

pub const SIDES: Pixels = px(20.);
const ABOVE: Pixels = px(120.);
const AROUND: Pixels = px(24.);
const NARROWEST: Pixels = px(280.);
const MOST_TROUBLE: Pixels = px(66.);
const CORNER: Pixels = ui::corner::POPUP;
const TITLE: Pixels = ui::text::DIALOG_TITLE;
const SCROLL_BAR: Pixels = px(5.);
const HINT: Pixels = px(20.);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogSize {
    Question,
    Form,
    Steps,
    Reader,
}

impl DialogSize {
    fn width(self) -> Pixels {
        match self {
            Self::Question => px(400.),
            Self::Form | Self::Steps => px(520.),
            Self::Reader => px(980.),
        }
    }

    fn top(self, window: Pixels) -> Pixels {
        match self {
            Self::Reader => px(48.).min(window * 0.06),
            _ => ABOVE.min(window * 0.14),
        }
    }

    fn place(self, window: Size<Pixels>) -> Place {
        let top = self.top(window.height);
        let tallest = (window.height - top - AROUND).max(px(0.));
        let (height, tallest) = match self {
            Self::Question | Self::Form => (None, tallest.min(px(720.))),
            Self::Steps => (Some(px(540.).min(tallest)), tallest),
            Self::Reader => (Some(px(900.).min(tallest)), tallest),
        };
        Place {
            top,
            width: self
                .width()
                .min((window.width - AROUND * 2.).max(NARROWEST)),
            height,
            tallest,
        }
    }
}

struct Place {
    top: Pixels,
    width: Pixels,
    height: Option<Pixels>,
    tallest: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Plain,
    Caution,
    Danger,
}

pub fn badge(icon_name: &str, tone: BadgeTone, cx: &App) -> Div {
    let look = look(cx);
    let (bg, fg) = match tone {
        BadgeTone::Plain => (look.raise, look.text),
        BadgeTone::Caution => (look.ink.blend(look.needs_you.opacity(0.14)), look.needs_you),
        BadgeTone::Danger => (look.ink.blend(look.failed.opacity(0.14)), look.failed),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .mt(px(1.))
        .rounded(ui::corner::CARD)
        .bg(bg)
        .child(ui::icon(icon_name).size(px(16.)).text_color(fg))
}

pub fn title(words: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .text_size(TITLE)
        .line_height(px(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(words)
}

pub fn subtitle(words: impl Into<SharedString>, cx: &App) -> Div {
    ui::quiet(words, cx)
        .text_size(ui::text::LABEL)
        .line_height(px(19.))
}

pub struct Header {
    title: AnyElement,
    badge: Option<Div>,
    subtitle: Option<AnyElement>,
    below: Vec<AnyElement>,
    ends: Vec<AnyElement>,
}

impl Header {
    pub fn new(title: impl IntoElement) -> Self {
        Self {
            title: title.into_any_element(),
            badge: None,
            subtitle: None,
            below: vec![],
            ends: vec![],
        }
    }

    pub fn badge(mut self, badge: Option<Div>) -> Self {
        self.badge = badge;
        self
    }

    pub fn subtitle(mut self, subtitle: Option<impl IntoElement>) -> Self {
        self.subtitle = subtitle.map(IntoElement::into_any_element);
        self
    }

    pub fn below(mut self, below: impl IntoIterator<Item = Div>) -> Self {
        let below = below.into_iter().map(IntoElement::into_any_element);
        self.below.extend(below);
        self
    }

    pub fn end(mut self, end: Option<impl IntoElement>) -> Self {
        self.ends.extend(end.map(IntoElement::into_any_element));
        self
    }

    fn render(self) -> Div {
        let words = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .gap(px(2.))
            .child(self.title)
            .children(self.subtitle);
        let ends = (!self.ends.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .min_h(px(28.))
                .mt(px(-3.))
                .children(self.ends)
        });
        let row = div()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(12.))
            .children(self.badge)
            .child(words)
            .children(ends);
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(10.))
            .px(SIDES)
            .pt(px(18.))
            .pb(px(14.))
            .child(row)
            .children(self.below)
    }
}

pub fn footer(apart: Option<AnyElement>, buttons: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .child(div().flex().flex_1().min_w_0().children(apart))
        .children(buttons)
}

type OnSubmit = Box<dyn Fn(&SubmitDialog, &mut Window, &mut App)>;
type OnLeave = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

pub struct DialogFrame {
    id: &'static str,
    name: SharedString,
    size: DialogSize,
    header: Header,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
    takes_lists: bool,
    on_submit: Option<OnSubmit>,
    on_leave: Option<OnLeave>,
    grip: Option<Grip>,
}

impl DialogFrame {
    pub fn new(
        id: &'static str,
        name: impl Into<SharedString>,
        size: DialogSize,
        header: Header,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            size,
            header,
            body: vec![],
            footer: None,
            takes_lists: false,
            on_submit: None,
            on_leave: None,
            grip: None,
        }
    }

    pub fn body(mut self, body: impl IntoIterator<Item = AnyElement>) -> Self {
        self.body.extend(body);
        self
    }

    pub fn footer(mut self, footer: Option<impl IntoElement>) -> Self {
        self.footer = footer.map(IntoElement::into_any_element);
        self
    }

    pub fn takes_list_keys(mut self) -> Self {
        self.takes_lists = true;
        self
    }

    pub fn on_submit(
        mut self,
        submit: impl Fn(&SubmitDialog, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_submit = Some(Box::new(submit));
        self
    }

    pub fn on_leave(
        mut self,
        leave: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_leave = Some(Box::new(leave));
        self
    }

    pub fn moves_window(mut self, grip: &Grip) -> Self {
        self.grip = Some(grip.clone());
        self
    }

    pub fn render(
        self,
        focus: &FocusHandle,
        opened: Option<ElementId>,
        holes: &Holes,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let look = look(cx);
        let place = self.size.place(window.viewport_size());
        let under_the_body = look.pop.blend(look.ink.opacity(0.45));
        let has_footer = self.footer.is_some();
        let body = (!self.body.is_empty()).then(|| {
            div()
                .flex()
                .flex_grow(1.)
                .min_h_0()
                .flex_col()
                .gap(px(10.))
                .px(SIDES)
                .pt(px(2.))
                .pb(if has_footer { px(16.) } else { px(20.) })
                .children(self.body)
        });
        let footer = self.footer.map(|footer| {
            div()
                .flex_none()
                .mt_auto()
                .px(SIDES)
                .py(px(12.))
                .bg(under_the_body)
                .rounded_b(CORNER)
                .child(footer)
        });
        let context = if self.takes_lists {
            "List Dialog"
        } else {
            "Dialog"
        };
        let box_ = ui::popup(cx)
            .focus_trap(self.id, focus)
            .key_context(context)
            .role(Role::Dialog)
            .aria_label(self.name)
            .when_some(self.on_submit, |box_, submit| box_.on_action(submit))
            .w(place.width)
            .max_h(place.tallest)
            .when_some(place.height, |box_, height| box_.h(height))
            .p_0()
            .border_0()
            .rounded(CORNER)
            .overflow_hidden()
            .child(self.header.render())
            .children(body)
            .children(footer)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let box_ = match opened {
            Some(opened) => ui::float(box_, opened, holes, cx),
            None => ui::still(box_, holes),
        };
        let strip = self.grip.as_ref();
        let strip = strip.and_then(|grip| titlebar::drag_strip(grip, window));
        ui::shade(cx)
            .flex()
            .justify_center()
            .items_start()
            .pt(place.top)
            .children(strip.map(Div::occlude))
            .when_some(self.on_leave, |shade, leave| {
                shade.on_mouse_down(MouseButton::Left, leave)
            })
            .child(box_)
            .into_any_element()
    }
}

pub fn trouble(why: &str, cx: &App) -> impl IntoElement + use<> {
    div()
        .id("dialog-trouble")
        .flex_none()
        .max_h(MOST_TROUBLE)
        .overflow_y_scroll()
        .child(ui::trouble_line(why, cx))
}

fn next_page(offset: Pixels, max_offset: Pixels, visible: Pixels) -> Pixels {
    let step = (visible - HINT * 2.).max(HINT);
    (offset - step).max(-max_offset)
}

fn more_below(scroll: &ScrollHandle, cx: &App) -> Div {
    let scroll = scroll.clone();
    let text = look(cx).text;
    let ground = look(cx).pop;
    let fade = linear_gradient(
        180.,
        linear_color_stop(ground.opacity(0.), 0.),
        linear_color_stop(ground, 1.),
    );
    let words = ui::clickable(div().id("more-below"), "More below")
        .role(Role::Button)
        .block_mouse_except_scroll()
        .on_click(move |_, window, _| {
            let now = scroll.offset();
            let visible = scroll.bounds().size.height;
            let y = next_page(now.y, scroll.max_offset().y, visible);
            scroll.set_offset(point(now.x, y));
            window.refresh();
        })
        .hover(move |style| style.text_color(text))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(HINT)
        .bg(ground)
        .text_size(ui::text::NOTE)
        .text_color(look(cx).quiet)
        .child(
            ui::icon("chevron-down")
                .size(px(13.))
                .text_color(look(cx).quiet),
        )
        .child("More below");
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_end()
        .child(div().h(HINT).bg(fade))
        .child(words)
}

pub fn scrolls(
    id: &'static str,
    gap: Pixels,
    body: Vec<AnyElement>,
    scroll: &ScrollHandle,
    cx: &App,
) -> Div {
    let gutter = px(14.);
    let body = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(gap)
        .flex_grow(1.)
        .min_h_0()
        .mr(-gutter)
        .pr(gutter)
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(body);
    let bar = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(-gutter)
        .w(SCROLL_BAR)
        .child(scroll_bar(scroll));
    let (scroll, more) = (scroll.clone(), more_below(scroll, cx));
    let hint = canvas(
        move |bounds, window, cx| {
            let hidden = scroll.max_offset().y + scroll.offset().y;
            (hidden > px(1.)).then(|| {
                let mut more = more.into_any_element();
                more.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                more
            })
        },
        |_, more, window, cx| {
            if let Some(mut more) = more {
                more.paint(window, cx);
            }
        },
    );
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_grow(1.)
        .min_h_0()
        .child(body)
        .child(hint.absolute().inset_0())
        .child(bar)
}

pub fn scroll_bar(scroll: &ScrollHandle) -> impl IntoElement + use<> {
    Scrollbar::vertical(scroll)
        .mode(ScrollbarMode::Always)
        .styles(|styles| {
            styles
                .track(|track| track.width(SCROLL_BAR))
                .thumb(|thumb| thumb.width(px(3.)).inset(px(1.)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const ALL: [DialogSize; 4] = [
        DialogSize::Question,
        DialogSize::Form,
        DialogSize::Steps,
        DialogSize::Reader,
    ];

    #[test]
    fn more_below_goes_on_by_a_page_and_stops_at_the_end() {
        assert_eq!(next_page(px(0.), px(900.), px(400.)), px(-360.));
        assert_eq!(next_page(px(-800.), px(900.), px(400.)), px(-900.));
        assert_eq!(next_page(px(0.), px(900.), px(30.)), px(-20.));
    }

    #[test]
    fn it_stays_inside_any_window() {
        for window in [
            size(px(700.), px(560.)),
            size(px(1280.), px(860.)),
            size(px(420.), px(300.)),
        ] {
            for its in ALL {
                let place = its.place(window);
                assert!(place.width < window.width);
                assert!(place.top + place.tallest < window.height);
                assert!(place.height.is_none_or(|height| height <= place.tallest));
            }
        }
    }
}
