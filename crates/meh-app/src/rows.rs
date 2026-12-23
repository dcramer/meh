use crate::{
    groups::{Grouped, waits_for_a_project},
    look::look,
    motion,
    names::{self, Named as _},
    shell::Shell,
    ui::{self, Holes, Ring as _, done, heading},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const FIELD: Pixels = px(300.);
const STAYS_IN_VIEW: Pixels = px(40.);
pub const CORNER: Pixels = px(10.);
pub const TWO_LINES: Pixels = px(48.);
pub const BETWEEN_ROWS: f32 = 2.;
const IN_BRIEF: Pixels = px(62.);
const LOW: Pixels = px(40.);
const SLIM: Pixels = px(44.);
const SLIM_LINE: Pixels = px(24.);
const SLIM_NAME: Pixels = px(176.);
const SLIMMEST_DETAIL: Pixels = px(160.);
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
    is_slim: bool,
    is_code: bool,
    is_loud: bool,
    stays_on_one_line: bool,
    is_brief: bool,
    is_low: bool,
    two_lines: Option<TwoLines>,
    arrives: Option<ElementId>,
    focus: Option<FocusHandle>,
    id: Option<ElementId>,
}

impl Row {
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

    pub fn slim(self) -> Self {
        Self {
            is_slim: true,
            ..self.on_one_line()
        }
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
            .text_size(ui::CONTROL)
            .font_weight(weight)
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().min_w_0().child(self.name.clone()))
            .children(self.beside);
        let words = div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(if self.stays_on_one_line { 0. } else { 200. }))
            .min_w_0()
            .flex()
            .map(|words| match self.is_slim {
                true => words
                    .h(SLIM_LINE)
                    .flex_wrap()
                    .overflow_hidden()
                    .items_center()
                    .gap_x(px(16.))
                    .child(name.w(SLIM_NAME).flex_none()),
                false => words.flex_col().gap(px(1.)).child(name),
            })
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
                let detail = detail.when(self.is_brief || self.is_slim, |detail| {
                    detail.flex_1().truncate()
                });
                words.child(
                    div()
                        .when(self.is_slim, |detail| {
                            detail.flex_1().min_w(SLIMMEST_DETAIL)
                        })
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
        let row = panel(cx)
            .flex_nowrap()
            .when(self.opens.is_some(), |row| {
                row.px(SIDES - RING).py(ABOVE - RING)
            })
            .map(|row| match (has_two_lines, self.is_a_thing) {
                (true, _) if self.is_low => row.h(LOW).py(px(0.)).gap_x(px(8.)),
                (true, _) => row.h(TWO_LINES).py(px(0.)).gap_x(px(8.)),
                (false, true) if self.is_slim => row.h(SLIM).py(px(0.)),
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

pub fn panel(cx: &App) -> Div {
    div()
        .w_full()
        .bg(look(cx).panel)
        .px(SIDES)
        .py(ABOVE)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(16.))
        .gap_y(px(8.))
}

pub fn group(rows: impl IntoIterator<Item = Stateful<Div>>) -> AnyElement {
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows = match rows.pop() {
        None => return div().into_any_element(),
        Some(last) => rows.into_iter().chain([last.rounded_b(CORNER)]).collect(),
    };
    let first = rows.remove(0).rounded_t(CORNER);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(BETWEEN_ROWS))
        .child(first)
        .children(rows)
        .into_any_element()
}

pub fn grid(cells: Vec<Div>, columns: usize) -> AnyElement {
    let all = cells.len();
    let blanks = all.next_multiple_of(columns) - all;
    let blanks = std::iter::repeat_with(div).take(blanks);
    let mut cells = cells.into_iter().chain(blanks).peekable();
    let mut rows = vec![];
    while cells.peek().is_some() {
        rows.push(cells.by_ref().take(columns).collect::<Vec<_>>());
    }
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let row = row.into_iter().enumerate().map(|(side, cell)| {
            let here = at * columns + side;
            let is_left = side == 0;
            let is_right = side + 1 == columns || here + 1 == all;
            let is_lowest = here + columns >= all;
            cell.flex_1()
                .min_w_0()
                .when(at == 0 && is_left, |cell| cell.rounded_tl(CORNER))
                .when(at == 0 && is_right, |cell| cell.rounded_tr(CORNER))
                .when(is_lowest && is_left, |cell| cell.rounded_bl(CORNER))
                .when(is_lowest && is_right, |cell| cell.rounded_br(CORNER))
        });
        div().flex().gap(px(2.)).children(row)
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .children(rows)
        .into_any_element()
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
        .text_size(px(15.))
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

pub fn segments(choices: impl IntoIterator<Item = Stateful<Div>>, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(8.))
        .bg(if look.dark { look.deep } else { look.raise_2 })
        .children(choices)
}

pub fn chosen_segment(cx: &App) -> Rgba {
    let look = look(cx);
    if look.dark { look.raise_3 } else { look.ink }
}

pub fn segment(
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let words = words.into();
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_selected(on)
        .named(words.clone())
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .h(px(26.))
        .px(px(11.))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
        .cursor_pointer()
        .text_color(if on { look.text } else { look.quiet })
        .when(on, |it| it.bg(chosen_segment(cx)))
        .hover(|style| style.text_color(look.text))
        .ring(look.focus)
        .child(ui::steady(words, on))
}

pub fn icon_segment(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    on: bool,
    holes: &Holes,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let tone = if on { look.text } else { look.quiet };
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_selected(on)
        .named(label)
        .tab_index(0)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.))
        .h(px(26.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(on, |it| it.bg(chosen_segment(cx)))
        .when(!on, |it| it.hover(|style| style.bg(look.hover)))
        .ring(look.focus)
        .tooltip(ui::tip(label, holes))
        .child(ui::icon(icon).text_color(tone))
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

impl Shell {
    pub fn group_select(
        &self,
        it: Grouped,
        none: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let now = it.group(&self.hub.read(cx).index.state);
        let label = format!("Group: {}", now.as_deref().unwrap_or("None"));
        let words = now.unwrap_or_else(|| none.to_owned());
        ui::select("group", None, words, &self.spots, cx)
            .aria_label(label)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("group");
                shell.show_group_menu(it, at, window, cx)
            }))
    }

    pub fn group_row(&self, it: Grouped, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.hub.read(cx).index.state;
        let now = it.group(state);
        let alone = waits_for_a_project(it, now.as_ref(), state).unwrap_or_default();
        let pick = self.group_select(it, "None", cx);
        Row::new("Group").detail(alone).control(pick).render(cx)
    }

    pub fn field_row(
        &self,
        row: Row,
        key: Option<&str>,
        input: ui::Field,
        is_code: bool,
        window: &Window,
        cx: &App,
    ) -> Row {
        let name = row.name.clone();
        let input = input.aria_label(name.clone());
        let input = if is_code { input.code() } else { input };
        let note = key.and_then(|key| self.field_note(key, window, cx));
        let field = names::field(name, input).w(FIELD).max_w_full();
        row.show_some(note).control(field)
    }

    pub fn field_note(&self, key: &str, window: &Window, cx: &App) -> Option<Div> {
        let note = match self.fields.standing(key, window, cx)? {
            Standing::Saved => done("Saved", cx),
            Standing::Unsaved => ui::quiet("Press Enter to save", cx).into_any_element(),
        };
        Some(div().flex_none().text_size(ui::CONTROL).child(note))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Unsaved,
    Saved,
}
