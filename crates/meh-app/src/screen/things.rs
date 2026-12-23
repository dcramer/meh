use super::{Did, Screen, sight::Sight};
use crate::{look::look, motion, names, names::Named as _, ui};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::attached;
use meh_link::api::{Area, Pointed};
use meh_screens::view::Side;
use std::time::{Duration, Instant};

const NOTE: Size<Pixels> = size(px(284.), px(74.));
const TAG: Pixels = px(24.);
const WIDEST_TAG: Pixels = px(260.);
const EDGE: Pixels = px(8.);
const GAP: Pixels = px(10.);
const AROUND: f32 = 3.;
const ROUND: f32 = 5.;
const ON_A_CORNER: usize = 5;
const DIMS_FOR: Duration = Duration::from_millis(160);

pub type Contour = Vec<Point<Pixels>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    said: String,
    role: String,
    name: String,
    area: Option<Area>,
    shape: Vec<Vec<f32>>,
}

pub struct Note {
    pub things: Vec<Thing>,
    pub is_still: bool,
    at: Side,
    opened: Instant,
}

impl Thing {
    pub fn read(Pointed { said, area, shape }: Pointed) -> Option<Self> {
        let line = said.lines().next().unwrap_or_default().trim();
        if line.is_empty() {
            return None;
        }
        let quoted = line.strip_suffix('"').and_then(|it| it.split_once(" \""));
        let (role, name) = quoted.unwrap_or(("", line));
        Some(Self {
            role: role.to_owned(),
            name: name.to_owned(),
            said,
            area,
            shape,
        })
    }

    fn surrounds(&self, other: &Self) -> bool {
        let (Some(its), Some(others)) = (self.area, other.area) else {
            return false;
        };
        let is_in = its.x <= others.x
            && its.y <= others.y
            && its.x + its.width >= others.x + others.width
            && its.y + its.height >= others.y + others.height;
        is_in && self != other
    }

    fn bounds(&self, sight: &Sight) -> Option<Bounds<Pixels>> {
        let (area, view) = (self.area?, sight.view()?);
        let (left, top) = view.shows((area.x, area.y));
        let sides = [area.width, area.height].map(|side| px(side * view.zoom));
        Some(Bounds::new(
            point(px(left), px(top)),
            size(sides[0], sides[1]),
        ))
    }

    pub fn contours(&self, sight: &Sight) -> Vec<Contour> {
        let Some(view) = sight.view() else {
            return vec![];
        };
        let place = |at: &[f32; 2]| {
            let (x, y) = view.shows((at[0], at[1]));
            sight.room.origin + point(px(x), px(y))
        };
        if !self.shape.is_empty() {
            let shapes = self.shape.iter();
            let shapes = shapes.map(|its| its.as_chunks().0.iter().map(place).collect());
            return shapes.collect();
        }
        let bounds = self.bounds(sight);
        let around = bounds.map(|its| its.dilate(px(AROUND)) + sight.room.origin);
        around.map(|its| rounded(its, ROUND)).into_iter().collect()
    }
}

pub fn rounded(bounds: Bounds<Pixels>, by: f32) -> Contour {
    let smallest = bounds.size.width.min(bounds.size.height).as_f32();
    let by = by.min(smallest / 2.);
    let (in_x, in_y) = (px(by), px(by));
    let middles = [
        bounds.bottom_right() - point(in_x, in_y),
        bounds.bottom_left() + point(in_x, -in_y),
        bounds.origin + point(in_x, in_y),
        bounds.top_right() + point(-in_x, in_y),
    ];
    let corner = |(quarter, middle): (usize, Point<Pixels>)| {
        (0..=ON_A_CORNER).map(move |step| {
            let turned = quarter as f32 + step as f32 / ON_A_CORNER as f32;
            let (down, across) = (turned * std::f32::consts::FRAC_PI_2).sin_cos();
            middle + point(px(across * by), px(down * by))
        })
    };
    middles.into_iter().enumerate().flat_map(corner).collect()
}

impl Note {
    pub fn new(thing: Thing, at: Side) -> Self {
        Self {
            things: vec![thing],
            is_still: true,
            at,
            opened: Instant::now(),
        }
    }

    pub fn takes(&mut self, thing: Thing) {
        let there = self.things.iter().position(|it| it.said == thing.said);
        match there {
            Some(at) => drop(self.things.remove(at)),
            None => self.things.push(thing),
        }
    }

    pub fn holes(&self, sight: &Sight) -> Vec<Contour> {
        let is_seen = |thing: &&Thing| !self.things.iter().any(|it| it.surrounds(thing));
        let seen = self.things.iter().filter(is_seen);
        seen.flat_map(|thing| thing.contours(sight)).collect()
    }

    pub fn dims(&self, now: Instant, pace: f32) -> f32 {
        let since = now.saturating_duration_since(self.opened);
        (since.as_secs_f32() / DIMS_FOR.mul_f32(pace).as_secs_f32().max(0.001)).min(1.)
    }

    fn says(&self) -> (String, String) {
        match &*self.things {
            [one] => (one.role.clone(), one.name.clone()),
            many => {
                let names: Vec<_> = many.iter().map(|it| &*it.name).collect();
                (format!("{} things", many.len()), names.join(", "))
            }
        }
    }

    fn place(&self, sight: &Sight) -> Bounds<Pixels> {
        let room = sight.room.size;
        let all = self.things.iter().filter_map(|it| it.bounds(sight));
        let around = all.reduce(|one, other| one.union(&other));
        let around = around.unwrap_or_else(|| {
            let (x, y) = sight.view().unwrap_or_default().shows(self.at);
            Bounds::new(point(px(x), px(y)), Size::default())
        });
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
}

fn what_it_is(role: String, name: String) -> Div {
    let role = (!role.is_empty()).then(|| div().flex_none().opacity(0.62).child(role));
    div()
        .flex()
        .gap(px(6.))
        .text_size(px(12.))
        .whitespace_nowrap()
        .overflow_hidden()
        .children(role)
        .child(div().min_w_0().truncate().child(name))
}

impl Screen {
    pub(super) fn render_tag(&self, window: &Window, cx: &App) -> Option<Div> {
        let is_chosen = |over: &&Thing| {
            let note = self.note.as_ref();
            note.is_some_and(|note| note.things.contains(over))
        };
        let over = self.over.as_ref().filter(|over| !is_chosen(over))?;
        let (its, room) = (over.bounds(&self.sight)?, self.sight.room.size);
        let long = |words: &str| px(ui::width_of(words, px(12.), FontWeight::NORMAL, window));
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
            .rounded(px(6.))
            .bg(tones.dark)
            .text_color(tones.light);
        Some(tag)
    }

    pub(super) fn render_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (note, field) = (self.note.as_ref()?, self.field.as_ref()?);
        let look = look(cx);
        let place = note.place(&self.sight);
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
            .rounded(px(6.))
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
            .rounded(px(10.))
            .bg(look.pop)
            .child(what_it_is(role, name).px(px(4.)).pb(px(6.)))
            .child(names::field("What should change?", words));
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
        pointed: Option<Pointed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = self.asked.filter(|_| self.is_observing) else {
            return;
        };
        let Some(thing) = pointed.and_then(Thing::read) else {
            if !asked.adds {
                self.closes_note(window, cx);
            }
            return;
        };
        match &mut self.note {
            Some(note) if asked.adds => note.takes(thing),
            Some(note) => {
                (note.things, note.at, note.is_still) = (vec![thing], asked.at, true);
            }
            None => self.note = Some(Note::new(thing, asked.at)),
        }
        if self
            .note
            .as_ref()
            .is_some_and(|note| note.things.is_empty())
        {
            return self.closes_note(window, cx);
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
                    cx.emit(Did::Wrote(field.read(cx).value().to_string()));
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
        let text = field.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let things = note.things.iter();
        let things = things.filter_map(|it| attached::pointed(&it.said));
        let content = attached::with_text(things, &text);
        cx.emit(Did::Noted(content));
    }

    pub fn was_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.field {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        cx.emit(Did::Wrote(String::new()));
        self.closes_note(window, cx);
    }

    pub(super) fn closes_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = None;
        if self.note.take().is_none() {
            return;
        }
        self.focus.focus(window, cx);
        self.goes_live(window, cx);
        self.agent_moved(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn thing(said: &str, x: f32, y: f32, side: f32) -> Thing {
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
        Thing::read(pointed).unwrap()
    }

    fn sight() -> Sight {
        let mut sight = Sight::default();
        sight.room = Bounds::new(point(px(100.), px(50.)), size(px(400.), px(600.)));
        sight.its = size(px(400.), px(600.));
        sight.jumps(sight.fits().unwrap().whole());
        sight
    }

    #[test]
    fn it_says_what_it_is_and_its_name() {
        let read = |said| {
            let thing = thing(said, 0., 0., 1.);
            (thing.role, thing.name)
        };
        let both = |role: &str, name: &str| (role.to_owned(), name.to_owned());
        assert_eq!(read("button \"Buy\"\nIn the page"), both("button", "Buy"));
        assert_eq!(read("text \"a \"b\"\""), both("text", "a \"b\""));
        assert_eq!(read("Nose\nA cone"), both("", "Nose"));
        assert_eq!(Thing::read(Pointed::default()), None);
    }

    #[test]
    fn a_thing_inside_another_leaves_its_light_on() {
        let mut note = Note::new(thing("card", 10., 10., 200.), (0., 0.));
        note.takes(thing("button", 20., 20., 30.));
        note.takes(thing("link", 300., 300., 30.));
        assert_eq!(note.holes(&sight()).len(), 2);
        assert_eq!(note.says().0, "3 things");
        note.takes(thing("card", 10., 10., 200.));
        assert_eq!(note.things.len(), 2);
    }

    #[test]
    fn a_note_opens_under_it_or_above_and_always_inside() {
        let sight = sight();
        let place = |x, y| Note::new(thing("a", x, y, 30.), (0., 0.)).place(&sight);
        assert_eq!(place(20., 100.).origin, point(px(20.), px(140.)));
        assert_eq!(place(20., 560.).bottom(), px(550.));
        assert_eq!(place(390., 100.).right(), px(392.));
        let all = Note::new(thing("a", 0., 0., 600.), (0., 0.)).place(&sight);
        assert_eq!(all.bottom(), px(592.));
    }

    #[test]
    fn a_thing_without_a_place_gets_its_note_where_you_clicked() {
        let pointed = Pointed {
            said: "Nose".to_owned(),
            ..Pointed::default()
        };
        let note = Note::new(Thing::read(pointed).unwrap(), (40., 60.));
        assert_eq!(note.place(&sight()).origin, point(px(40.), px(70.)));
        assert!(note.holes(&sight()).is_empty());
    }
}
