use super::*;
use std::{cmp::Reverse, collections::BinaryHeap};

const MBIT: f64 = 1e6 / 8.;

fn ms(ms: f64) -> Duration {
    Duration::from_secs_f64(ms / 1000.)
}

fn on_the_wire(kb: f64) -> usize {
    (kb * 4000. / 3.) as usize + 150
}

struct Way {
    mbit: fn(f64) -> f64,
    one_way: f64,
    kb: fn(f64) -> f64,
    draws: f64,
    decodes: f64,
    wants: fn(f64) -> bool,
}

impl Way {
    fn new(mbit: fn(f64) -> f64, one_way: f64, kb: fn(f64) -> f64) -> Self {
        Self {
            mbit,
            one_way,
            kb,
            draws: 20.,
            decodes: 3.,
            wants: |_| true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Then {
    Looks,
    Drawn { began: u64 },
    Shown { number: u64, began: u64 },
    Told { number: u64, ago: u64 },
    Answered,
}

enum Rule {
    Found(Box<Pace>),
    Fixed(usize, VecDeque<u64>),
}

impl Rule {
    fn has_room(&self, bytes: usize) -> bool {
        match self {
            Self::Found(pace) => pace.has_room(bytes),
            Self::Fixed(most, out) => out.len() < *most,
        }
    }
}

struct Seen {
    at: f64,
    after: f64,
}

struct Went(Vec<Seen>);

impl Went {
    fn between(&self, from: f64, to: f64) -> (f64, f64) {
        let its = self.0.iter().filter(|it| (from..to).contains(&it.at));
        let mut its: Vec<_> = its.map(|it| it.after).collect();
        its.sort_by(f64::total_cmp);
        let a_second = its.len() as f64 / (to - from) * 1000.;
        (its.get(its.len() / 2).copied().unwrap_or(1e9), a_second)
    }
}

fn goes(way: &Way, mut rule: Rule, until: f64) -> (Went, Rule) {
    let micros = |at: f64| (at * 1000.) as u64;
    let start = Instant::now();
    let mut next = BinaryHeap::from([Reverse((0, Then::Looks))]);
    let (mut line_free, mut app_free) = (0_f64, 0_f64);
    let (mut last, mut shown, mut told) = (0, (0, 0), 0);
    let (mut is_drawing, mut is_telling) = (false, false);
    let mut went = vec![];
    while let Some(Reverse((at, then))) = next.pop() {
        let now = at as f64 / 1000.;
        if now > until {
            break;
        }
        let mut comes = |after: f64, then| next.push(Reverse((micros(after), then)));
        let bytes = on_the_wire((way.kb)(now));
        match then {
            Then::Looks => comes(now + 10., Then::Looks),
            Then::Drawn { began } => {
                is_drawing = false;
                last += 1;
                match &mut rule {
                    Rule::Found(pace) => pace.sent(last, bytes, start + ms(now)),
                    Rule::Fixed(_, out) => out.push_back(last),
                }
                line_free = line_free.max(now) + bytes as f64 / ((way.mbit)(now) * MBIT) * 1000.;
                app_free = app_free.max(line_free + way.one_way) + way.decodes;
                comes(
                    app_free,
                    Then::Shown {
                        number: last,
                        began,
                    },
                );
            }
            Then::Shown { number, began } => {
                shown = (number, at);
                let after = now - began as f64 / 1000. + way.one_way;
                went.push(Seen { at: now, after });
            }
            Then::Told { number, ago } => {
                let ago = ms(ago as f64 / 1000.);
                match &mut rule {
                    Rule::Found(pace) => {
                        assert!(pace.drew(&Drawn { number, ago }, start + ms(now)));
                    }
                    Rule::Fixed(_, out) => out.retain(|it| *it > number),
                }
                comes(now + way.one_way, Then::Answered);
            }
            Then::Answered => is_telling = false,
        }
        if !is_telling && shown.0 > told {
            (is_telling, told) = (true, shown.0);
            let (number, ago) = (shown.0, at - shown.1);
            comes(now + way.one_way, Then::Told { number, ago });
        }
        if !is_drawing && (way.wants)(now) && rule.has_room(bytes) {
            is_drawing = true;
            comes(now + way.draws, Then::Drawn { began: at });
        }
    }
    (Went(went), rule)
}

fn finds(way: &Way, until: f64) -> (Went, Box<Pace>) {
    let pace = Box::new(Pace::new(Instant::now()));
    match goes(way, Rule::Found(pace), until) {
        (went, Rule::Found(pace)) => (went, pace),
        (_, Rule::Fixed(..)) => unreachable!(),
    }
}

fn is_clearly_better(this: (f64, f64), that: (f64, f64)) -> bool {
    let is_quicker = this.0 * 1.15 + 5. < that.0;
    let is_as_quick = this.0 < that.0 * 1.15 + 5.;
    let shows_more = this.1 > that.1 * 1.15;
    let shows_as_much = this.1 * 1.15 > that.1;
    is_quicker && shows_as_much || shows_more && is_as_quick
}

#[test]
fn it_finds_what_a_connection_takes_without_being_told() {
    let all = [
        ("10 Mbit/s, large", Way::new(|_| 10., 30., |_| 43.)),
        ("10 Mbit/s, small", Way::new(|_| 10., 30., |_| 12.)),
        ("5 Mbit/s, large", Way::new(|_| 5., 40., |_| 43.)),
        ("5 Mbit/s, small", Way::new(|_| 5., 40., |_| 12.)),
        ("2 Mbit/s", Way::new(|_| 2., 60., |_| 43.)),
        ("far away", Way::new(|_| 50., 100., |_| 43.)),
        ("beside it", Way::new(|_| 500., 1., |_| 43.)),
    ];
    for (name, way) in all {
        let (went, _) = finds(&way, 40000.);
        let its = went.between(12000., 40000.);
        for most in 1..=MOST_PICTURES {
            let (went, _) = goes(&way, Rule::Fixed(most, VecDeque::new()), 8000.);
            let fixed = went.between(3000., 8000.);
            let said = format!("{name}: {its:?}, and with {most} on the way {fixed:?}");
            assert!(!is_clearly_better(fixed, its), "{said}");
        }
    }
}

#[test]
fn it_follows_a_connection_that_gets_worse_and_better() {
    let mbit = |at: f64| match at {
        10000. ..25000. => 2.,
        _ => 10.,
    };
    let (went, _) = finds(&Way::new(mbit, 30., |_| 43.), 60000.);
    let [good, bad, again] =
        [(3000., 10000.), (14000., 25000.), (35000., 60000.)].map(|(a, b)| went.between(a, b));
    assert!(good.0 < 180. && good.1 > 13., "{good:?}");
    assert!(bad.0 < 650. && bad.1 > 2.5, "{bad:?}");
    assert!(again.0 < 180. && again.1 > 13., "{again:?}");
}

#[test]
fn large_pictures_after_small_ones_dont_pile_up() {
    let kb = |at: f64| match at {
        10000. ..20000. => 200.,
        _ => 12.,
    };
    let (went, _) = finds(&Way::new(|_| 5., 40., kb), 40000.);
    let large = went.between(12000., 20000.);
    assert!(large.0 < 1000. && large.1 > 1.5, "{large:?}");
    let small = went.between(25000., 40000.);
    assert!(small.0 < 180. && small.1 > 25., "{small:?}");
}

#[test]
fn a_quiet_screen_says_nothing_about_a_burst() {
    let mut way = Way::new(|_| 5., 40., |_| 43.);
    way.wants = |at| at > 20000. || at % 500. < 10.;
    let (went, _) = finds(&way, 30000.);
    let burst = went.between(20000., 21500.);
    assert!(burst.0 < 400., "{burst:?}");
}

#[test]
fn a_slow_program_isnt_a_slow_connection() {
    let mut way = Way::new(|_| 20., 30., |_| 43.);
    way.draws = 150.;
    let (went, pace) = finds(&way, 20000.);
    assert!(went.between(5000., 20000.).1 > 6.);
    assert_eq!(pace.fits(), None);
}

#[test]
fn a_slow_app_isnt_flooded() {
    let mut way = Way::new(|_| 100., 20., |_| 43.);
    way.decodes = 60.;
    let (went, _) = finds(&way, 20000.);
    let its = went.between(5000., 20000.);
    assert!(its.0 < 300. && its.1 > 14., "{its:?}");
}

#[test]
fn what_fits_is_known_once_pictures_queue_and_not_before() {
    let slow = finds(&Way::new(|_| 5., 40., |_| 43.), 6000.).1.fits();
    let slow = slow.unwrap() / MBIT;
    assert!((2. ..6.).contains(&slow), "{slow} Mbit/s");
    let large = finds(&Way::new(|_| 2., 60., |_| 200.), 30000.).1.fits();
    let large = large.unwrap() / MBIT;
    assert!((0.8..2.5).contains(&large), "{large} Mbit/s");
    let quick = finds(&Way::new(|_| 500., 1., |_| 43.), 6000.).1.fits();
    assert_eq!(quick, None);
}

#[test]
fn time_with_nothing_to_send_isnt_a_slow_connection() {
    let now = Instant::now();
    let mut pace = Pace::new(now);
    let mut sent = 0;
    let mut goes = |from: f64, last_takes: f64| {
        let draws = |pace: &mut Pace, number, at| {
            let ago = Duration::ZERO;
            assert!(pace.drew(&Drawn { number, ago }, now + ms(at)));
        };
        for step in 0..20 {
            let at = from + f64::from(step) * 100.;
            while pace.has_room(50_000) && pace.out.len() < 2 {
                sent += 1;
                pace.sent(sent, 50_000, now + ms(at));
            }
            draws(&mut pace, sent, at + 20.);
        }
        for _ in 0..2 {
            sent += 1;
            pace.sent(sent, 50_000, now + ms(from + 5000.));
        }
        draws(&mut pace, sent, from + 5000. + last_takes);
        pace.fits()
    };
    assert_eq!(goes(0., 20.), None);
    let fits = goes(10_000., 400.);
    assert!(fits.is_none_or(|it| it > MBIT), "{fits:?}");
}

#[test]
fn only_what_is_out_can_be_drawn() {
    let now = Instant::now();
    let mut pace = Pace::new(now);
    let ago = Duration::ZERO;
    assert!(!pace.drew(&Drawn { number: 1, ago }, now));
    pace.sent(5, 1000, now);
    assert!(!pace.has_room(1000));
    for number in [4, 6, u64::MAX] {
        assert!(!pace.drew(&Drawn { number, ago }, now), "{number}");
    }
    assert!(!pace.has_room(1000));
    pace.sent(8, 1000, now);
    assert!(!pace.drew(&Drawn { number: 7, ago }, now), "it skipped 7");
    let long_ago = Duration::from_secs(100_000_000);
    assert!(pace.drew(
        &Drawn {
            number: 5,
            ago: long_ago
        },
        now + ms(50.)
    ));
    assert!(!pace.drew(&Drawn { number: 5, ago }, now));
    assert!(pace.drew(&Drawn { number: 8, ago }, now + ms(60.)));
    assert!(pace.has_room(MOST_BYTES * 2), "one may always go");
}

#[test]
fn a_large_picture_has_longer_until_its_given_up() {
    let now = Instant::now();
    let mut pace = Pace::new(now);
    assert_eq!(pace.stalls_at(), None);
    pace.sent(1, 1000, now);
    let small = pace.stalls_at().unwrap() - now;
    assert!(small >= STALLS_AFTER && small < STALLS_AFTER * 2);
    let mut pace = Pace::new(now);
    pace.sent(1, 7_000_000, now);
    assert!(pace.stalls_at().unwrap() - now > Duration::from_secs(60));
}
