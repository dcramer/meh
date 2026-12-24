use super::Side;
use crate::{
    Confirm, Dismiss, Down, Up,
    look::look,
    names::{self, Named as _},
    shell::Shell,
    ui::{self, Hangs as _, Ring as _, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{tabs::Key, views::FILE};
use meh_proto::ui::{Search, Step, View};
use serde_json::Value;
use std::{cell::Cell, collections::VecDeque, rc::Rc};

const MOST_PLACES: usize = 50;
const LETTER: f32 = 7.3;
const BETWEEN: f32 = 14.;
const MORE: &str = "…";

#[derive(Default)]
pub(super) struct Finding {
    field: Option<Entity<InputState>>,
    wants_cursor: bool,
    is_typing: bool,
    opens_what_comes: bool,
    chosen: usize,
    marked: Option<Value>,
    has_moved: Rc<Cell<bool>>,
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
}

fn opens(view: &View) -> Vec<&Value> {
    match view {
        View::Column { children } => children.iter().flat_map(opens).collect(),
        View::Rows { rows, .. } => rows.iter().filter_map(|row| row.open.as_ref()).collect(),
        _ => vec![],
    }
}

impl Side {
    pub(super) fn is_typing(&self) -> bool {
        self.finding.is_typing
    }

    fn may_have_a_search(&self) -> bool {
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

    fn types(&mut self, search: &Search, typed: &str) -> bool {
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

    pub(super) fn brings_marked_into_view(&self) -> Option<impl IntoElement> {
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
            canvas(look, |_, (), _, _| {}).absolute().inset_0()
        })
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

fn first_that_fits(labels: &[usize], room: f32) -> usize {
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

impl Shell {
    pub fn find_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_covered = self.setup.is_some() || self.over.is_some();
        let thread = self.side.thread.filter(|_| !is_covered);
        let Some(id) = thread.and_then(|_| self.that_opens(FILE, cx)) else {
            return;
        };
        let key = Key::Tool(id.clone());
        let is_open = self.side.tabs.open.iter().any(|tab| tab.key == key);
        let is_picked = self.side.tabs.at.as_ref() == Some(&key);
        self.hub.update(cx, |hub, cx| hub.note_opened(&id, cx));
        match (is_open, is_picked) {
            (true, true) if self.is_side_open() => {}
            (true, true) => self.show_side(window, cx),
            (true, false) => self.pick_tab(&key, window, cx),
            (false, _) => self.open_tool(&id, Value::Null, window, cx),
        }
        if !self.side.may_have_a_search() {
            return;
        }
        self.side.finding.wants_cursor = self.side.view.is_none();
        let field = self.field_to_find(window, cx);
        self.let_go_of_page(cx);
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        cx.notify();
    }

    fn field_to_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(field) = &self.side.finding.field {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                shell.side.waits_no_more();
                shell.typed_to_find(window, cx);
            }
        })
        .detach();
        self.side.finding.field = Some(field.clone());
        field
    }

    fn typed_to_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.side.finding.field.as_ref();
        let typed = field.map(|field| field.read(cx).value());
        if let (Some(typed), Some(search)) = (typed, self.side.around.search.clone())
            && self.side.types(&search, &typed)
        {
            self.follow_look(window, cx);
        }
        cx.notify();
    }

    pub(super) fn search_came(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted_cursor = std::mem::take(&mut self.side.finding.wants_cursor);
        let Some(search) = self.side.around.search.clone() else {
            self.side.finding = Finding::default();
            if wanted_cursor {
                self.focus_main(window, cx);
            }
            return;
        };
        let field = self.field_to_find(window, cx);
        let typed = field.read(cx).value();
        field.update(cx, |field, cx| {
            field.set_placeholder(search.label.clone(), window, cx);
        });
        if wanted_cursor && !typed.is_empty() && !self.side.is_typing() {
            return self.typed_to_find(window, cx);
        }
        if self.side.is_typing() {
            let wants_first = std::mem::take(&mut self.side.finding.opens_what_comes);
            if wants_first && self.side.trouble.is_none() {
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
        if self.side.finding.wants_cursor {
            self.side.finding.opens_what_comes = true;
        } else if let Some(open) = self.side.opens_now() {
            self.show_tool(open, window, cx);
        }
    }

    pub(super) fn marks_whats_chosen(&mut self, window: &Window, cx: &App) {
        let field = self.side.finding.field.as_ref();
        let has_cursor = field.is_some_and(|it| it.focus_handle(cx).is_focused(window));
        self.side.finding.marked = self.side.chosen().filter(|_| has_cursor);
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<Div> {
        let is_awaited = self.side.finding.wants_cursor;
        let search = self.side.around.search.as_ref();
        let field = self.side.finding.field.as_ref();
        let field = field.filter(|_| is_awaited || search.is_some())?;
        let label = search.map_or_else(String::new, |its| its.label.clone());
        let input = ui::input(field).cleanable().aria_label(label.clone());
        let its = div()
            .key_context("List")
            .flex_none()
            .px(px(16.))
            .pb(px(8.))
            .on_action(cx.listener(|shell, _: &Up, _, cx| {
                shell.side.moves(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|shell, _: &Down, _, cx| {
                shell.side.moves(1);
                cx.notify();
            }))
            .on_action(cx.listener(|shell, _: &Confirm, window, cx| shell.open_chosen(window, cx)))
            .on_action(cx.listener(|shell, _: &Dismiss, window, cx| {
                shell.side.waits_no_more();
                shell.focus_main(window, cx);
            }))
            .child(names::field(label, input));
        Some(its)
    }

    pub(super) fn render_way(
        &self,
        save: Option<AnyElement>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let trail = &self.side.around.trail;
        let back = ui::icon_button("tool-back", "arrow-left", "Back", &self.holes, cx)
            .hangs_left()
            .on_click(cx.listener(|shell, _, window, cx| {
                let up = shell.side.up();
                shell.show_tool(up, window, cx);
            }));
        let letters = trail.iter().map(|step| step.label.chars().count());
        let letters: Vec<_> = letters.collect();
        let around = if save.is_some() { 96. } else { 64. };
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
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(28.))
            .mx(px(16.))
            .mb(px(6.))
            .child(back)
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
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.show_tool(open.clone(), window, cx);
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
    use meh_proto::ui::Row;
    use serde_json::json;
    use std::prelude::v1::test;

    fn search() -> Search {
        Search {
            label: "Find".to_owned(),
            typed: String::new(),
            open: Some(json!({"file": "src"})),
        }
    }

    fn shows(side: &mut Side, typed: &str, found: &[&str]) {
        let rows = found.iter().map(|its| Row {
            open: Some(json!(its)),
            ..Row::default()
        });
        side.around.search = Some(Search {
            typed: typed.to_owned(),
            ..search()
        });
        side.shown_at = side.looking.clone();
        let children = vec![View::rows(rows.collect())];
        side.view = Some(super::super::looks::tests::drawn_as(View::Column {
            children,
        }));
    }

    #[test]
    fn enter_opens_what_was_found_for_the_words_you_typed_and_waits_for_it() {
        let mut side = Side::default();
        shows(&mut side, "", &["folder"]);
        assert_eq!(side.opens_now(), None, "nobody typed anything");
        assert!(!side.finding.opens_what_comes);
        assert!(side.types(&search(), "a"));
        shows(&mut side, "a", &["one", "two"]);
        assert_eq!(side.opens_now(), Some(json!("one")));
        side.moves(1);
        side.moves(1);
        assert_eq!(side.opens_now(), Some(json!("two")));
        side.moves(-9);
        assert_eq!(side.opens_now(), Some(json!("one")));

        side.moves(1);
        assert!(side.types(&search(), "ab"));
        assert_eq!(side.opens_now(), None, "that's for what was typed before");
        assert!(side.finding.opens_what_comes);
        shows(&mut side, "ab", &["three", "four"]);
        assert_eq!(side.opens_now(), Some(json!("three")));
        assert!(!side.types(&search(), " ab "), "it's the same");
        assert!(side.types(&search(), ""));
        assert_eq!(side.looking, json!({"file": "src"}));
    }

    #[test]
    fn the_key_puts_the_cursor_in_a_search_and_leaves_a_panel_without_one_alone() {
        let mut side = Side::default();
        assert!(side.may_have_a_search(), "nothing has come yet");
        shows(&mut side, "", &["folder"]);
        assert!(side.may_have_a_search());
        side.around.search = None;
        assert!(!side.may_have_a_search());
    }

    #[test]
    fn back_is_there_wherever_a_way_and_what_you_typed_dont_lead_back() {
        let mut side = Side::default();
        shows(&mut side, "", &["folder"]);
        assert!(!side.leads_back(), "it's the start");
        side.looking = json!({"file": "/tmp/x.log"});
        assert!(side.leads_back(), "a file that isn't in the worktree");
        assert!(side.types(&search(), "a"));
        shows(&mut side, "a", &["one"]);
        assert!(!side.leads_back(), "you clear what you typed");
        side.trouble = Some("It took too long".to_owned());
        assert!(side.leads_back());
        side.trouble = None;
        side.around.search = None;
        assert!(side.leads_back());
        side.around.trail = vec![Step {
            label: "calc".to_owned(),
            open: Some(Value::Null),
        }];
        assert!(!side.leads_back());
    }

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
