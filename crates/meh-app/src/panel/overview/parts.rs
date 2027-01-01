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

pub(super) const ROW_SIDES: Pixels = px(ui::LIST_ROW_SIDES - RING);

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

pub(super) fn list(rows: impl IntoIterator<Item = AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .mx(px(-ui::LIST_ROW_SIDES))
        .children(rows)
}

pub(super) fn sections(items: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().flex_col().gap(px(SECTION_GAP)).children(items)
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
        let id = self.id;
        ui::list_row(id.clone())
            .relative()
            .children(room(SharedString::from(id.to_string())))
            .gap(px(MARK_GAP))
            .px(ROW_SIDES)
            .py(px(5.))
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
