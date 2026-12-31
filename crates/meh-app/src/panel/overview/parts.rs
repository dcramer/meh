use super::super::layout::SECTION_GAP;
use crate::{
    theme::look,
    ui::{self, Compact as _, Weight},
    ui_inspector::room,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_proto::thread::State;

const HEADER_HEIGHT: f32 = 16.;
const HEADER_TO_CONTENT: f32 = 8.;
const MARK_COLUMN: f32 = 16.;
const MARK_GAP: f32 = 12.;
const TRAILING_SLOT: f32 = 24.;
const LINE: f32 = 20.;
const DOT: f32 = 7.;
const RING: f32 = 1.;
const TOOL_GAP: f32 = 8.;
const LEAST_TOOL: f32 = 110.;
const AROUND_TOOL_NAME: f32 = 14. + 6. + 2. * 12.;
const NEWS_BESIDE_NAME: f32 = 6. + DOT;

pub(super) const CARD_SIDES: f32 = 12.;
pub(super) const CARD_PADDING: Pixels = px(CARD_SIDES - RING);

pub(super) fn dot(colour: Rgba) -> Div {
    ui::dot(colour).size(px(DOT)).flex_none()
}

pub(in crate::panel) fn section_header(
    title: impl Into<SharedString>,
    count: Option<usize>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let title = title.into();
    div()
        .relative()
        .children(room(title.clone()))
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(HEADER_HEIGHT))
        .child(
            ui::label(title, cx)
                .flex_none()
                .line_height(px(HEADER_HEIGHT)),
        )
        .children(count.map(|count| {
            ui::row_note(count.to_string(), &look(cx))
                .line_height(px(HEADER_HEIGHT))
                .font_features(ui::even_digits())
        }))
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .children(actions),
        )
}

pub(in crate::panel) fn section_action(
    id: impl Into<ElementId>,
    says: String,
    is_new: bool,
    cx: &App,
) -> Stateful<Div> {
    section_toggle(id, says, is_new, cx).child(
        ui::icon("chevron-right")
            .size(px(12.))
            .text_color(look(cx).faint),
    )
}

pub(super) fn section_toggle(
    id: impl Into<ElementId>,
    says: String,
    is_new: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    ui::button(id, says, Weight::Quiet, cx)
        .compact_hangs_right()
        .my(px(-4.))
        .text_color(look.quiet)
        .when(is_new, |action| action.child(dot(look.news)))
}

pub(in crate::panel) struct OverviewSection {
    title: SharedString,
    count: Option<usize>,
    actions: Vec<AnyElement>,
    content: Option<AnyElement>,
}

impl OverviewSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            count: None,
            actions: vec![],
            content: None,
        }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn action(mut self, action: Option<AnyElement>) -> Self {
        self.actions.extend(action);
        self
    }

    pub fn rows(mut self, rows: Vec<AnyElement>) -> Self {
        let has_some = !rows.is_empty();
        self.content = has_some.then(|| list(rows).into_any_element());
        self
    }

    pub fn card(mut self, rows: Vec<Stateful<Div>>, cx: &App) -> Self {
        let has_some = !rows.is_empty();
        self.content = has_some.then(|| overview_card(rows, cx).into_any_element());
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(HEADER_TO_CONTENT))
            .child(section_header(self.title, self.count, self.actions, cx))
            .children(self.content)
            .into_any_element()
    }
}

fn list(rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .mx(px(-ui::LIST_ROW_SIDES))
        .children(rows)
}

pub(super) fn sections(items: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().flex_col().gap(px(SECTION_GAP)).children(items)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CardRowCorners {
    top: bool,
    bottom: bool,
}

impl CardRowCorners {
    fn for_index(index: usize, count: usize) -> Self {
        Self {
            top: index == 0,
            bottom: index + 1 == count,
        }
    }

    fn apply<E: Styled>(self, el: E) -> E {
        let mut el = el.rounded_none();
        if self.top {
            el = el.rounded_t(ui::corner::CARD);
        }
        if self.bottom {
            el = el.rounded_b(ui::corner::CARD);
        }
        el
    }
}

pub(super) fn overview_card(rows: Vec<Stateful<Div>>, cx: &App) -> Div {
    let look = look(cx);
    let count = rows.len();
    let rows = rows.into_iter().enumerate().flat_map(|(at, row)| {
        let divider = (at > 0).then(|| {
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(CARD_SIDES))
                .bg(look.line)
                .into_any_element()
        });
        let row = CardRowCorners::for_index(at, count).apply(row);
        divider.into_iter().chain([row.into_any_element()])
    });
    div()
        .flex()
        .flex_col()
        .rounded(ui::corner::CARD)
        .bg(look.ink)
        .children(rows)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::panel) enum Tone {
    Usual,
    Quiet,
    Faint,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Column,
    Tile,
}

pub(in crate::panel) struct OverviewRow {
    id: ElementId,
    name: SharedString,
    says: SharedString,
    mark: Option<AnyElement>,
    mark_is: Mark,
    tone: Tone,
    detail: Option<String>,
    beside_name: Vec<AnyElement>,
    lines: Vec<AnyElement>,
    notes: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    is_in_card: bool,
    has_action_slot: bool,
}

impl OverviewRow {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        Self {
            id: id.into(),
            says: name.clone(),
            name,
            mark: None,
            mark_is: Mark::Column,
            tone: Tone::Usual,
            detail: None,
            beside_name: vec![],
            lines: vec![],
            notes: vec![],
            actions: vec![],
            is_in_card: false,
            has_action_slot: true,
        }
    }

    pub fn says(mut self, says: impl Into<SharedString>) -> Self {
        self.says = says.into();
        self
    }

    pub fn mark(mut self, mark: impl IntoElement) -> Self {
        self.mark = Some(mark.into_any_element());
        self
    }

    pub fn icon(self, name: &str, cx: &App) -> Self {
        let look = look(cx);
        let icon = ui::icon(name).text_color(look.quiet);
        self.mark(icon)
    }

    pub fn tile(mut self, name: &str, cx: &App) -> Self {
        let look = look(cx);
        self.mark_is = Mark::Tile;
        self.mark = Some(
            div()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(ui::corner::CONTROL)
                .bg(look.raise)
                .child(ui::icon(name).text_color(match self.tone {
                    Tone::Faint => look.faint,
                    Tone::Usual | Tone::Quiet => look.text,
                }))
                .into_any_element(),
        );
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into()).filter(|it| !it.is_empty());
        self
    }

    pub fn beside_name(mut self, it: Option<impl IntoElement>) -> Self {
        self.beside_name
            .extend(it.map(IntoElement::into_any_element));
        self
    }

    pub fn line(self, words: impl Into<SharedString>, cx: &App) -> Self {
        let words = words.into();
        if words.is_empty() {
            return self;
        }
        let colour = match self.tone {
            Tone::Faint => look(cx).faint,
            Tone::Usual | Tone::Quiet => look(cx).quiet,
        };
        let line = div()
            .truncate()
            .text_size(ui::text::NOTE)
            .line_height(px(18.))
            .text_color(colour)
            .child(words);
        self.below(line)
    }

    pub fn below(mut self, it: impl IntoElement) -> Self {
        self.lines.push(it.into_any_element());
        self
    }

    pub fn note(self, words: String, cx: &App) -> Self {
        if words.is_empty() {
            return self;
        }
        let words = ui::row_note(words, &look(cx)).font_features(ui::even_digits());
        self.meta(Some(words))
    }

    pub fn meta(mut self, it: Option<impl IntoElement>) -> Self {
        self.notes.extend(it.map(IntoElement::into_any_element));
        self
    }

    pub fn action(mut self, action: Option<Stateful<Div>>) -> Self {
        self.actions.extend(action.map(|action| {
            action
                .size(px(TRAILING_SLOT))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .into_any_element()
        }));
        self
    }

    pub fn without_actions(mut self) -> Self {
        self.has_action_slot = false;
        self
    }

    pub fn in_card(mut self) -> Self {
        self.is_in_card = true;
        self
    }

    pub fn pressable(self, cx: &App) -> Stateful<Div> {
        let says = self.says.clone();
        let row = self.still(cx);
        ui::pressable_row(row, says, &look(cx))
    }

    pub fn still(self, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let is_tile = self.mark_is == Mark::Tile;
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .when(!is_tile, |mark| mark.w(px(MARK_COLUMN)).h(px(LINE)))
            .children(self.mark);
        let name = div()
            .min_w_0()
            .truncate()
            .when(self.tone != Tone::Quiet, |name| {
                name.font_weight(FontWeight::MEDIUM)
            })
            .text_color(match self.tone {
                Tone::Usual => look.text,
                Tone::Quiet => look.quiet,
                Tone::Faint => look.faint,
            })
            .when(self.detail.is_some(), |name| {
                name.flex_none().max_w(relative(0.6))
            })
            .child(self.name);
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(name)
            .children(self.beside_name)
            .children(self.detail.map(|detail| ui::row_detail(detail, &look)));
        let words = div().flex_1().min_w_0().child(title).children(self.lines);
        let notes = (!self.notes.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(LINE))
                .children(self.notes)
        });
        let actions = self.has_action_slot.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .min_w(px(TRAILING_SLOT))
                .h(px(LINE))
                .ml(px(-4.))
                .children(self.actions)
        });
        let (sides, above) = match self.is_in_card {
            true => (CARD_PADDING, px(7.)),
            false => (px(ui::LIST_ROW_SIDES - RING), px(5.)),
        };
        let id = self.id;
        ui::list_row(id.clone())
            .relative()
            .children(room(SharedString::from(id.to_string())))
            .gap(px(MARK_GAP))
            .px(sides)
            .py(above)
            .border_1()
            .border_color(transparent_black())
            .map(|row| match is_tile {
                true => row.items_center(),
                false => row.items_start(),
            })
            .child(mark)
            .child(words)
            .children(notes)
            .children(actions)
    }
}

pub(in crate::panel) fn thread_dot(state: State, cx: &App) -> Option<Div> {
    let look = look(cx);
    match state {
        State::NeedsYou => Some(dot(look.needs_you)),
        State::Failed => Some(dot(look.failed)),
        State::Unread => Some(dot(look.news)),
        State::Working | State::Later | State::Quiet => None,
    }
}

pub(super) struct Tool {
    pub button: Stateful<Div>,
    pub name: String,
    pub is_new: bool,
}

fn tool_columns(count: usize, width: f32, widest: f32) -> usize {
    let fit = ((width + TOOL_GAP) / (widest + TOOL_GAP)).floor() as usize;
    let fit = fit.clamp(1, count.max(1));
    match count == fit + 1 && fit > 2 {
        true => fit - 1,
        false => fit,
    }
}

pub(super) fn tool_grid(tools: Vec<Tool>, width: f32, window: &Window) -> Option<Div> {
    let widths = tools.iter().map(|tool| {
        let name = ui::width_of(&tool.name, ui::text::CONTROL, FontWeight::NORMAL, window);
        let news = if tool.is_new { NEWS_BESIDE_NAME } else { 0. };
        name + AROUND_TOOL_NAME + news
    });
    let widest = widths.fold(LEAST_TOOL, f32::max);
    let columns = tool_columns(tools.len(), width, widest);
    let is_alone = tools.len() == 1;
    let buttons = tools.into_iter().map(|tool| tool.button.justify_center());
    match is_alone {
        true => Some(div().flex().children(buttons)),
        false if buttons.len() == 0 => None,
        false => Some(
            div()
                .grid()
                .grid_cols(columns as u16)
                .gap(px(TOOL_GAP))
                .children(buttons),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn card_row_corners_round_outer_edges_only() {
        let corners = |count: usize| {
            let all = (0..count).map(|at| CardRowCorners::for_index(at, count));
            all.map(|it| (it.top, it.bottom)).collect::<Vec<_>>()
        };
        assert_eq!(corners(1), [(true, true)]);
        assert_eq!(corners(2), [(true, false), (false, true)]);
        assert_eq!(corners(3), [(true, false), (false, false), (false, true)]);
    }

    #[test]
    fn tools_are_in_equal_columns_that_fit_and_none_is_left_alone() {
        assert_eq!(tool_columns(1, 328., 110.), 1);
        assert_eq!(tool_columns(2, 328., 110.), 2);
        assert_eq!(tool_columns(3, 350., 110.), 3);
        assert_eq!(
            tool_columns(4, 350., 110.),
            2,
            "two and two, not three and one"
        );
        assert_eq!(tool_columns(5, 350., 110.), 3);
        assert_eq!(tool_columns(3, 100., 300.), 1, "a long name still fits");
        assert_eq!(tool_columns(6, 1_200., 110.), 6);
    }
}
