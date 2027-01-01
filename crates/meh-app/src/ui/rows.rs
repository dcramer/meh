use crate::{
    motion,
    theme::{AppTheme, look},
    ui::{self, Outlined as _, Ring as _, heading},
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const STAYS_IN_VIEW: Pixels = px(40.);
pub const CORNER: Pixels = ui::corner::POPUP;
pub const TWO_LINES: Pixels = px(48.);
pub const BETWEEN_ROWS: f32 = 1.;
const DIVIDER: Pixels = px(BETWEEN_ROWS);
const INSIDE: Pixels = px(meh_client::corners::Corners::DESKTOP.popup - 1.);
const IN_BRIEF: Pixels = px(62.);
const LOW: Pixels = px(40.);
const SIDES: Pixels = px(16.);
const ABOVE: Pixels = px(10.);
const RING: Pixels = px(1.);

pub type Open = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

struct TwoLines {
    parts: Vec<AnyElement>,
    has_chevron: bool,
}

#[derive(Default)]
pub struct Row {
    name: SharedString,
    detail: SharedString,
    lead: Option<AnyElement>,
    beside: Option<AnyElement>,
    ends: Vec<AnyElement>,
    below: Vec<AnyElement>,
    opens: Option<(ElementId, Open)>,
    is_unfolded: Option<bool>,
    others_open: bool,
    is_a_thing: bool,
    is_refused: bool,
    is_code: bool,
    is_loud: bool,
    title_mono: bool,
    stays_on_one_line: bool,
    is_brief: bool,
    is_low: bool,
    two_lines: Option<TwoLines>,
    arrives: Option<ElementId>,
    focus: Option<FocusHandle>,
    id: Option<ElementId>,
}

impl Row {
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn loud(mut self, is_loud: bool) -> Self {
        self.is_loud = is_loud;
        self
    }

    pub fn title_mono(mut self, title_mono: bool) -> Self {
        self.title_mono = title_mono;
        self
    }

    pub fn code(self, detail: impl Into<SharedString>) -> Self {
        Self {
            is_code: true,
            ..self.detail(detail)
        }
    }

    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    pub fn beside(mut self, sign: Option<impl IntoElement>) -> Self {
        self.beside = sign.map(IntoElement::into_any_element);
        self
    }

    pub fn icon(self, name: &'static str, cx: &App) -> Self {
        let quiet = look(cx).quiet;
        self.lead(ui::icon(name).text_color(quiet))
    }

    pub fn state(mut self, words: impl Into<SharedString>, cx: &App) -> Self {
        let words = words.into();
        if !words.is_empty() {
            let words = ui::quiet(words, cx).flex_none();
            self.ends.push(words.into_any_element());
        }
        self
    }

    pub fn show(mut self, it: impl IntoElement) -> Self {
        self.ends.push(it.into_any_element());
        self
    }

    pub fn show_some(mut self, it: Option<impl IntoElement>) -> Self {
        self.ends.extend(it.map(IntoElement::into_any_element));
        self
    }

    pub fn below(mut self, lines: impl IntoIterator<Item = AnyElement>) -> Self {
        self.below.extend(lines);
        self
    }

    pub fn control(self, control: impl IntoElement) -> Self {
        let keep = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
        self.show(
            div()
                .flex()
                .flex_none()
                .min_w_0()
                .max_w_full()
                .on_mouse_down(MouseButton::Left, keep)
                .child(control),
        )
    }

    pub fn opens(
        mut self,
        id: impl Into<ElementId>,
        open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.opens = Some((id.into(), Box::new(open)));
        self.is_a_thing = true;
        self
    }

    pub fn unfolds(
        mut self,
        id: impl Into<ElementId>,
        is_open: bool,
        turn: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.opens = Some((id.into(), Box::new(turn)));
        self.is_unfolded = Some(is_open);
        self
    }

    pub fn others_open(mut self, others_open: bool) -> Self {
        self.others_open = others_open;
        self
    }

    pub fn a_thing(mut self) -> Self {
        self.is_a_thing = true;
        self
    }

    pub fn plain(mut self) -> Self {
        self.is_a_thing = false;
        self
    }

    pub fn on_one_line(mut self) -> Self {
        self.stays_on_one_line = true;
        self
    }

    pub fn in_brief(self) -> Self {
        Self {
            is_brief: true,
            ..self.on_one_line()
        }
    }

    pub fn two_lines(mut self, who: Div, ends: Vec<AnyElement>, has_chevron: bool) -> Self {
        let parts = std::iter::once(who.into_any_element()).chain(ends);
        self.two_lines = Some(TwoLines {
            parts: parts.collect(),
            has_chevron,
        });
        self
    }

    pub fn in_a_line(self, parts: Div) -> Self {
        Self {
            is_low: true,
            ..self.two_lines(parts, vec![], true)
        }
    }

    pub fn arrives(mut self, id: impl Into<ElementId>) -> Self {
        self.arrives = Some(id.into());
        self
    }

    pub fn focus(mut self, focus: Option<FocusHandle>) -> Self {
        self.focus = focus;
        self
    }

    pub fn refused(mut self, is_refused: bool) -> Self {
        self.is_refused = is_refused;
        self
    }

    pub fn render(self, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let weight = if self.is_a_thing {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        };
        let name = div()
            .text_size(if self.title_mono {
                px(13.)
            } else {
                ui::text::CONTROL
            })
            .when(self.title_mono, |name| name.font_family(crate::theme::MONO))
            .font_weight(weight)
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .when(self.title_mono && self.stays_on_one_line, |name| {
                        name.truncate()
                    })
                    .child(self.name.clone())
                    .children(ui_inspector::room(self.name.clone())),
            )
            .children(self.beside);
        let words = div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(if self.stays_on_one_line { 0. } else { 200. }))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(name)
            .when(!self.detail.is_empty(), |words| {
                let mark = self.is_refused.then(|| {
                    let mark = ui::icon("x").size(px(13.)).mt(px(3.));
                    mark.text_color(look.failed)
                });
                let detail = match self.is_code {
                    true => ui::mono(self.detail).text_color(look.quiet),
                    false => ui::quiet(self.detail, cx),
                };
                let detail = detail.when(self.is_loud, |detail| detail.text_color(look.text));
                let detail = detail.line_height(relative(1.45));
                let detail = detail.when(self.is_brief, |detail| detail.flex_1().truncate());
                words.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(mark)
                        .child(detail.min_w_0()),
                )
            })
            .children(self.below);
        let lead = self.lead.map(|lead| {
            div()
                .flex()
                .flex_none()
                .min_w(px(20.))
                .justify_center()
                .child(lead)
        });
        let ends = if self.is_a_thing && !self.ends.is_empty() {
            let together = div()
                .ml_auto()
                .flex()
                .min_w_0()
                .max_w_full()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_x(px(16.))
                .gap_y(px(8.))
                .children(self.ends);
            vec![together.into_any_element()]
        } else {
            self.ends
        };
        let has_two_lines = self.two_lines.is_some();
        let has_chevron = match &self.two_lines {
            Some(it) => it.has_chevron,
            None => self.opens.is_some(),
        };
        let parts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .when(!self.stays_on_one_line, |parts| parts.flex_wrap())
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(8.))
            .children(lead)
            .child(words)
            .children(ends);
        let parts = match self.two_lines {
            Some(it) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .children(it.parts),
            None => parts,
        };
        let parts = match self.arrives {
            Some(id) => motion::arrive(parts.relative(), id, motion::USUAL, cx),
            None => parts.into_any_element(),
        };
        let row = panel()
            .flex_nowrap()
            .when(self.opens.is_some(), |row| {
                row.px(SIDES - RING).py(ABOVE - RING)
            })
            .map(|row| match (has_two_lines, self.is_a_thing) {
                (true, _) if self.is_low => row.h(LOW).py(px(0.)).gap_x(px(8.)),
                (true, _) => row.h(TWO_LINES).py(px(0.)).gap_x(px(8.)),
                (false, true) if self.is_brief => row.h(IN_BRIEF).py(px(0.)),
                (false, true) => row.min_h(px(60.)),
                (false, false) => row.min_h(px(52.)),
            })
            .child(parts)
            .when(has_chevron || self.others_open, |row| {
                let chevron = match self.is_unfolded {
                    Some(true) => ui::icon("chevron-down").text_color(look.faint),
                    _ => chevron(cx),
                };
                row.child(chevron.when(!has_chevron, Styled::invisible))
            });
        match self.opens {
            None => row.id(self.id.unwrap_or_else(|| self.name.into())),
            Some((id, open)) => row
                .id(id)
                .role(match self.is_unfolded {
                    Some(_) => Role::Button,
                    None => Role::Link,
                })
                .when_some(self.is_unfolded, |row, is| row.aria_expanded(is))
                .named(self.name)
                .relative()
                .tab_index(0)
                .cursor_pointer()
                .hover(|style| style.bg(look.raise_2))
                .ring(look.focus)
                .when_some(self.focus, |row, focus| row.track_focus(&focus))
                .on_click(open),
        }
    }
}

pub fn chevron(cx: &App) -> Svg {
    ui::icon("chevron-right").text_color(look(cx).faint)
}

pub fn panel() -> Div {
    div()
        .w_full()
        .px(SIDES)
        .py(ABOVE)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(8.))
}

#[derive(IntoElement)]
struct Group {
    rows: Vec<AnyElement>,
}

impl RenderOnce for Group {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look(cx);
        let rows = self.rows.into_iter().enumerate().flat_map(|(at, row)| {
            let line = (at > 0).then(|| divider(&look).into_any_element());
            line.into_iter().chain([row])
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(CORNER)
            .outlined(&look)
            .children(rows)
    }
}

pub fn divider(look: &AppTheme) -> Div {
    div().flex_none().h(DIVIDER).w_full().bg(look.line)
}

pub fn group(rows: impl IntoIterator<Item = Stateful<Div>>) -> AnyElement {
    let rows: Vec<_> = rows.into_iter().collect();
    let last = rows.len().saturating_sub(1);
    let rows: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(at, row)| {
            row.when(at == 0, |row| row.rounded_t(INSIDE))
                .when(at == last, |row| row.rounded_b(INSIDE))
                .into_any_element()
        })
        .collect();
    match rows.is_empty() {
        true => div().into_any_element(),
        false => Group { rows }.into_any_element(),
    }
}

pub fn listed(row: Stateful<Div>, at: usize, count: usize, cx: &App) -> Div {
    let look = look(cx);
    let (is_first, is_last) = (at == 0, at + 1 == count);
    let row = row
        .when(is_first, |row| row.rounded_t(INSIDE))
        .when(is_last, |row| row.rounded_b(INSIDE));
    div()
        .w_full()
        .border_x_1()
        .border_t_1()
        .border_color(look.line)
        .when(is_first, |all| all.rounded_t(CORNER))
        .when(is_last, |all| all.rounded_b(CORNER).border_b_1())
        .child(row)
}

pub fn grid(cells: Vec<Div>, columns: usize) -> AnyElement {
    grid_under(vec![], cells, columns)
}

pub fn grid_under(above: Vec<Div>, cells: Vec<Div>, columns: usize) -> AnyElement {
    let has_rows_above = !above.is_empty();
    let has_cells = !cells.is_empty();
    let last_above = above.len().saturating_sub(1);
    let above = above.into_iter().enumerate().map(|(at, row)| {
        row.when(at == 0, |row| row.rounded_t(INSIDE))
            .when(at == last_above && !has_cells, |row| row.rounded_b(INSIDE))
            .into_any_element()
    });
    let all = cells.len();
    let blanks = all.next_multiple_of(columns) - all;
    let blanks = std::iter::repeat_with(div).take(blanks);
    let mut cells = cells.into_iter().chain(blanks).peekable();
    let mut rows = vec![];
    while cells.peek().is_some() {
        rows.push(cells.by_ref().take(columns).collect::<Vec<_>>());
    }
    let lowest = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let cells = row.into_iter().enumerate().map(|(side, cell)| {
            let (is_left, is_right) = (side == 0, side + 1 == columns);
            let (is_highest, is_lowest) = (at == 0 && !has_rows_above, at == lowest);
            cell.flex_1()
                .min_w_0()
                .when(is_highest && is_left, |cell| cell.rounded_tl(INSIDE))
                .when(is_highest && is_right, |cell| cell.rounded_tr(INSIDE))
                .when(is_lowest && is_left, |cell| cell.rounded_bl(INSIDE))
                .when(is_lowest && is_right, |cell| cell.rounded_br(INSIDE))
        });
        Cells(cells.collect()).into_any_element()
    });
    let rows = above.chain(rows).collect();
    Group { rows }.into_any_element()
}

#[derive(IntoElement)]
struct Cells(Vec<Div>);

impl RenderOnce for Cells {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look(cx);
        let cells = self.0.into_iter().enumerate().flat_map(|(side, cell)| {
            let line = (side > 0).then(|| div().flex_none().w(DIVIDER).bg(look.line));
            line.into_iter().chain([cell])
        });
        div().flex().w_full().children(cells)
    }
}

pub fn section(
    title: impl Into<SharedString>,
    rows: impl IntoIterator<Item = Stateful<Div>>,
) -> AnyElement {
    section_with(title, div(), rows)
}

pub fn section_with(
    title: impl Into<SharedString>,
    beside: impl IntoElement,
    rows: impl IntoIterator<Item = Stateful<Div>>,
) -> AnyElement {
    section_of(title, beside, group(rows))
}

pub fn section_of(
    title: impl Into<SharedString>,
    beside: impl IntoElement,
    content: impl IntoElement,
) -> AnyElement {
    let title = div()
        .text_size(ui::text::BODY)
        .line_height(relative(1.3))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.into());
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .min_h(px(28.))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(title)
                .child(beside),
        )
        .child(content)
        .into_any_element()
}

#[derive(Default)]
pub struct Head {
    trail: Vec<AnyElement>,
    title: SharedString,
    lead: Option<AnyElement>,
    beside: Option<AnyElement>,
    about: Option<AnyElement>,
    actions: Vec<AnyElement>,
}

impl Head {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn trail(mut self, trail: impl IntoIterator<Item = AnyElement>) -> Self {
        self.trail.extend(trail);
        self
    }

    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    pub fn beside(mut self, sign: Option<impl IntoElement>) -> Self {
        self.beside = sign.map(IntoElement::into_any_element);
        self
    }

    pub fn about(mut self, about: impl IntoElement) -> Self {
        self.about = Some(about.into_any_element());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn render(self) -> AnyElement {
        let title = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .children(self.lead)
            .child(heading(self.title).min_w_0())
            .children(self.beside);
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.))
            .gap_y(px(4.))
            .children(self.trail)
            .child(title);
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_x(px(16.))
            .gap_y(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(title)
                    .children(self.about),
            )
            .children(self.actions)
            .into_any_element()
    }
}

pub fn scrolls_by_page(list: &ListState, event: &KeyDownEvent) -> bool {
    let page = list.viewport_bounds().size.height - STAYS_IN_VIEW;
    let by = match event.keystroke.key.as_str() {
        "pagedown" => page,
        "pageup" => -page,
        _ => return false,
    };
    list.scroll_by(by);
    true
}

pub fn needs_you(cx: &App) -> Div {
    let dot = div().flex_none().size(px(8.)).rounded_full();
    dot.bg(look(cx).needs_you)
}

pub fn failed(words: impl Into<SharedString>, cx: &App) -> Row {
    let mark = ui::icon("x").text_color(look(cx).failed);
    Row::new(words).lead(mark)
}
