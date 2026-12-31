use super::{
    Holes,
    dialog::{DialogSize, SIDES},
    pressable_row, quiet,
    rows::{BETWEEN_ROWS, CORNER, Open, grid_under},
    text, tip, width_of,
};
use crate::theme::look;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const COLUMNS: usize = 2;
const HEIGHT: Pixels = px(56.);
const LINE: Pixels = px(20.);
const LOGO: Pixels = px(18.);
const BESIDE_LOGO: Pixels = px(12.);
const PADDING: Pixels = px(14.);

pub struct Tile {
    id: ElementId,
    icon: SharedString,
    name: SharedString,
    detail: SharedString,
    is_wide: bool,
    open: Open,
}

impl Tile {
    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        name: impl Into<SharedString>,
        open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            name: name.into(),
            detail: SharedString::default(),
            is_wide: false,
            open: Box::new(open),
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn wide(mut self, is_wide: bool) -> Self {
        self.is_wide = is_wide;
        self
    }

    fn cut_off(&self, room: f32, window: &Window) -> Option<String> {
        let is_wider = |words: &str, weight| width_of(words, text::CONTROL, weight, window) > room;
        let is_cut_off = is_wider(&self.name, FontWeight::SEMIBOLD)
            || is_wider(&self.detail, FontWeight::NORMAL);
        let lines = [&self.name, &self.detail].into_iter();
        let lines: Vec<_> = lines.filter(|line| !line.is_empty()).cloned().collect();
        is_cut_off.then(|| lines.join("\n"))
    }

    fn render(self, room: f32, holes: &Holes, window: &Window, cx: &App) -> Div {
        let look = look(cx);
        let in_full = self.cut_off(room, window);
        let name = div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.name.clone());
        let detail = (!self.detail.is_empty()).then(|| quiet(self.detail, cx).truncate());
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .line_height(LINE)
            .child(name)
            .children(detail);
        let logo = super::icon(&self.icon).size(LOGO).text_color(look.text);
        let tile = div()
            .id(self.id)
            .relative()
            .size_full()
            .min_h(HEIGHT)
            .px(PADDING)
            .flex()
            .items_center()
            .gap(BESIDE_LOGO)
            .map(|tile| pressable_row(tile, self.name, &look))
            .role(Role::Link)
            .when_some(in_full, |tile, words| tile.tooltip(tip(words, holes)))
            .child(logo)
            .child(words)
            .on_click(self.open);
        div().bg(look.panel).overflow_hidden().child(tile)
    }
}

pub fn tiles(all: Vec<Tile>, holes: &Holes, window: &Window, cx: &App) -> AnyElement {
    let whole = DialogSize::Steps.width_in(window.viewport_size()) - SIDES * 2.;
    let columns = COLUMNS as f32;
    let column = (whole - px(BETWEEN_ROWS) * (columns - 1.)) / columns;
    let around_words = PADDING * 2. + LOGO + BESIDE_LOGO;
    let draw = |tile: Tile, width: Pixels| {
        let room = f32::from(width - around_words);
        tile.render(room, holes, window, cx)
    };
    let (wide, narrow): (Vec<_>, Vec<_>) = all.into_iter().partition(|tile| tile.is_wide);
    let (has_wide, has_narrow, last) = (!wide.is_empty(), !narrow.is_empty(), wide.len());
    let wide = wide.into_iter().enumerate().map(|(at, tile)| {
        draw(tile, whole)
            .when(at == 0, |tile| tile.rounded_t(CORNER))
            .when(at + 1 == last && !has_narrow, |tile| tile.rounded_b(CORNER))
    });
    let narrow = narrow.into_iter().map(|tile| draw(tile, column)).collect();
    div()
        .w_full()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(BETWEEN_ROWS))
        .children(wide)
        .when(has_narrow, |all| {
            all.child(grid_under(has_wide, narrow, COLUMNS))
        })
        .into_any_element()
}
