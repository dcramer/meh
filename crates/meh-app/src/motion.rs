use gpui_kit::{base::motion::Easing, prelude::FluentBuilder as _, *};
use meh_client::sidebar::{ring_round_ms, ring_turn};
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

pub const QUICK: Duration = Duration::from_millis(120);
pub const USUAL: Duration = Duration::from_millis(200);
pub const SLOW: Duration = Duration::from_millis(480);
pub const STEP: Duration = Duration::from_millis(40);
#[cfg(test)]
const FLASH: Duration = Duration::from_millis(2400);
const TURN: Duration = Duration::from_millis(1600);
const FRAMES_A_SECOND: f32 = 30.;
#[cfg(test)]
const DIMMEST: f32 = 0.3;
const IN_TURN: usize = 6;
pub const RISE: f32 = 6.;
const CURVE: [f32; 4] = [0.2, 0.8, 0.2, 1.];
const STIFF: f32 = 1200.;
const RING_PIECE_MS: u64 = 300;

pub struct Pace(pub f32);
impl Global for Pace {}

#[cfg(debug_assertions)]
pub const SLOWER: f32 = 6.;

pub fn pace(cx: &App) -> f32 {
    cx.try_global::<Pace>().map_or(1., |pace| pace.0)
}

pub fn paced(length: Duration, cx: &App) -> Duration {
    length.mul_f32(pace(cx))
}

pub fn curve() -> impl Fn(f32) -> f32 + 'static {
    let [x1, y1, x2, y2] = CURVE;
    let curve = Easing::cubic_bezier(x1, y1, x2, y2).ok();
    move |at| curve.as_ref().map_or(at, |curve| curve.sample(at))
}

pub fn arrive<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    length: Duration,
    cx: &App,
) -> AnyElement {
    let arrival = Animation::new(paced(length, cx)).with_easing(curve());
    element
        .with_animation(id, arrival, |element, at| {
            element.opacity(at).top(px(RISE * (1. - at)))
        })
        .into_any_element()
}

pub fn arrive_in_turn<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    turn: usize,
    cx: &App,
) -> AnyElement {
    let wait = STEP * turn.min(IN_TURN) as u32;
    let all = wait + USUAL;
    let (wait, curve) = (wait.as_secs_f32() / all.as_secs_f32(), curve());
    let arrival = Animation::new(paced(all, cx))
        .with_easing(move |at| curve(((at - wait) / (1. - wait)).clamp(0., 1.)));
    element
        .with_animation(id, arrival, |element, at| {
            element.opacity(at).top(px(RISE * (1. - at)))
        })
        .into_any_element()
}

pub fn leave<E: Styled + IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    cx: &App,
) -> AnyElement {
    let leaving = Animation::new(paced(QUICK, cx)).with_easing(curve());
    element
        .with_animation(id, leaving, |element, at| element.opacity(1. - at))
        .into_any_element()
}

pub fn follow<E: IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    value: f32,
    draw: impl FnOnce(E, f32) -> E + 'static,
    cx: &App,
) -> AnyElement {
    let stiff = STIFF / pace(cx).powi(2);
    let spring = SpringConfig::new(stiff, 2. * stiff.sqrt(), 1.);
    element
        .with_spring(id, SpringAnimation::new(spring).to(value), draw)
        .into_any_element()
}

pub fn pop(icon: Svg, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    let popping = Animation::new(paced(USUAL, cx)).with_easing(curve());
    icon.with_animation(id, popping, |icon, at| {
        let scale = 0.4 + 0.6 * at;
        icon.opacity(at)
            .with_transformation(Transformation::scale(size(scale, scale)))
    })
    .into_any_element()
}

pub fn ripple(dot: AnyElement, colour: Rgba, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    const REACH: f32 = 7.;
    let going = Animation::new(paced(SLOW, cx)).with_easing(curve());
    let ring = div()
        .absolute()
        .rounded_full()
        .border_1()
        .border_color(colour)
        .with_animation(id, going, |ring, at| {
            ring.inset(px(-REACH * at)).opacity(0.8 * (1. - at))
        });
    div()
        .relative()
        .child(dot)
        .when(!cx.reduce_motion(), |place| place.child(ring))
        .into_any_element()
}

pub fn turn(icon: Svg) -> Svg {
    turn_in(icon, TURN)
}

pub fn turn_in(icon: Svg, length: Duration) -> Svg {
    let turning = TimedTransformation::rotation(length, Transformation::default());
    icon.with_timed_transformation(turning.with_max_fps(FRAMES_A_SECOND))
}

pub fn take_turns(ring: Svg, index: usize, count: usize, cx: &App) -> AnyElement {
    let round = ring_round_ms(count);
    let pieces = ring_pieces(round);
    let piece_length = paced(Duration::from_millis(round), cx) / pieces as u32;
    let steps = Animation::new(piece_length * pieces as u32)
        .repeat_synced()
        .with_steps(pieces);
    ring.with_animation("ring", steps, move |ring, at| {
        let piece = (at * pieces as f32).round() as usize;
        let [from, to] = ring_piece(piece, pieces, index, count)
            .map(|(scale, opacity)| Transformation::scale(size(scale, scale)).with_alpha(opacity));
        let there_and_back = TimedTransformation::new(piece_length * 2)
            .from(from)
            .to(to)
            .alternate()
            .with_max_fps(FRAMES_A_SECOND);
        ring.with_timed_transformation(there_and_back)
    })
    .into_any_element()
}

fn ring_pieces(round_ms: u64) -> usize {
    let pairs = round_ms / RING_PIECE_MS / 2;
    pairs.max(1) as usize * 2
}

fn ring_piece(piece: usize, pieces: usize, index: usize, count: usize) -> [(f32, f32); 2] {
    let round = ring_round_ms(count);
    let pose = |piece: usize| {
        let elapsed = round * (piece % pieces) as u64 / pieces as u64;
        ring_turn(elapsed, index, count)
    };
    let is_way_back = piece % 2 == 1;
    match is_way_back {
        false => [pose(piece), pose(piece + 1)],
        true => [pose(piece + 1), pose(piece)],
    }
}

#[derive(Clone, Default)]
pub struct News(Rc<RefCell<HashMap<SharedString, Seen>>>);

struct Seen {
    what: u64,
    changed: Option<Instant>,
    times: u32,
}

impl News {
    pub fn of(
        &self,
        key: impl Into<SharedString>,
        what: impl Hash,
        length: Duration,
        cx: &App,
    ) -> Option<ElementId> {
        self.at(key.into(), what, paced(length, cx), Instant::now())
    }

    fn at(
        &self,
        key: SharedString,
        what: impl Hash,
        length: Duration,
        now: Instant,
    ) -> Option<ElementId> {
        let mut hasher = DefaultHasher::new();
        what.hash(&mut hasher);
        let what = hasher.finish();
        let mut all = self.0.borrow_mut();
        let seen = all.entry(key.clone()).or_insert(Seen {
            what,
            changed: None,
            times: 0,
        });
        if seen.what != what {
            *seen = Seen {
                what,
                changed: Some(now),
                times: seen.times + 1,
            };
        }
        let is_news = seen
            .changed
            .is_some_and(|changed| now.duration_since(changed) < length);
        is_news.then(|| ElementId::NamedInteger(key, seen.times.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn the_page_moves_the_same_way() {
        let page = include_str!("../../../web/conversation/src/style.css");
        let says = |name: &str| {
            let start = page.find(&format!("--{name}: ")).expect(name) + name.len() + 4;
            page[start..].split_once(';').unwrap().0.to_owned()
        };
        let paced = |length: Duration| format!("calc({}ms * var(--pace))", length.as_millis());
        assert_eq!(says("quick"), paced(QUICK));
        assert_eq!(says("usual"), paced(USUAL));
        assert_eq!(says("slow"), paced(SLOW));
        assert_eq!(says("step"), paced(STEP));
        assert_eq!(says("flash"), paced(FLASH));
        assert_eq!(says("dimmest"), DIMMEST.to_string());
        assert_eq!(says("rise"), format!("{RISE}px"));
        let curve = CURVE.map(|value| value.to_string()).join(", ");
        assert_eq!(says("curve"), format!("cubic-bezier({curve})"));
    }

    #[test]
    fn a_ring_in_pieces_stays_close_to_its_turn_also_when_a_frame_is_late() {
        for (index, count) in [(0, 1), (0, 3), (2, 3), (6, 7), (11, 12), (39, 40)] {
            let round = ring_round_ms(count);
            let pieces = ring_pieces(round);
            assert_eq!(pieces % 2, 0);
            let length = round as f32 / pieces as f32;
            let at = |piece: usize, ms: f32| {
                let along = 1. - ((ms / length).rem_euclid(2.) - 1.).abs();
                let [from, to] = ring_piece(piece, pieces, index, count);
                let between = |from: f32, to: f32| from + (to - from) * along;
                (between(from.0, to.0), between(from.1, to.1))
            };
            for piece in 0..pieces {
                for part in 0..13 {
                    let ms = (piece as f32 + part as f32 / 10.) * length;
                    let (scale, opacity) = at(piece, ms);
                    let turn = ring_turn(ms as u64 % round, index, count);
                    let is_late = part > 10;
                    let allowed = if is_late { 0.3 } else { 0.06 };
                    assert!((scale - turn.0).abs() < allowed, "{scale} {ms} {turn:?}");
                    assert!(
                        (opacity - turn.1).abs() < allowed,
                        "{opacity} {ms} {turn:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_a_change_is_news_and_not_for_long() {
        let (news, start) = (News::default(), Instant::now());
        let at = |what: &str, ms: u64| {
            news.at(
                "mark".into(),
                what,
                USUAL,
                start + Duration::from_millis(ms),
            )
        };
        assert_eq!(at("running", 0), None, "the first look");
        assert_eq!(at("running", 10), None);
        let first = at("needs you", 20);
        assert!(first.is_some());
        assert_eq!(at("needs you", 200), first, "the same news");
        assert_eq!(at("needs you", 230), None, "old news");
        let second = at("running", 240);
        assert!(second.is_some() && second != first);
    }
}
