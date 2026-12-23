use crate::is_answered;
use meh_link::api::{InTurn, Input, MouseButton, MouseIs, OnScreen};

const MOST_WAITING: usize = 200;
const MOST_ON_THE_WAY: usize = 8;
const DRAGS_FROM: f32 = 8.;

struct Sent {
    number: u64,
    asks: bool,
    is_over: bool,
    let_go: Vec<Input>,
}

pub struct Viewer {
    its: u64,
    number: u64,
    waiting: Vec<Input>,
    pressed: Vec<Input>,
    held_back: Option<Input>,
    over: Option<Input>,
    on_the_way: Vec<Sent>,
    takes_turns: bool,
    hovers: bool,
    looks: bool,
    is_pointing: bool,
    has_arrived: bool,
    draws_around_things: bool,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            its: rand::random(),
            number: 0,
            waiting: vec![],
            pressed: vec![],
            held_back: None,
            over: None,
            on_the_way: vec![],
            takes_turns: false,
            hovers: false,
            looks: false,
            is_pointing: false,
            has_arrived: false,
            draws_around_things: false,
        }
    }
}

fn is_mouse(input: &Input, what: MouseIs) -> bool {
    matches!(input, Input::Mouse { is, .. } if *is == what)
}

fn is_same_button(one: &Input, other: &Input) -> bool {
    match (one, other) {
        (Input::Mouse { button: one, .. }, Input::Mouse { button: other, .. }) => one == other,
        _ => false,
    }
}

fn went(from: &Input, to: &Input) -> f32 {
    match (from, to) {
        (
            Input::Mouse { x, y, .. },
            Input::Mouse {
                x: to_x, y: to_y, ..
            },
        ) => (to_x - x).hypot(to_y - y),
        _ => 0.,
    }
}

impl Viewer {
    pub fn that_draws_around_things() -> Self {
        Self {
            draws_around_things: true,
            ..Self::default()
        }
    }

    fn point(&self, x: f32, y: f32, clicks: usize, over: bool) -> Input {
        Input::Point {
            x,
            y,
            clicks,
            over,
            boxed: self.draws_around_things,
        }
    }

    pub fn now_shows(&mut self, its: &OnScreen) {
        self.takes_turns = its.takes_turns;
        self.hovers = its.hovers;
        self.looks = its.looks;
        if !its.points {
            self.points(false);
        }
    }

    pub fn is_pointing(&self) -> bool {
        self.is_pointing
    }

    pub fn points(&mut self, is_pointing: bool) {
        if self.is_pointing != is_pointing {
            self.is_pointing = is_pointing;
            self.held_back = None;
        }
    }

    pub fn is_over(&mut self, x: f32, y: f32) {
        self.over = self.hovers.then(|| self.point(x, y, 0, true));
    }

    pub fn is_over_nothing(&mut self) {
        self.over = None;
    }

    pub fn asks_about(&mut self, x: f32, y: f32, clicks: usize) {
        self.over = None;
        let asks = self.point(x, y, clicks, false);
        self.queue(asks);
    }

    pub fn does(&mut self, input: Input) {
        if self.looks || self.is_pointing {
            let meant = self.as_meant(input);
            meant.into_iter().for_each(|input| self.queue(input));
        } else {
            self.queue(input);
        }
    }

    fn as_meant(&mut self, input: Input) -> Vec<Input> {
        let is = match &input {
            Input::Mouse { is, .. } => *is,
            Input::Key { key, .. } if self.is_pointing && key == "Escape" => {
                self.points(false);
                return vec![];
            }
            _ => return vec![input],
        };
        match is {
            MouseIs::Down => {
                self.held_back = Some(input);
                vec![]
            }
            MouseIs::Moved if self.is_pointing => vec![],
            MouseIs::Moved => {
                let is_dragged = |down: &mut Input| went(down, &input) > DRAGS_FROM;
                let down = self.held_back.take_if(is_dragged);
                let is_dragging = down.is_some() || !self.pressed.is_empty();
                down.into_iter()
                    .chain(is_dragging.then_some(input))
                    .collect()
            }
            MouseIs::Up => {
                let is_its = |down: &mut Input| is_same_button(down, &input);
                match self.held_back.take_if(is_its) {
                    Some(Input::Mouse {
                        x,
                        y,
                        button: Some(MouseButton::Left),
                        clicks,
                        ..
                    }) => {
                        self.points(false);
                        vec![self.point(x, y, clicks, false)]
                    }
                    Some(_) => vec![],
                    None => vec![input],
                }
            }
        }
    }

    fn queue(&mut self, input: Input) {
        let has_room = self.waiting.len() < MOST_WAITING;
        let held = self
            .pressed
            .iter()
            .position(|it| is_same_button(it, &input));
        if is_mouse(&input, MouseIs::Up) {
            if let Some(held) = held {
                self.pressed.remove(held);
                self.waiting.push(input);
            }
        } else if !joins(self.waiting.last_mut(), &input) && has_room {
            if is_mouse(&input, MouseIs::Down) && held.is_none() {
                self.pressed.push(input.clone());
            }
            self.waiting.push(input);
        }
    }

    pub fn next_to_send(&mut self) -> Option<(InTurn, Vec<Input>)> {
        let most = match self.takes_turns && self.has_arrived {
            true => MOST_ON_THE_WAY,
            false => 1,
        };
        let is_on_the_way = |over: bool| {
            let sent = self.on_the_way.iter().filter(|sent| sent.is_over == over);
            sent.count()
        };
        let asks = self.waiting.iter().any(is_answered);
        let is_asking = self.on_the_way.iter().any(|sent| sent.asks);
        let must_wait = is_on_the_way(false) >= most || asks && is_asking;
        let is_over = self.waiting.is_empty() || must_wait;
        let inputs = match is_over {
            true if is_on_the_way(true) > 0 => return None,
            true => vec![self.over.take()?],
            false => std::mem::take(&mut self.waiting),
        };
        self.number += 1;
        let (viewer, number) = (self.its, self.number);
        let lets_go = inputs.iter().filter(|it| is_mouse(it, MouseIs::Up));
        self.on_the_way.push(Sent {
            number,
            asks: asks && !is_over,
            is_over,
            let_go: lets_go.cloned().collect(),
        });
        Some((InTurn { viewer, number }, inputs))
    }

    pub fn arrived(&mut self, InTurn { number, .. }: InTurn, is_there: bool) {
        let at = self
            .on_the_way
            .iter()
            .position(|sent| sent.number == number);
        let sent = at.map(|at| self.on_the_way.remove(at));
        let Some(Sent { let_go, .. }) = sent.filter(|sent| !sent.is_over) else {
            return;
        };
        self.has_arrived = is_there;
        if !is_there {
            self.waiting.retain(|it| is_mouse(it, MouseIs::Up));
            self.waiting.splice(..0, let_go);
            for mut held in self.pressed.drain(..) {
                if let Input::Mouse { is, .. } = &mut held {
                    *is = MouseIs::Up;
                }
                self.waiting.push(held);
            }
        }
    }
}

pub fn asks_what_is_there(inputs: &[Input]) -> bool {
    let is_one = |input: &Input| matches!(input, Input::Point { over: false, .. });
    inputs.iter().any(is_one)
}

pub fn asks_what_its_over(inputs: &[Input]) -> bool {
    matches!(inputs, [Input::Point { over: true, .. }])
}

fn joins(last: Option<&mut Input>, input: &Input) -> bool {
    match (last, input) {
        (Some(last), input)
            if is_mouse(last, MouseIs::Moved) && is_mouse(input, MouseIs::Moved) =>
        {
            *last = input.clone();
            true
        }
        (
            Some(Input::Wheel {
                dx,
                dy,
                held: was,
                on: was_on,
                ..
            }),
            Input::Wheel {
                dx: more_x,
                dy: more_y,
                held,
                on,
                ..
            },
        ) if was == held && was_on == on => {
            *dx += more_x;
            *dy += more_y;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Held;

    fn mouse(is: MouseIs, x: f32) -> Input {
        Input::Mouse {
            is,
            x,
            y: 0.,
            button: Some(MouseButton::Left),
            clicks: 0,
            held: Held::default(),
            on: None,
        }
    }

    fn moved(x: f32) -> Input {
        mouse(MouseIs::Moved, x)
    }

    fn typed(text: &str) -> Input {
        Input::Text {
            text: text.to_owned(),
        }
    }

    fn takes_turns() -> OnScreen {
        OnScreen {
            takes_turns: true,
            ..OnScreen::default()
        }
    }

    fn point(x: f32, y: f32, clicks: usize, over: bool) -> Input {
        Viewer::default().point(x, y, clicks, over)
    }

    fn at(x: f32) -> Input {
        point(x, 0., 0, false)
    }

    #[test]
    fn hovering_asks_once_at_a_time_and_holds_up_no_click() {
        let mut viewer = Viewer::default();
        viewer.is_over(1., 1.);
        assert_eq!(sent(&mut viewer), None);
        viewer.now_shows(&OnScreen {
            hovers: true,
            ..takes_turns()
        });
        viewer.is_over(1., 1.);
        let (first, asked) = sent(&mut viewer).unwrap();
        assert!(asks_what_its_over(&asked) && !asks_what_is_there(&asked));
        viewer.is_over(2., 2.);
        viewer.is_over(3., 3.);
        assert_eq!(sent(&mut viewer), None);
        viewer.asks_about(3., 3., 1);
        let (click, clicked) = sent(&mut viewer).unwrap();
        assert_eq!(clicked, [point(3., 3., 1, false)]);
        viewer.is_over(4., 4.);
        viewer.arrived(first, false);
        assert_eq!(sent(&mut viewer).unwrap().1, [point(4., 4., 0, true)]);
        viewer.arrived(click, true);
        viewer.is_over(5., 5.);
        viewer.is_over_nothing();
        assert_eq!(sent(&mut viewer), None);
    }

    fn becomes(viewer: &mut Viewer, inputs: impl IntoIterator<Item = Input>) -> Vec<Input> {
        inputs.into_iter().for_each(|input| viewer.does(input));
        std::mem::take(&mut viewer.waiting)
    }

    fn sent(viewer: &mut Viewer) -> Option<(InTurn, Vec<Input>)> {
        viewer.next_to_send()
    }

    #[test]
    fn what_a_slow_line_has_not_sent_is_put_together() {
        let wheel = |dy: f32| Input::Wheel {
            x: 1.,
            y: 1.,
            dx: 0.,
            dy,
            held: Held::default(),
            on: None,
        };
        let mut viewer = Viewer::default();
        for input in [
            moved(1.),
            moved(2.),
            typed("a"),
            wheel(3.),
            wheel(4.),
            moved(5.),
        ] {
            viewer.does(input);
        }
        let (_, inputs) = sent(&mut viewer).unwrap();
        assert_eq!(inputs, [moved(2.), typed("a"), wheel(7.), moved(5.)]);
    }

    #[test]
    fn it_sends_ahead_once_it_knows_that_turns_are_taken() {
        let mut viewer = Viewer::default();
        viewer.does(moved(0.));
        let (first, _) = sent(&mut viewer).unwrap();
        viewer.does(moved(1.));
        assert_eq!(sent(&mut viewer), None);
        viewer.arrived(first, true);
        let (second, _) = sent(&mut viewer).unwrap();
        viewer.does(moved(2.));
        assert_eq!(sent(&mut viewer), None);

        viewer.now_shows(&takes_turns());
        let ahead: Vec<_> = (3..20)
            .map_while(|at| {
                viewer.does(moved(at as f32));
                sent(&mut viewer)
            })
            .collect();
        assert_eq!(ahead.len(), MOST_ON_THE_WAY - 1);
        let numbers = ahead.iter().map(|(turn, _)| turn.number);
        assert!(numbers.eq(second.number + 1..=second.number + 7));
        assert!(ahead.iter().all(|(turn, _)| turn.viewer == first.viewer));
    }

    #[test]
    fn it_asks_one_thing_at_a_time_so_each_gets_its_own_answer() {
        let mut viewer = Viewer::default();
        viewer.now_shows(&takes_turns());
        viewer.does(moved(0.));
        let (first, _) = sent(&mut viewer).unwrap();
        viewer.arrived(first, true);

        viewer.does(at(1.));
        let (asked, _) = sent(&mut viewer).unwrap();
        viewer.does(moved(2.));
        assert_eq!(sent(&mut viewer).unwrap().1, [moved(2.)]);
        viewer.does(at(3.));
        assert_eq!(sent(&mut viewer), None);
        viewer.arrived(asked, true);
        assert_eq!(sent(&mut viewer).unwrap().1, [at(3.)]);
    }

    #[test]
    fn while_pointing_one_click_asks_what_is_there_and_the_next_is_a_click() {
        let mut viewer = Viewer::default();
        viewer.now_shows(&OnScreen {
            points: true,
            ..OnScreen::default()
        });
        viewer.points(true);
        let click = || {
            [
                moved(1.),
                mouse(MouseIs::Down, 1.),
                moved(40.),
                mouse(MouseIs::Up, 40.),
            ]
        };
        assert_eq!(becomes(&mut viewer, click()), [at(1.)]);
        assert!(!viewer.is_pointing());
        assert_eq!(becomes(&mut viewer, click()), click());
    }

    #[test]
    fn while_pointing_you_can_scroll_and_escape_only_ends_it() {
        let escape = || Input::Key {
            key: "Escape".to_owned(),
            text: None,
            held: Held::default(),
        };
        let wheel = Input::Wheel {
            x: 1.,
            y: 1.,
            dx: 0.,
            dy: 3.,
            held: Held::default(),
            on: None,
        };
        let mut viewer = Viewer::default();
        viewer.points(true);
        assert_eq!(becomes(&mut viewer, [wheel.clone()]), [wheel]);
        let begun = [mouse(MouseIs::Down, 1.), escape(), mouse(MouseIs::Up, 1.)];
        assert_eq!(becomes(&mut viewer, begun), []);
        assert!(!viewer.is_pointing());
        assert_eq!(becomes(&mut viewer, [escape()]), [escape()]);
    }

    #[test]
    fn a_button_that_was_down_before_you_point_is_let_go_of() {
        let mut viewer = Viewer::default();
        becomes(&mut viewer, [mouse(MouseIs::Down, 1.)]);
        viewer.points(true);
        let up = mouse(MouseIs::Up, 2.);
        assert_eq!(becomes(&mut viewer, [up.clone()]), [up]);
        assert!(viewer.is_pointing());
    }

    #[test]
    fn it_stops_pointing_when_the_screen_no_longer_can() {
        let mut viewer = Viewer::default();
        viewer.points(true);
        viewer.now_shows(&OnScreen::default());
        assert!(!viewer.is_pointing());
    }

    #[test]
    fn what_you_only_look_at_turns_when_you_drag_and_says_what_you_click() {
        let mut viewer = Viewer::default();
        viewer.now_shows(&OnScreen {
            looks: true,
            ..OnScreen::default()
        });
        let click = [
            moved(0.),
            mouse(MouseIs::Down, 1.),
            moved(3.),
            mouse(MouseIs::Up, 3.),
        ];
        assert_eq!(becomes(&mut viewer, click), [at(1.)]);
        let drag = [
            mouse(MouseIs::Down, 1.),
            moved(20.),
            mouse(MouseIs::Up, 20.),
        ];
        assert_eq!(becomes(&mut viewer, drag.clone()), drag);
        assert_eq!(becomes(&mut viewer, [moved(30.)]), []);
    }

    #[test]
    fn a_full_queue_never_keeps_a_button_down() {
        let mut viewer = Viewer::default();
        viewer.does(mouse(MouseIs::Down, 1.));
        for at in 0..MOST_WAITING * 2 {
            viewer.does(typed(&at.to_string()));
        }
        viewer.does(mouse(MouseIs::Up, 2.));
        viewer.does(mouse(MouseIs::Down, 3.));
        viewer.does(mouse(MouseIs::Up, 3.));
        let (_, inputs) = sent(&mut viewer).unwrap();
        assert_eq!(inputs.len(), MOST_WAITING + 1);
        assert_eq!(inputs.last(), Some(&mouse(MouseIs::Up, 2.)));
    }

    #[test]
    fn what_did_not_arrive_is_dropped_but_every_button_is_let_go_of() {
        let mut viewer = Viewer::default();
        viewer.does(mouse(MouseIs::Down, 1.));
        viewer.does(mouse(MouseIs::Up, 2.));
        let (first, _) = sent(&mut viewer).unwrap();
        viewer.does(typed("a"));
        viewer.does(mouse(MouseIs::Down, 3.));
        viewer.arrived(first, false);
        let (_, inputs) = sent(&mut viewer).unwrap();
        let let_go = [mouse(MouseIs::Up, 2.), mouse(MouseIs::Up, 3.)];
        assert_eq!(inputs, let_go);
        viewer.does(mouse(MouseIs::Up, 4.));
        assert!(viewer.waiting.is_empty());
    }
}
