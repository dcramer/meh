//! How things move. Every length, distance and curve is here, and the conversation page
//! has the same ones in `web/conversation/src/style.css`. When to use which is in
//! `docs/motion.md`, and `meh-app --gallery` shows them all.
//!
//! With less motion, everything here shows where it ends up, at once.

use gpui_kit::{base::motion::Easing, prelude::FluentBuilder as _, *};
use meh_client::prefs::{Motion, Prefs};
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

/// It answers you: a menu, a switch, anything leaving.
pub const QUICK: Duration = Duration::from_millis(120);
/// It turned up by itself.
pub const USUAL: Duration = Duration::from_millis(200);
/// It happened once, and it's worth seeing.
pub const SLOW: Duration = Duration::from_millis(480);
/// Between one and the next, when several turn up together.
pub const STEP: Duration = Duration::from_millis(40);
/// Only this many wait for each other, so a long list isn't a long wait.
const IN_TURN: usize = 6;
/// How far something moves as it turns up.
pub const RISE: f32 = 6.;
/// Fast, then settling.
const CURVE: [f32; 4] = [0.2, 0.8, 0.2, 1.];
/// How stiff the spring is that follows a value. It settles in about as long as [`QUICK`].
const STIFF: f32 = 1200.;

/// How much longer everything takes. Only `--slow` and the gallery change it.
pub struct Pace(pub f32);
impl Global for Pace {}

/// Slow enough to look closely.
#[cfg(debug_assertions)]
pub const SLOWER: f32 = 6.;

/// Call at the start and whenever the choice changes. The page is told by `Shell`.
pub fn apply(prefs: &Prefs, cx: &mut App) {
    cx.set_reduce_motion(prefs.motion == Motion::Less || prefs.system_less_motion);
}

pub fn pace(cx: &App) -> f32 {
    cx.try_global::<Pace>().map_or(1., |pace| pace.0)
}

/// How long that really takes. For something that has to wait until it's over.
pub fn paced(length: Duration, cx: &App) -> Duration {
    length.mul_f32(pace(cx))
}

/// From 0 to 1, the way everything here goes.
pub fn curve() -> impl Fn(f32) -> f32 + 'static {
    let [x1, y1, x2, y2] = CURVE;
    let curve = Easing::cubic_bezier(x1, y1, x2, y2).ok();
    move |at| curve.as_ref().map_or(at, |curve| curve.sample(at))
}

/// It turned up: it fades in and rises into place. Once for each time it's put on screen,
/// so its ID has to be new for something new.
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

/// The same for one of several, each a moment after the last.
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

/// It's going. Keep drawing it for [`QUICK`], and then stop.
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

/// Follows a value: a switch, a tick, a meter. It starts where the value is, so only a
/// change moves, and a change halfway turns round from there.
pub fn follow<E: IntoElement + 'static>(
    element: E,
    id: impl Into<ElementId>,
    value: f32,
    draw: impl FnOnce(E, f32) -> E + 'static,
    cx: &App,
) -> AnyElement {
    let stiff = STIFF / pace(cx).powi(2);
    // As little damping as it takes to never go past the end.
    let spring = SpringConfig::new(stiff, 2. * stiff.sqrt(), 1.);
    element
        .with_spring(id, SpringAnimation::new(spring).to(value), draw)
        .into_any_element()
}

/// An icon that has just become true. It grows into place.
pub fn pop(icon: Svg, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    let popping = Animation::new(paced(USUAL, cx)).with_easing(curve());
    icon.with_animation(id, popping, |icon, at| {
        let scale = 0.4 + 0.6 * at;
        icon.opacity(at)
            .with_transformation(Transformation::scale(size(scale, scale)))
    })
    .into_any_element()
}

/// One ring going out from a dot, once. For the one thing that should catch your eye.
pub fn ripple(dot: Div, colour: Rgba, id: impl Into<ElementId>, cx: &App) -> AnyElement {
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
        // It ends up as nothing.
        .when(!cx.reduce_motion(), |place| place.child(ring))
        .into_any_element()
}

/// What changed since it was last drawn. The first look at something is never news, so
/// nothing moves only because you came back to it.
#[derive(Clone, Default)]
pub struct News(Rc<RefCell<HashMap<SharedString, Seen>>>);

struct Seen {
    what: u64,
    changed: Option<Instant>,
    times: u32,
}

impl News {
    /// While `what` is news, the ID to animate it with. It's another one each time.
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
    // GPUI has one of its own.
    use std::prelude::v1::test;

    /// The app and the page are two programs, and they shouldn't feel like it.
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
        assert_eq!(says("rise"), format!("{RISE}px"));
        let curve = CURVE.map(|value| value.to_string()).join(", ");
        assert_eq!(says("curve"), format!("cubic-bezier({curve})"));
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
