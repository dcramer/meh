use super::Which;
use meh_link::api::{AgentIsAt, Area, Held, Input, MouseButton, MouseIs, OnScreen, Pointed};
use meh_proto::id::ThreadId;
use meh_screens::{
    mode::Mode,
    note::{Contour, DIMMED, Note, Thing, rounded},
    paint::{FADED, RING, arrow, ripples},
    sight::{
        AgentsHand, GLIDES_FOR, STEPS_FOR, Sight, WHEEL_FOR_A_PINCH, button_for, can_follow,
        is_below, is_following, sees_it_all,
    },
    view::{Keeps, Side, View, by_wheel},
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const CLICKS_FOR: Duration = Duration::from_millis(50);
const SLOWS_BY: f32 = 0.996;
const IS_STILL: f32 = 20.;
const LONGEST_STEP: Duration = Duration::from_millis(50);
const ROUND: f32 = 10.;
const EDGE: f32 = 16.;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Begins,
    Moves,
    Ends,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Does {
    Opens {
        thread: ThreadId,
        by: String,
        id: String,
        #[serde(default)]
        is_calm: bool,
    },
    TakesRoom {
        width: f32,
        height: f32,
        #[serde(default)]
        covered: f32,
    },
    Shows {
        width: f32,
        height: f32,
    },
    Switches {
        to: Mode,
    },
    Follows,
    SeesAll,
    Lands {
        x: f32,
        y: f32,
    },
    Taps {
        x: f32,
        y: f32,
    },
    Holds {
        is: Phase,
        x: f32,
        y: f32,
    },
    Drags {
        is: Phase,
        x: f32,
        y: f32,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
    },
    Scrolls {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        #[serde(default)]
        zooms: bool,
    },
    Pinches {
        by: f32,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    PointsOnTheMap {
        is: Phase,
        x: f32,
        y: f32,
    },
    Writes {
        text: String,
    },
    Closes,
    Stops,
    Goes,
}

#[derive(Debug, PartialEq)]
pub enum Wants {
    Uses(Input),
    AsksAbout(Side),
    Keeps(String),
}

#[derive(Debug, Serialize)]
pub struct Drawn {
    view: Option<View>,
    goes_on: bool,
    mode: Mode,
    modes: Vec<Mode>,
    looks: bool,
    can_follow: bool,
    follows: bool,
    sees_all: bool,
    above: Vec<String>,
    sees: Option<Area>,
    agent: Option<Agent>,
    note: Option<Noted>,
}

#[derive(Debug, Serialize)]
struct Ring {
    x: f32,
    y: f32,
    radius: f32,
    by: f32,
}

#[derive(Debug, Serialize)]
struct Agent {
    arrow: Contour,
    by: f32,
    rings: Vec<Ring>,
}

#[derive(Debug, Serialize)]
struct Noted {
    role: String,
    name: String,
    text: String,
    is_still: bool,
    dims: f32,
    holes: Vec<Contour>,
    lines: Vec<Contour>,
}

#[derive(Default)]
enum Touch {
    #[default]
    None,
    Presses,
    Moves(Side),
}

struct Fling {
    speed: Side,
    since: Instant,
}

pub struct Glass {
    which: Option<Which>,
    open: Vec<OnScreen>,
    of: Option<ThreadId>,
    is_closed: bool,
    its: OnScreen,
    sight: Sight,
    hand: AgentsHand,
    agent: Option<AgentIsAt>,
    mode: Mode,
    pace: f32,
    landed: Side,
    touch: Touch,
    pressed: Option<(Side, Instant)>,
    typed_at: Option<Side>,
    fling: Option<Fling>,
    stopped_a_fling: bool,
    asked: Vec<Side>,
    note: Option<Note>,
    has_moved: bool,
    unsaid: String,
    is_held: watch::Sender<bool>,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            which: None,
            open: vec![],
            of: None,
            is_closed: false,
            its: OnScreen::default(),
            sight: Sight::default(),
            hand: AgentsHand::default(),
            agent: None,
            mode: Mode::default(),
            pace: 1.,
            landed: (0., 0.),
            touch: Touch::None,
            pressed: None,
            typed_at: None,
            fling: None,
            stopped_a_fling: false,
            asked: vec![],
            note: None,
            has_moved: false,
            unsaid: String::new(),
            is_held: watch::Sender::new(false),
        }
    }
}

impl Glass {
    pub fn is_held(&self) -> watch::Receiver<bool> {
        self.is_held.subscribe()
    }

    pub fn which(&self) -> Option<&Which> {
        self.which.as_ref()
    }

    pub fn has_open(&mut self, thread: ThreadId, open: &[OnScreen]) {
        (self.of, self.open) = (Some(thread), open.to_vec());
        self.finds_its();
    }

    fn finds_its(&mut self) {
        let Some((thread, by, id)) = &self.which else {
            return;
        };
        if self.of != Some(*thread) {
            return;
        }
        let mut open = self.open.iter();
        let its = open.find(|it| (&it.by, &it.id) == (by, id)).cloned();
        self.is_closed = its.is_none();
        let is_first = self.its.id.is_empty();
        self.its = its.unwrap_or_else(|| std::mem::take(&mut self.its));
        if self.is_closed {
            (self.touch, self.pressed) = (Touch::None, None);
        }
        let stays = self.is_closed && self.note.is_some();
        if !stays && !self.modes().contains(&self.mode) {
            self.closes();
            self.mode = Mode::Observe;
        }
        if is_first {
            self.settles(Duration::ZERO);
        }
    }

    fn modes(&self) -> Vec<Mode> {
        match self.is_closed {
            true => vec![],
            false => Mode::all_of(&self.its),
        }
    }

    pub fn things(&self) -> Vec<String> {
        let things = self.note.iter().flat_map(|note| &note.things);
        things.map(|it| it.said.clone()).collect()
    }

    pub fn agent_is(&mut self, which: &Which, at: Option<AgentIsAt>, now: Instant) {
        if self.which.as_ref() == Some(which) {
            self.agent = at;
            self.agent_moved(now);
        }
    }

    fn agent_moved(&mut self, now: Instant) {
        let Some(AgentIsAt { x, y, clicks }) = self.agent.filter(|_| self.note.is_none()) else {
            return;
        };
        self.hand.is_now((x, y), clicks, now, self.pace);
        if self.mode != Mode::Interact && self.sight.keeps == Keeps::Agent {
            self.settles(GLIDES_FOR);
        }
    }

    pub fn found(&mut self, which: &Which, at: Side, pointed: Option<Pointed>, unsaid: &str) {
        let asked = self.asked.iter().position(|asked| *asked == at);
        let Some(asked) = asked.filter(|_| self.which.as_ref() == Some(which)) else {
            return;
        };
        self.asked.remove(asked);
        let Some(thing) = pointed.and_then(Thing::read) else {
            return self.closes_the_note();
        };
        match &mut self.note {
            Some(note) => note.takes(thing),
            None => {
                unsaid.clone_into(&mut self.unsaid);
                self.note = Some(Note::new(thing, at));
            }
        }
        let is_empty = |note: &Note| note.things.is_empty();
        if self.note.as_ref().is_some_and(is_empty) {
            return self.closes_the_note();
        }
        self.has_moved = false;
        self.settles(STEPS_FOR);
    }

    pub fn was_sent(&mut self, which: &Which) {
        if self.which.as_ref() == Some(which) {
            self.unsaid.clear();
            self.closes();
        }
    }

    fn closes(&mut self) {
        self.asked.clear();
        self.closes_the_note();
    }

    fn closes_the_note(&mut self) {
        if self.note.take().is_some() {
            (self.has_moved, self.fling) = (false, None);
            self.settles(STEPS_FOR);
            self.agent_moved(Instant::now());
        }
    }

    fn belongs_at(&self) -> Option<View> {
        let (fits, aim) = (self.sight.fits()?, self.sight.aim());
        if let Some((note, view)) = self.note.as_ref().zip(aim) {
            return Some(match self.has_moved {
                true => fits.held(view),
                false => above_the_note(note, view, fits.room, |at| fits.on(at, view.zoom)),
            });
        }
        let agent = self.hand.at();
        let to = self.sight.belongs_at(&self.its, self.mode, agent)?;
        let typed_at = self.typed_at.filter(|_| self.mode == Mode::Interact);
        let is_hidden = |at: &Side| to.shows(*at).1 > fits.room.1 - EDGE;
        Some(match typed_at.filter(is_hidden) {
            Some(at) => fits.on(at, to.zoom),
            None => to,
        })
    }

    fn settles(&mut self, lasts: Duration) {
        if let Some(to) = self.belongs_at() {
            self.sight.glides(to, lasts.mul_f32(self.pace));
        }
    }

    fn mouse(&self, is: MouseIs, (x, y): Side) -> Wants {
        Wants::Uses(Input::Mouse {
            is,
            x,
            y,
            button: Some(MouseButton::Left),
            clicks: 1,
            held: Held::default(),
            on: self.size(),
        })
    }

    fn size(&self) -> Option<(u32, u32)> {
        let (width, height) = self.sight.its;
        Some((width as u32, height as u32))
    }

    fn wheel(&self, (x, y): Side, (dx, dy): Side) -> Wants {
        Wants::Uses(Input::Wheel {
            x,
            y,
            dx,
            dy,
            held: Held::default(),
            on: self.size(),
        })
    }

    fn moves(&mut self, by: Side, on: Side) -> Option<Wants> {
        self.has_moved = true;
        let reaches = self.mode.scrolls(&self.its) && self.note.is_none();
        let by = self.sight.scrolls(by, reaches)?;
        Some(self.wheel(on, by))
    }

    fn lifts(&mut self) -> Option<Wants> {
        let (at, _) = self.pressed.take()?;
        Some(self.mouse(MouseIs::Up, at))
    }

    fn lets_go(&mut self) -> Vec<Wants> {
        let holds = matches!(self.touch, Touch::Presses);
        self.touch = Touch::None;
        let at = self.sight.nearest(self.landed).filter(|_| holds);
        let up = at.map(|at| self.mouse(MouseIs::Up, at));
        self.lifts().into_iter().chain(up).collect()
    }

    fn keeps(&mut self, keeps: Keeps) -> Option<Wants> {
        self.closes();
        self.fling = None;
        self.sight.keeps = keeps;
        let button = button_for(&self.its, keeps);
        self.settles(GLIDES_FOR / 2);
        button.map(|button| {
            Wants::Uses(Input::Press {
                button,
                choice: None,
            })
        })
    }

    pub fn does(&mut self, does: Does, now: Instant) -> Vec<Wants> {
        let mut wants = vec![];
        match does {
            Does::Opens {
                thread,
                by,
                id,
                is_calm,
            } => {
                *self = Self {
                    which: Some((thread, by, id)),
                    open: std::mem::take(&mut self.open),
                    of: self.of,
                    is_held: std::mem::take(&mut self.is_held),
                    pace: if is_calm { 0. } else { 1. },
                    ..Self::default()
                };
                self.finds_its();
            }
            Does::TakesRoom {
                width,
                height,
                covered,
            } => {
                let room = (width, (height - covered).max(0.));
                if self.sight.room != room {
                    self.sight.room = room;
                    self.settles(STEPS_FOR);
                }
            }
            Does::Shows { width, height } => {
                if self.sight.its != (width, height) {
                    self.sight.its = (width, height);
                    self.settles(Duration::ZERO);
                }
            }
            Does::Switches { to } => {
                if self.mode != to && self.modes().contains(&to) {
                    self.closes();
                    wants.extend(self.lets_go());
                    (self.mode, self.typed_at, self.fling) = (to, None, None);
                    self.sight.stops();
                    self.settles(STEPS_FOR);
                }
            }
            Does::Follows => wants.extend(self.keeps(Keeps::Agent)),
            Does::SeesAll => wants.extend(self.keeps(Keeps::All)),
            Does::Lands { x, y } => {
                self.landed = (x, y);
                self.stopped_a_fling = self.fling.take().is_some();
                if let Some(note) = &mut self.note {
                    note.is_still = false;
                }
            }
            Does::Taps { x, y } => wants.extend(self.taps((x, y), now)),
            Does::Holds { is, x, y } => {
                let interacts = self.mode == Mode::Interact;
                let Some(at) = self.sight.nearest((x, y)).filter(|_| interacts) else {
                    return wants;
                };
                if matches!(is, Phase::Begins) {
                    (self.touch, self.typed_at) = (Touch::Presses, Some(at));
                    wants.push(self.mouse(MouseIs::Down, at));
                } else {
                    wants = self.drags(is, (x, y), (0., 0.), now);
                }
            }
            Does::Drags { is, x, y, dx, dy } => {
                wants = self.drags(is, (x, y), (dx, dy), now);
            }
            Does::Scrolls {
                x,
                y,
                dx,
                dy,
                zooms,
            } => {
                let Some(on) = self.sight.nearest((x, y)) else {
                    return wants;
                };
                if self.its.looks {
                    let turns = self.note.is_none();
                    wants.extend(turns.then(|| self.wheel(on, (-dx, -dy))));
                } else if zooms && self.mode != Mode::Interact {
                    self.has_moved = true;
                    self.sight.zooms(by_wheel(dy), Some((x, y)), Duration::ZERO);
                } else {
                    wants.extend(self.moves((dx, dy), on));
                }
            }
            Does::Pinches { by, x, y, dx, dy } if by > 0. => {
                if self.its.looks {
                    let on = self.sight.nearest((x, y));
                    let on = on.filter(|_| self.note.is_none());
                    wants.extend(on.map(|on| self.wheel(on, (0., -by.ln() * WHEEL_FOR_A_PINCH))));
                } else {
                    self.has_moved = true;
                    self.sight.moves((dx, dy));
                    self.sight.zooms(by, Some((x, y)), Duration::ZERO);
                }
            }
            Does::Pinches { .. } => {}
            Does::PointsOnTheMap { is, x, y } => {
                let lasts = match is {
                    Phase::Begins => STEPS_FOR.mul_f32(self.pace),
                    Phase::Moves => Duration::ZERO,
                    Phase::Ends => return wants,
                };
                (self.has_moved, self.fling) = (true, None);
                self.sight.goes_on_the_map((x, y), lasts);
            }
            Does::Writes { text } => {
                self.unsaid.clone_from(&text);
                wants.push(Wants::Keeps(text));
            }
            Does::Closes => self.closes(),
            Does::Stops => {
                self.fling = None;
                wants.extend(self.lets_go());
            }
            Does::Goes => {
                let is_due = |(_, since): &(Side, Instant)| now - *since >= CLICKS_FOR;
                if self.pressed.as_ref().is_some_and(is_due) {
                    wants.extend(self.lifts());
                }
                wants.extend(self.flies(now));
                self.sight.goes_on(now);
            }
        }
        if self.is_closed {
            wants.retain(|want| matches!(want, Wants::Keeps(_)));
        }
        wants
    }

    fn taps(&mut self, at: Side, now: Instant) -> Vec<Wants> {
        if self.stopped_a_fling {
            return vec![];
        }
        let Some(place) = self.sight.finds(at) else {
            self.closes();
            return vec![];
        };
        if self.mode == Mode::Interact {
            let lifted = self.lifts().into_iter();
            self.typed_at = Some(place);
            self.pressed = Some((place, now));
            return lifted.chain([self.mouse(MouseIs::Down, place)]).collect();
        }
        let annotates = self.mode == Mode::Annotate;
        if annotates {
            self.asked.push(place);
        }
        let asks = (annotates || self.its.looks).then_some(Wants::AsksAbout(place));
        asks.into_iter().collect()
    }

    fn drags(&mut self, is: Phase, at: Side, by: Side, now: Instant) -> Vec<Wants> {
        let nearest = self.sight.nearest(at);
        match (is, &self.touch) {
            (Phase::Begins, _) if self.its.looks => {
                let began = self.sight.nearest(self.landed).zip(nearest);
                let Some((from, to)) = began.filter(|_| self.note.is_none()) else {
                    return vec![];
                };
                (self.touch, self.sight.keeps) = (Touch::Presses, Keeps::Still);
                vec![
                    self.mouse(MouseIs::Down, from),
                    self.mouse(MouseIs::Moved, to),
                ]
            }
            (Phase::Begins, _) => {
                self.fling = None;
                self.touch = self
                    .sight
                    .nearest(self.landed)
                    .map_or(Touch::None, Touch::Moves);
                vec![]
            }
            (Phase::Moves, Touch::Presses) => {
                self.landed = at;
                let moved = nearest.map(|at| self.mouse(MouseIs::Moved, at));
                moved.into_iter().collect()
            }
            (Phase::Moves, Touch::Moves(on)) => {
                let on = *on;
                self.moves(by, on).into_iter().collect()
            }
            (Phase::Ends, Touch::Presses) => {
                self.landed = at;
                self.lets_go()
            }
            (Phase::Ends, Touch::Moves(_)) => {
                self.fling = Some(Fling {
                    speed: by,
                    since: now,
                });
                vec![]
            }
            (_, Touch::None) => vec![],
        }
    }

    fn flies(&mut self, now: Instant) -> Option<Wants> {
        let Fling { speed, since } = self.fling.take()?;
        let Touch::Moves(on) = self.touch else {
            return None;
        };
        let passed = now.saturating_duration_since(since).min(LONGEST_STEP);
        let passed = passed.as_secs_f32();
        let slower = SLOWS_BY.powf(passed * 1000.);
        let speed = (speed.0 * slower, speed.1 * slower);
        if speed.0.hypot(speed.1) < IS_STILL {
            return None;
        }
        self.fling = Some(Fling { speed, since: now });
        self.moves((speed.0 * passed, speed.1 * passed), on)
    }

    pub fn drawn(&mut self, now: Instant) -> Drawn {
        let view = self.sight.view();
        let note = self.note.as_ref();
        let is_still = note.is_some_and(|note| note.is_still);
        self.is_held
            .send_if_modified(|held| std::mem::replace(held, is_still) != is_still);
        let is_dimming = note.is_some_and(|note| note.dims(now, self.pace) < 1.);
        let goes_on = is_dimming
            || self.pressed.is_some()
            || self.fling.is_some()
            || self.sight.aim() != view
            || self.hand.goes_on(now, self.pace);
        let above = self.its.buttons.iter().map(|it| &it.id);
        let above = above.filter(|id| !is_below(&self.its, id));
        let its = self.sight.its;
        let part = |part: Area| Area {
            x: part.x / its.0,
            y: part.y / its.1,
            width: part.width / its.0,
            height: part.height / its.1,
        };
        let sees = self.sight.sees().filter(|_| !self.its.looks);
        Drawn {
            view,
            goes_on,
            mode: self.mode,
            modes: self.modes(),
            looks: self.its.looks,
            can_follow: !self.is_closed && can_follow(&self.its),
            follows: is_following(&self.its, self.sight.keeps),
            sees_all: sees_it_all(&self.its, self.sight.keeps),
            above: above.cloned().collect(),
            sees: sees.map(part),
            agent: view.and_then(|view| self.draws_the_agent(view, now)),
            note: self
                .note
                .as_ref()
                .zip(view)
                .map(|(note, view)| self.draws_the_note(note, view, now)),
        }
    }

    fn draws_the_agent(&self, view: View, now: Instant) -> Option<Agent> {
        let at = self.hand.shows(now, self.pace);
        let at = view.shows(at.filter(|_| !self.its.looks)?);
        let is_yours = self.mode == Mode::Interact || self.note.is_some();
        let by = if is_yours { FADED } else { 1. };
        let ripple = self.hand.ripple(now, self.pace).zip(self.hand.at());
        let ripple = ripple.map(|(done, clicked)| {
            let (x, y) = view.shows(clicked);
            Ring {
                x,
                y,
                radius: ripples(done),
                by: by * (1. - done),
            }
        });
        let finger = self.its.touch.then_some(Ring {
            x: at.0,
            y: at.1,
            radius: RING,
            by,
        });
        Some(Agent {
            arrow: match self.its.touch {
                true => vec![],
                false => arrow(at),
            },
            by,
            rings: ripple.into_iter().chain(finger).collect(),
        })
    }

    fn draws_the_note(&self, note: &Note, view: View, now: Instant) -> Noted {
        let (role, name) = note.says();
        let mut holes = note.holes(view);
        if !holes.is_empty() {
            let (x, y) = view.shows((0., 0.));
            let (width, height) = self.sight.its;
            let edge = Area {
                x,
                y,
                width: width * view.zoom,
                height: height * view.zoom,
            };
            holes.insert(0, rounded(edge, ROUND));
        }
        Noted {
            role,
            name,
            text: self.unsaid.clone(),
            is_still: note.is_still,
            dims: DIMMED * note.dims(now, self.pace),
            holes,
            lines: note.lines(view),
        }
    }
}

fn above_the_note(note: &Note, view: View, room: Side, on: impl Fn(Side) -> View) -> View {
    let its = note.around(View {
        x: 0.,
        y: 0.,
        zoom: 1.,
    });
    let highest = its.y + (room.1 / 2. - EDGE) / view.zoom;
    let middle = (its.x + its.width / 2., its.y + its.height / 2.);
    on((middle.0, middle.1.min(highest)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::LazyLock;

    static THREAD: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(1));

    fn which() -> Which {
        (*THREAD, "browser".to_owned(), "a".to_owned())
    }

    fn does(glass: &mut Glass, does: Value, now: Instant) -> Vec<Value> {
        let does = serde_json::from_value(does).expect("it's known");
        let wants = glass.does(does, now).into_iter();
        let said = wants.map(|want| match want {
            Wants::Uses(input) => json!(input),
            Wants::AsksAbout((x, y)) => json!({"asks": [x, y]}),
            Wants::Keeps(text) => json!({"keeps": text}),
        });
        said.collect()
    }

    fn glass(its: OnScreen, now: Instant) -> Glass {
        let mut glass = Glass::default();
        let (thread, by, id) = which();
        let its = OnScreen {
            by: by.clone(),
            id: id.clone(),
            ..its
        };
        glass.has_open(thread, &[its]);
        for asked in [
            json!({"do": "opens", "thread": thread, "by": by, "id": id, "is_calm": true}),
            json!({"do": "takes_room", "width": 400, "height": 480}),
            json!({"do": "shows", "width": 1280, "height": 800}),
        ] {
            does(&mut glass, asked, now);
        }
        glass
    }

    fn page() -> OnScreen {
        OnScreen {
            points: true,
            ..OnScreen::default()
        }
    }

    fn thing(name: &str, x: f32, y: f32) -> Option<Pointed> {
        let area = Area {
            x,
            y,
            width: 100.,
            height: 40.,
        };
        Some(Pointed {
            said: format!("button \"{name}\""),
            area: Some(area),
            ..Pointed::default()
        })
    }

    fn taps(glass: &mut Glass, now: Instant) -> Side {
        let tap = json!({"do": "taps", "x": 200, "y": 100});
        let does = serde_json::from_value(tap).unwrap();
        match glass.does(does, now)[..] {
            [Wants::AsksAbout(at)] => at,
            ref wants => panic!("it asks one thing: {wants:?}"),
        }
    }

    #[test]
    fn it_opens_observing_and_goes_with_the_agent_until_you_drag() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        let zoom = glass.sight.view().unwrap().zoom;
        assert!((zoom - 0.6).abs() < 0.001, "it fills the room");
        let at = |x| {
            Some(AgentIsAt {
                x,
                y: 400.,
                clicks: 0,
            })
        };
        glass.agent_is(&which(), at(640.), now);
        let there = glass.sight.view().unwrap();
        assert!((there.shows((640., 400.)).0 - 200.).abs() < 0.01);
        assert_eq!(glass.drawn(now).agent.unwrap().by, 1.);

        does(&mut glass, json!({"do": "lands", "x": 200, "y": 200}), now);
        let drag = |is: &str, dx: f32| json!({"do": "drags", "is": is, "x": 200, "y": 200, "dx": dx, "dy": 9});
        does(&mut glass, drag("begins", 0.), now);
        assert!(does(&mut glass, drag("moves", 30.), now).is_empty());
        let dragged = glass.sight.view().unwrap();
        assert!((dragged.x - there.x - 30.).abs() < 0.01);
        glass.agent_is(&which(), at(1200.), now);
        assert_eq!(glass.sight.view(), Some(dragged));
        assert!(!glass.drawn(now).follows);
        does(&mut glass, json!({"do": "follows"}), now);
        assert_ne!(glass.sight.view(), Some(dragged));
    }

    #[test]
    fn a_phone_is_shown_whole_also_when_its_picture_comes_first() {
        let now = Instant::now();
        let mut glass = Glass::default();
        let (thread, by, id) = which();
        for asked in [
            json!({"do": "opens", "thread": thread, "by": by, "id": id}),
            json!({"do": "takes_room", "width": 433, "height": 420}),
            json!({"do": "shows", "width": 411, "height": 923}),
        ] {
            does(&mut glass, asked, now);
        }
        let phone = OnScreen {
            by,
            id,
            touch: true,
            ..OnScreen::default()
        };
        glass.has_open(thread, &[phone]);
        assert_eq!(
            glass.sight.view(),
            Some(glass.sight.fits().unwrap().whole())
        );
    }

    #[test]
    fn a_tap_does_nothing_until_you_annotate_or_interact() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        let tap = json!({"do": "taps", "x": 200, "y": 240});
        assert!(does(&mut glass, tap.clone(), now).is_empty());
        does(&mut glass, json!({"do": "switches", "to": "annotate"}), now);
        let asked = does(&mut glass, tap.clone(), now);
        assert_eq!(asked.len(), 1);
        assert!(asked[0]["asks"].is_array(), "{asked:?}");
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        assert_eq!(does(&mut glass, tap.clone(), now)[0]["is"], "down");
        assert!(does(&mut glass, json!({"do": "goes"}), now).is_empty());
        assert!(glass.drawn(now).goes_on);
        let again = does(&mut glass, tap, now);
        let is: Vec<_> = again.iter().map(|it| &it["is"]).collect();
        assert_eq!(is, ["up", "down"]);
        let lifted = does(&mut glass, json!({"do": "goes"}), now + CLICKS_FOR);
        assert_eq!(lifted[0]["is"], "up");
        assert!(!glass.drawn(now).goes_on);
    }

    #[test]
    fn a_drag_scrolls_the_page_only_while_you_interact_and_a_fling_ends() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        does(&mut glass, json!({"do": "lands", "x": 200, "y": 200}), now);
        let drag = |is: &str, dy: f32| json!({"do": "drags", "is": is, "x": 200, "y": 200, "dx": 0, "dy": dy});
        does(&mut glass, drag("begins", 0.), now);
        let scrolled = does(&mut glass, drag("moves", -30.), now);
        assert_eq!(scrolled[0]["do"], "wheel");
        assert!((scrolled[0]["dy"].as_f64().unwrap() - 50.).abs() < 0.01);
        does(&mut glass, drag("ends", -900.), now);
        let mut later = now;
        let flown = (0..1000).take_while(|_| {
            later += Duration::from_millis(16);
            does(&mut glass, json!({"do": "goes"}), later).len() == 1
        });
        assert!((10..200).contains(&flown.count()));
        assert!(glass.fling.is_none());

        does(&mut glass, drag("begins", 0.), now);
        does(&mut glass, drag("ends", -900.), now);
        does(&mut glass, json!({"do": "lands", "x": 9, "y": 9}), now);
        let tap = json!({"do": "taps", "x": 200, "y": 240});
        assert!(does(&mut glass, tap, now).is_empty(), "it only stops it");
    }

    #[test]
    fn a_page_scrolls_while_you_observe_until_you_write_a_note() {
        let now = Instant::now();
        let its = OnScreen {
            scrolls: true,
            ..page()
        };
        let mut glass = glass(its, now);
        does(&mut glass, json!({"do": "lands", "x": 200, "y": 200}), now);
        let drag = |is: &str, dy: f32| json!({"do": "drags", "is": is, "x": 200, "y": 200, "dx": 0, "dy": dy});
        does(&mut glass, drag("begins", 0.), now);
        let scrolled = does(&mut glass, drag("moves", -30.), now);
        assert!((scrolled[0]["dy"].as_f64().unwrap() - 50.).abs() < 0.01);
        assert!(glass.drawn(now).follows, "the picture stayed");

        let before = glass.sight.view().unwrap();
        let wheel = |zooms: bool| json!({"do": "scrolls", "x": 200, "y": 200, "dx": 0, "dy": -30, "zooms": zooms});
        assert_eq!(does(&mut glass, wheel(false), now)[0]["do"], "wheel");
        assert_eq!(glass.sight.view(), Some(before));
        let pinch = json!({"do": "pinches", "by": 2, "x": 200, "y": 0, "dx": 0, "dy": 0});
        assert!(does(&mut glass, pinch, now).is_empty());
        assert!(glass.sight.view().unwrap().zoom > before.zoom);
        assert!(
            does(&mut glass, drag("moves", -30.), now).is_empty(),
            "the picture goes first"
        );
        assert!(does(&mut glass, wheel(true), now).is_empty());

        does(&mut glass, json!({"do": "switches", "to": "annotate"}), now);
        let at = taps(&mut glass, now);
        glass.found(&which(), at, thing("Buy", 600., 400.), "");
        does(&mut glass, drag("begins", 0.), now);
        assert!(does(&mut glass, drag("moves", -900.), now).is_empty());
        does(&mut glass, drag("ends", -900.), now);
        does(&mut glass, json!({"do": "closes"}), now);
        let later = now + Duration::from_millis(16);
        assert!(does(&mut glass, json!({"do": "goes"}), later).is_empty());
    }

    #[test]
    fn a_note_adds_what_you_tap_and_stands_clear_of_it() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        glass.found(&which(), (0., 0.), thing("Early", 0., 0.), "");
        assert!(glass.note.is_none(), "nobody asked");
        does(&mut glass, json!({"do": "switches", "to": "annotate"}), now);
        let finds = |glass: &mut Glass, thing, unsaid: &str| {
            let at = taps(glass, now);
            glass.found(&which(), at, thing, unsaid);
        };
        finds(&mut glass, thing("Buy", 600., 700.), "Make it");
        let room = json!({"do": "takes_room", "width": 400, "height": 300, "covered": 90});
        does(&mut glass, room, now);
        let shown = glass.sight.view().unwrap().shows((650., 720.));
        assert!(shown.1 < 210., "{shown:?}");
        let drawn = json!(glass.drawn(now));
        assert_eq!(drawn["note"]["text"], "Make it");
        assert_eq!(drawn["note"]["is_still"], true);
        let holes = &drawn["note"]["holes"];
        assert_eq!(holes.as_array().unwrap().len(), 2);
        let sides = holes[0].as_array().unwrap().iter();
        let sides: Vec<_> = sides.map(|at| at[0].as_f64().unwrap()).collect();
        let is_past = |edge: &dyn Fn(f64) -> bool| sides.iter().any(|at| edge(*at));
        assert!(is_past(&|at| at < 0.) && is_past(&|at| at > 400.));

        does(&mut glass, json!({"do": "lands", "x": 200, "y": 90}), now);
        assert_eq!(json!(glass.drawn(now))["note"]["is_still"], false);
        finds(&mut glass, thing("Price", 600., 500.), "Other");
        assert_eq!(glass.things().len(), 2);
        assert_eq!(glass.unsaid, "Make it");
        finds(&mut glass, thing("Price", 600., 500.), "");
        finds(&mut glass, thing("Buy", 600., 700.), "");
        assert!(glass.note.is_none(), "nothing is left");

        finds(&mut glass, thing("Buy", 600., 700.), "");
        does(&mut glass, json!({"do": "switches", "to": "observe"}), now);
        assert!(glass.note.is_none(), "it ends with the mode");
    }

    #[test]
    fn what_you_only_look_at_turns_and_comes_closer() {
        let now = Instant::now();
        let looks = OnScreen {
            looks: true,
            ..OnScreen::default()
        };
        let mut glass = glass(looks, now);
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        assert_eq!(glass.mode, Mode::Observe);
        let at = taps(&mut glass, now);
        glass.found(&which(), at, thing("Cube", 600., 400.), "");
        assert!(glass.note.is_none(), "it only turns to the side you tapped");
        assert_eq!(
            json!(glass.drawn(now))["modes"],
            json!(["observe", "annotate"])
        );
        does(&mut glass, json!({"do": "lands", "x": 200, "y": 200}), now);
        let drag = |is: &str| json!({"do": "drags", "is": is, "x": 210, "y": 200});
        let begun = does(&mut glass, drag("begins"), now);
        let is: Vec<_> = begun.iter().map(|it| &it["is"]).collect();
        assert_eq!(is, ["down", "moved"]);
        assert_eq!(does(&mut glass, json!({"do": "stops"}), now)[0]["is"], "up");
        let pinch = json!({"do": "pinches", "by": 1.5, "x": 200, "y": 200, "dx": 0, "dy": 0});
        let closer = does(&mut glass, pinch, now);
        assert!(closer[0]["dy"].as_f64().unwrap() < 0.);
        assert!(json!(glass.drawn(now))["sees"].is_null());
    }

    #[test]
    fn an_answer_goes_with_the_tap_that_asked() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        does(&mut glass, json!({"do": "switches", "to": "annotate"}), now);
        let taps_at = |glass: &mut Glass, y: f32| {
            let tap = json!({"do": "taps", "x": 200, "y": y});
            let asked = does(glass, tap, now)[0]["asks"].clone();
            serde_json::from_value::<Side>(asked).unwrap()
        };
        let before = taps_at(&mut glass, 60.);
        does(&mut glass, json!({"do": "closes"}), now);
        let nothing = taps_at(&mut glass, 120.);
        let (one, other) = (taps_at(&mut glass, 240.), taps_at(&mut glass, 300.));
        glass.found(&which(), before, thing("Before", 0., 0.), "");
        glass.found(&which(), nothing, None, "");
        assert!(glass.note.is_none());
        glass.found(&which(), one, thing("Buy", 600., 400.), "");
        glass.found(&which(), other, thing("Price", 600., 500.), "");
        assert_eq!(glass.things().len(), 2);
    }

    #[test]
    fn a_press_ends_with_the_mode_and_where_the_finger_is() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        let hold = |is: &str, y: f32| json!({"do": "holds", "is": is, "x": 200, "y": y});
        let down = does(&mut glass, hold("begins", 100.), now);
        assert_eq!(down[0]["is"], "down");
        let moved = does(&mut glass, hold("moves", 160.), now);
        let up = does(&mut glass, json!({"do": "switches", "to": "observe"}), now);
        assert_eq!((up.len(), &up[0]["is"]), (1, &json!("up")));
        assert_eq!(up[0]["y"], moved[0]["y"]);
        assert!(does(&mut glass, hold("ends", 160.), now).is_empty());
    }

    #[test]
    fn a_closed_screen_takes_nothing_but_keeps_the_note_you_write() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        let open = glass.open.clone();
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        glass.has_open(*THREAD, &[]);
        let drawn = json!(glass.drawn(now));
        assert_eq!(
            (&drawn["mode"], &drawn["modes"]),
            (&json!("observe"), &json!([]))
        );
        assert_eq!(drawn["can_follow"], false);

        glass.has_open(*THREAD, &open);
        does(&mut glass, json!({"do": "switches", "to": "annotate"}), now);
        let at = taps(&mut glass, now);
        glass.found(&which(), at, thing("Buy", 600., 400.), "");
        glass.has_open(*THREAD, &[]);
        assert_eq!(glass.things().len(), 1);
        let kept = does(&mut glass, json!({"do": "writes", "text": "Blue"}), now);
        assert_eq!(kept, [json!({"keeps": "Blue"})]);
    }

    #[test]
    fn what_you_tapped_stays_above_the_keyboard() {
        let now = Instant::now();
        let mut glass = glass(page(), now);
        does(&mut glass, json!({"do": "switches", "to": "interact"}), now);
        does(&mut glass, json!({"do": "taps", "x": 200, "y": 450}), now);
        let place = glass.typed_at.unwrap();
        let room = json!({"do": "takes_room", "width": 400, "height": 200});
        does(&mut glass, room, now);
        let shown = glass.sight.view().unwrap().shows(place);
        assert!((0. ..200.).contains(&shown.1), "{shown:?}");
    }
}
