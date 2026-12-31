use super::{Did, Screen, viewport::Sight};
use crate::{motion, theme::look, ui, ui_inspector, ui_inspector::Named as _};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use meh_link::api::{Area, Pointed};
use meh_screens::{
    annotation::{AnnotatedElement, Annotation},
    view::Side,
};

const NOTE: Size<Pixels> = size(px(284.), px(74.));
const TAG: Pixels = px(24.);
const WIDEST_TAG: Pixels = px(260.);
const EDGE: Pixels = px(8.);
const GAP: Pixels = px(10.);

fn bounds(its: Area) -> Bounds<Pixels> {
    Bounds::new(
        point(px(its.x), px(its.y)),
        size(px(its.width), px(its.height)),
    )
}

fn place(note: &Annotation, sight: &Sight) -> Bounds<Pixels> {
    let room = sight.space().size;
    let around = bounds(note.around(sight.view().unwrap_or_default()));
    let width = NOTE.width.min(room.width - EDGE * 2.);
    let farthest = (room.width - width - EDGE).max(EDGE);
    let lowest = (room.height - NOTE.height - EDGE).max(EDGE);
    let (below, above) = (around.bottom() + GAP, around.top() - GAP - NOTE.height);
    let top = if below > lowest && above >= EDGE {
        above
    } else {
        below
    };
    let at = point(around.left().clamp(EDGE, farthest), top.clamp(EDGE, lowest));
    Bounds::new(at, size(width, NOTE.height))
}

fn what_it_is(role: String, name: String) -> Div {
    let role = (!role.is_empty()).then(|| div().flex_none().opacity(0.62).child(role));
    div()
        .flex()
        .gap(px(6.))
        .text_size(ui::text::NOTE)
        .whitespace_nowrap()
        .overflow_hidden()
        .children(role)
        .child(div().min_w_0().truncate().child(name))
}

impl Screen {
    pub(super) fn render_tag(&self, window: &Window, cx: &App) -> Option<Div> {
        let is_chosen = |over: &&AnnotatedElement| {
            let note = self.note.as_ref();
            note.is_some_and(|note| note.things.contains(over))
        };
        let over = self.over.as_ref().filter(|over| !is_chosen(over))?;
        let its = bounds(over.bounds(self.sight.view()?)?);
        let room = self.sight.space().size;
        let long = |words: &str| {
            px(ui::width_of(
                words,
                ui::text::NOTE,
                FontWeight::NORMAL,
                window,
            ))
        };
        let role = match over.role.is_empty() {
            true => px(0.),
            false => long(&over.role) + px(6.),
        };
        let widest = WIDEST_TAG.min(room.width - EDGE * 2.);
        let width = (role + long(&over.name) + px(18.)).min(widest);
        let above = its.top() - TAG - EDGE;
        let lowest = room.height - TAG - EDGE;
        let top = match above < EDGE {
            true => (its.bottom() + EDGE).clamp(EDGE, lowest.max(EDGE)),
            false => above.min(lowest),
        };
        let left = its
            .left()
            .clamp(EDGE, (room.width - width - EDGE).max(EDGE));
        let tones = super::paint::tones(&look(cx));
        let tag = what_it_is(over.role.clone(), over.name.clone())
            .absolute()
            .left(left)
            .top(top)
            .items_center()
            .h(TAG)
            .w(width)
            .px(px(8.))
            .rounded(ui::corner::CONTROL)
            .bg(tones.dark)
            .text_color(tones.light);
        Some(tag)
    }

    pub(super) fn render_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (note, field) = (self.note.as_ref()?, self.field.as_ref()?);
        let look = look(cx);
        let place = place(note, &self.sight);
        let (role, name) = note.says();
        let is_empty = field.read(cx).value().trim().is_empty();
        let send = div()
            .id("send-note")
            .role(Role::Button)
            .named("Send note")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(ui::corner::CONTROL)
            .bg(look.text)
            .when(is_empty, |send| send.opacity(0.3))
            .when(!is_empty, |send| {
                send.cursor_pointer()
                    .on_click(cx.listener(|screen, _, _, cx| screen.says_it(cx)))
            })
            .child(ui::icon("arrow-up").text_color(look.ink));
        let words = ui::input(field)
            .aria_label("What should change?")
            .ends_with(send);
        let note = div()
            .relative()
            .p(px(8.))
            .rounded(ui::corner::POPUP)
            .bg(look.pop)
            .child(what_it_is(role, name).px(px(4.)).pb(px(6.)))
            .child(ui_inspector::field("What should change?", words));
        let note = div()
            .id("note")
            .absolute()
            .left(place.left())
            .top(place.top())
            .w(place.size.width)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(motion::arrive(note, "note-comes", motion::QUICK, cx));
        Some(note.into_any_element())
    }

    pub(super) fn found(
        &mut self,
        at: Side,
        pointed: Option<Pointed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = self.asked.iter().position(|asked| asked.at == at) else {
            return;
        };
        let asked = self.asked.remove(asked);
        let Some(thing) = pointed.and_then(AnnotatedElement::read) else {
            if !asked.adds {
                self.puts_note_away(window, cx);
            }
            return;
        };
        match &mut self.note {
            Some(note) if asked.adds => note.takes(thing),
            Some(note) => {
                (note.things, note.at, note.is_still) = (vec![thing], asked.at, true);
            }
            None => self.note = Some(Annotation::new(thing, asked.at)),
        }
        if self
            .note
            .as_ref()
            .is_some_and(|note| note.things.is_empty())
        {
            return self.puts_note_away(window, cx);
        }
        self.sight.stops();
        self.over = None;
        let field = self.field.get_or_insert_with(|| {
            let unsaid = std::mem::take(&mut self.unsaid);
            let field = cx.new(|cx| {
                let mut field = InputState::new(window, cx).placeholder("What should change?");
                field.set_value(unsaid, window, cx);
                field
            });
            let hears = |screen: &mut Self,
                         field: &Entity<InputState>,
                         event: &InputEvent,
                         _: &mut Window,
                         cx: &mut Context<Self>| match event {
                InputEvent::PressEnter { .. } => screen.says_it(cx),
                InputEvent::Change => {
                    if let Some(value) = crate::draft_field::input_text_for_submit(field, cx) {
                        cx.emit(Did::Wrote(value.to_string()));
                    }
                    cx.notify();
                }
                _ => {}
            };
            cx.subscribe_in(&field, window, hears).detach();
            field
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    fn says_it(&self, cx: &mut Context<Self>) {
        let (Some(note), Some(field)) = (&self.note, &self.field) else {
            return;
        };
        let Some(value) = crate::draft_field::input_text_for_submit(field, cx) else {
            return;
        };
        let text = value.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let things = note.things.iter().map(|it| it.said.clone());
        cx.emit(Did::Noted(things.collect(), text));
    }

    pub fn was_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.field {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.closes_note(window, cx);
    }

    pub(super) fn closes_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked.clear();
        self.puts_note_away(window, cx);
    }

    fn puts_note_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.take().is_none() {
            return;
        }
        self.focus.focus(window, cx);
        self.agent_moved(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn thing(said: &str, x: f32, y: f32, side: f32) -> AnnotatedElement {
        let area = Area {
            x,
            y,
            width: side,
            height: side,
        };
        let pointed = Pointed {
            said: said.to_owned(),
            area: Some(area),
            ..Pointed::default()
        };
        AnnotatedElement::read(pointed).unwrap()
    }

    fn sight() -> Sight {
        let mut sight = Sight::default();
        (sight.room, sight.its) = ((400., 600.), (400., 600.));
        let whole = sight.fits().unwrap().whole();
        sight.jumps(whole);
        sight
    }

    #[test]
    fn a_note_opens_under_it_or_above_and_always_inside() {
        let sight = sight();
        let place = |x, y| place(&Annotation::new(thing("a", x, y, 30.), (0., 0.)), &sight);
        assert_eq!(place(20., 100.).origin, point(px(20.), px(140.)));
        assert_eq!(place(20., 560.).bottom(), px(550.));
        assert_eq!(place(390., 100.).right(), px(392.));
        let all = super::place(&Annotation::new(thing("a", 0., 0., 600.), (0., 0.)), &sight);
        assert_eq!(all.bottom(), px(592.));
    }
}
