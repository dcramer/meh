use super::PanelView;
use crate::{
    Confirm, Dismiss, Down, Up,
    cards::CardEvent,
    theme::look,
    ui::{self, Ring as _, mono},
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_proto::ui::{Search, Step, View};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::Cell, collections::VecDeque, rc::Rc};

const MOST_PLACES: usize = 50;
const LETTER: f32 = 7.3;
const BETWEEN: f32 = 14.;
const MORE: &str = "…";

#[derive(Default)]
pub(super) struct Finding {
    pub field: Option<Entity<InputState>>,
    pub wants_cursor: bool,
    pub is_typing: bool,
    pub opens_what_comes: bool,
    pub chosen: usize,
    pub marked: Option<Value>,
    pub has_moved: Rc<Cell<bool>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct SavedPlace {
    pub at: Value,
    pub x: f32,
    pub y: f32,
}

#[derive(Default)]
pub(super) struct Places(VecDeque<(Value, Point<Pixels>)>);

impl Places {
    pub(super) fn keep(&mut self, at: Value, scrolled: Point<Pixels>) {
        self.0.retain(|(of, _)| *of != at);
        self.0.push_front((at, scrolled));
        self.0.truncate(MOST_PLACES);
    }

    pub(super) fn of(&self, at: &Value) -> Option<Point<Pixels>> {
        let mut all = self.0.iter();
        all.find(|(of, _)| of == at).map(|(_, scrolled)| *scrolled)
    }

    pub(super) fn to_saved(&self) -> Vec<SavedPlace> {
        self.0
            .iter()
            .map(|(at, scrolled)| SavedPlace {
                at: at.clone(),
                x: scrolled.x.as_f32(),
                y: scrolled.y.as_f32(),
            })
            .collect()
    }

    pub(super) fn from_saved(saved: Vec<SavedPlace>) -> Self {
        let mut places = Self::default();
        for item in saved.into_iter().take(MOST_PLACES) {
            places.0.push_back((item.at, point(px(item.x), px(item.y))));
        }
        places
    }
}

fn opens(view: &View) -> Vec<&Value> {
    match view {
        View::Column { children } => children.iter().flat_map(opens).collect(),
        View::Rows { rows, .. } => rows.iter().filter_map(|row| row.open.as_ref()).collect(),
        _ => vec![],
    }
}

fn way_to(row: Bounds<Pixels>, panel: Bounds<Pixels>) -> Pixels {
    let (above, below) = (row.top() - panel.top(), row.bottom() - panel.bottom());
    match (above < px(0.), below > px(0.)) {
        (true, _) => above,
        (false, true) => below,
        (false, false) => px(0.),
    }
}

pub(crate) fn first_that_fits(labels: &[usize], room: f32) -> usize {
    let wide = |letters: usize| letters as f32 * LETTER + BETWEEN;
    let all: f32 = labels.iter().copied().map(wide).sum();
    if all <= room {
        return 0;
    }
    let mut left = room - wide(1);
    let fits = labels.iter().rev().take_while(|letters| {
        left -= wide(**letters);
        left >= 0.
    });
    labels.len() - fits.count().clamp(1, labels.len().max(1))
}

impl PanelView {
    pub(super) fn is_typing(&self) -> bool {
        self.finding.is_typing
    }

    pub(super) fn may_have_a_search(&self) -> bool {
        self.view.is_none() || self.around.search.is_some()
    }

    pub(super) fn stops_typing(&mut self) {
        self.finding.is_typing = false;
        self.waits_no_more();
        self.finding.chosen = 0;
    }

    pub(super) fn waits_no_more(&mut self) {
        self.finding.opens_what_comes = false;
    }

    fn found(&self) -> Vec<&Value> {
        let typed = self.around.search.as_ref().map(|its| &its.typed);
        let view = self
            .view()
            .filter(|_| typed.is_some_and(|it| !it.is_empty()));
        view.map(opens).unwrap_or_default()
    }

    fn chosen(&self) -> Option<Value> {
        let found = self.found();
        found.get(self.finding.chosen).copied().cloned()
    }

    fn moves(&mut self, by: isize) {
        let last = self.found().len().saturating_sub(1);
        self.finding.chosen = self.finding.chosen.saturating_add_signed(by).min(last);
        self.finding.has_moved.set(true);
    }

    pub(super) fn types(&mut self, search: &Search, typed: &str) -> bool {
        self.finding.chosen = 0;
        let at = search.at(typed);
        let is_new = at != self.looking;
        if is_new {
            self.finding.is_typing = true;
            self.looking = at;
        }
        is_new
    }

    fn opens_now(&mut self) -> Option<Value> {
        let is_typed = !self.looking["typed"].is_null();
        let is_here = self.shown_at == self.looking && self.view.is_some();
        self.finding.opens_what_comes = is_typed && !is_here;
        self.chosen().filter(|_| is_here)
    }

    pub(super) fn is_marked(&self, open: Option<&Value>) -> bool {
        open.is_some() && self.finding.marked.as_ref() == open
    }

    pub(super) fn brings_marked_into_view(&self) -> Option<AnyElement> {
        let has_moved = self.finding.has_moved.clone();
        let panel = self.scroll.clone();
        has_moved.get().then(|| {
            let look = move |row: Bounds<Pixels>, window: &mut Window, _: &mut App| {
                let by = way_to(row, panel.bounds());
                if has_moved.replace(false) && by != px(0.) {
                    panel.set_offset(panel.offset() - point(px(0.), by));
                    window.on_next_frame(|window, _| window.refresh());
                }
            };
            canvas(look, |_, (), _, _| {})
                .absolute()
                .inset_0()
                .into_any_element()
        })
    }

    pub(super) fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_have_a_search() {
            return false;
        }
        self.finding.wants_cursor = self.view.is_none();
        let field = self.field_to_find(window, cx);
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        cx.notify();
        true
    }

    fn field_to_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(field) = &self.finding.field {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.waits_no_more();
                this.typed_to_find(window, cx);
            }
        })
        .detach();
        self.finding.field = Some(field.clone());
        field
    }

    fn typed_to_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.finding.field.as_ref();
        let typed = field.map(|field| field.read(cx).value());
        if let (Some(typed), Some(search)) = (typed, self.around.search.clone())
            && self.types(&search, &typed)
        {
            self.follow_look(window, cx);
        }
        cx.notify();
    }

    pub(super) fn search_came(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted_cursor = std::mem::take(&mut self.finding.wants_cursor);
        let Some(search) = self.around.search.clone() else {
            self.finding = Finding::default();
            if wanted_cursor {
                cx.emit(CardEvent::FocusMain);
            }
            return;
        };
        let field = self.field_to_find(window, cx);
        let typed = field.read(cx).value();
        field.update(cx, |field, cx| {
            field.set_placeholder(search.label.clone(), window, cx);
        });
        if wanted_cursor && !typed.is_empty() && !self.is_typing() {
            return self.typed_to_find(window, cx);
        }
        if self.is_typing() {
            let wants_first = std::mem::take(&mut self.finding.opens_what_comes);
            if wants_first && self.trouble.is_none() {
                self.open_chosen(window, cx);
            }
            return;
        }
        if *typed != *search.typed {
            field.update(cx, |field, cx| {
                field.set_value(search.typed.clone(), window, cx);
            });
        }
    }

    fn open_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding.wants_cursor {
            self.finding.opens_what_comes = true;
        } else if let Some(open) = self.opens_now() {
            self.show_tool(open, window, cx);
        }
    }

    pub(super) fn marks_whats_chosen(&mut self, window: &Window, cx: &App) {
        let field = self.finding.field.as_ref();
        let has_cursor = field.is_some_and(|it| it.focus_handle(cx).is_focused(window));
        self.finding.marked = self.chosen().filter(|_| has_cursor);
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<Div> {
        let is_awaited = self.finding.wants_cursor;
        let search = self.around.search.as_ref();
        let field = self.finding.field.as_ref();
        let field = field.filter(|_| is_awaited || search.is_some())?;
        let label = search.map_or_else(String::new, |its| its.label.clone());
        let input = ui::input(field).cleanable().aria_label(label.clone());
        let its = div()
            .key_context("List")
            .flex_none()
            .px(px(16.))
            .pb(px(8.))
            .on_action(cx.listener(|this, _: &Up, _, cx| {
                this.moves(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Down, _, cx| {
                this.moves(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.open_chosen(window, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                this.waits_no_more();
                cx.emit(CardEvent::FocusMain);
            }))
            .child(ui_inspector::field(label, input));
        Some(its)
    }

    pub(super) fn render_way(
        &self,
        trail: &[Step],
        save: Option<AnyElement>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let letters = trail.iter().map(|step| step.label.chars().count());
        let letters: Vec<_> = letters.collect();
        let around = if save.is_some() { 64. } else { 32. };
        let first = first_that_fits(&letters, width - around);
        let more = first.checked_sub(1).and_then(|at| trail.get(at));
        let more = more.map(|step| (MORE.to_owned(), step));
        let shown = trail[first..].iter().map(|step| (step.label.clone(), step));
        let shown: Vec<_> = more.into_iter().chain(shown).collect();
        let last = shown.len() - 1;
        let steps = shown
            .into_iter()
            .enumerate()
            .map(|(at, (label, step))| self.render_step(at, label, step, at == last, cx));
        let steps = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .children(steps);
        let right = if save.is_some() { px(10.) } else { px(16.) };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(28.))
            .ml(px(16.))
            .mr(right)
            .mb(px(6.))
            .child(steps)
            .children(save)
    }

    fn render_step(
        &self,
        at: usize,
        label: String,
        step: &Step,
        is_last: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let slash = (at > 0).then(|| mono("/").px(px(3.)).text_color(look.faint));
        let name = mono(label).truncate();
        let open = step.open.clone().filter(|_| !is_last);
        let its = match open {
            None => name.text_color(look.text).into_any_element(),
            Some(open) => name
                .id(("step", at))
                .role(Role::Button)
                .named(step.label.clone())
                .relative()
                .tab_index(0)
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(look.quiet)
                .hover(|style| style.text_color(look.text))
                .ring(look.focus)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_tool(open.clone(), window, cx);
                }))
                .into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .map(|step| match is_last {
                true => step.min_w_0(),
                false => step.flex_none(),
            })
            .children(slash)
            .child(its)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn a_long_way_leaves_out_its_start_and_never_its_end() {
        let wide = |letters: usize| letters as f32 * LETTER + BETWEEN;
        let labels = [3, 6, 8, 12];
        let all: f32 = labels.into_iter().map(wide).sum();
        assert_eq!(first_that_fits(&labels, all), 0);
        assert_eq!(first_that_fits(&labels, all - 1.), 1);
        assert_eq!(first_that_fits(&labels, wide(1) + wide(12)), 3);
        assert_eq!(first_that_fits(&labels, 0.), 3);
        assert_eq!(first_that_fits(&[40], 100.), 0);
        assert_eq!(first_that_fits(&[], 0.), 0);
    }

    #[test]
    fn only_the_latest_places_are_kept() {
        let mut places = Places::default();
        let scrolled = |by: usize| point(px(0.), px(-(by as f32)));
        for at in 0..=MOST_PLACES {
            places.keep(json!(at), scrolled(at));
        }
        assert_eq!(places.of(&json!(0)), None);
        assert_eq!(places.of(&json!(7)), Some(scrolled(7)));
        places.keep(json!(7), scrolled(1));
        assert_eq!(places.of(&json!(7)), Some(scrolled(1)));
        assert_eq!(places.0.len(), MOST_PLACES);
    }

    #[test]
    fn what_you_move_to_comes_into_view_and_no_further() {
        let at =
            |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(10.), px(height)));
        let panel = at(100., 200.);
        assert_eq!(way_to(at(150., 28.), panel), px(0.));
        assert_eq!(way_to(at(80., 28.), panel), px(-20.));
        assert_eq!(way_to(at(290., 28.), panel), px(18.));
    }
}
