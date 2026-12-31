use crate::{icon_tiles, theme::look, ui};
use gpui_kit::*;
use meh_client::servers::LeadsTo;

const GAP: f32 = 8.;
const BESIDE_THE_ICON: f32 = 12.;
const BEFORE_FROM: f32 = 6.;
const LEAST_OF_IT_FOR_FROM: f32 = 0.4;
const MOST_FOR_A_HOST: f32 = 190.;
const ENOUGH_FOR_A_NAME: f32 = 110.;
const ENOUGH_FOR_FROM: f32 = 64.;
const LEAST_FOR_A_TAG: f32 = 34.;
const LEAST_FOR_WORDS: f32 = 64.;
const ICON_BUTTON: f32 = 28.;
const CHEVRON: f32 = 16.;
const MARK: f32 = 16.;
const HOST: Pixels = ui::text::NOTE;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Wants {
    who: f32,
    mark: f32,
    words: f32,
    button: f32,
    tag: f32,
    remove: f32,
    chevron: f32,
    has_failed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Fit {
    who: f32,
    words: f32,
    tag: f32,
    has_mark: bool,
    is_the_button_an_icon: bool,
    has_remove: bool,
    has_chevron: bool,
}

struct Left(f32);

impl Left {
    fn up_to(&mut self, wanted: f32, least: f32) -> f32 {
        let given = wanted.min(self.0 - GAP);
        if wanted <= 0. || given < least.min(wanted) {
            return 0.;
        }
        self.0 -= given + GAP;
        given
    }

    fn all_of(&mut self, wanted: f32) -> bool {
        self.up_to(wanted, wanted) > 0.
    }
}

fn fit(room: f32, wants: Wants) -> Fit {
    let who = wants.who.min(MOST_FOR_A_HOST);
    let mut left = Left(room - who);
    let has_a_button = wants.button > 0.;
    let has_mark = if has_a_button {
        left.0 -= wants.button.min(ICON_BUTTON) + GAP;
        left.all_of(wants.mark)
    } else if wants.mark > 0. {
        left.0 -= wants.mark + GAP;
        true
    } else {
        false
    };
    let more = (wants.button - ICON_BUTTON).max(0.);
    let is_the_button_an_icon = more > left.0.max(0.);
    if !is_the_button_an_icon {
        left.0 -= more;
    }
    let least = left.up_to(wants.tag.min(LEAST_FOR_A_TAG), LEAST_FOR_A_TAG);
    let has_remove = left.all_of(wants.remove);
    let has_chevron = left.all_of(wants.chevron);
    let wider = match least > 0. {
        true => (wants.tag - least).min(left.0.max(0.)),
        false => 0.,
    };
    left.0 -= wider;
    let words = left.up_to(wants.words, LEAST_FOR_WORDS);
    let would_be_two_crosses = has_remove && wants.has_failed && words == 0.;
    if would_be_two_crosses {
        left.0 += wants.remove + GAP;
    }
    Fit {
        who: who + left.0,
        words,
        tag: least + wider,
        has_mark,
        is_the_button_an_icon,
        has_remove: has_remove && !would_be_two_crosses,
        has_chevron,
    }
}

fn fit_around(
    room: f32,
    wants: Wants,
    host: f32,
    who: impl Fn(f32) -> f32,
    cut: impl Fn(f32) -> f32,
) -> Fit {
    let whole = Wants {
        who: who(host),
        ..wants
    };
    let first = fit(room, whole);
    let shown = cut(first.who);
    if shown >= host {
        return first;
    }
    let who = who(shown);
    fit(room, Wants { who, ..wants })
}

fn wants_for_who(name: f32, from: Option<f32>, host: f32, is_a_host: bool) -> f32 {
    let from = from.map_or(0., |from| BEFORE_FROM + from.min(ENOUGH_FOR_FROM));
    let host = match is_a_host {
        true => host,
        false => host.min(ENOUGH_FOR_A_NAME),
    };
    host.max(name.min(ENOUGH_FOR_A_NAME) + from)
}

fn room_for_from(who: f32, name: f32, from: f32) -> f32 {
    from.min((who - name - BEFORE_FROM).max(who * LEAST_OF_IT_FOR_FROM))
}

pub struct Act {
    pub words: Option<&'static str>,
    pub draw: Box<dyn FnOnce(bool) -> AnyElement>,
}

impl Act {
    pub fn just(it: Stateful<Div>) -> Self {
        Self {
            words: None,
            draw: Box::new(|_| it.into_any_element()),
        }
    }
}

pub struct Entry {
    pub icon: Div,
    pub name: SharedString,
    pub from: Option<String>,
    pub leads_to: LeadsTo,
    pub only_for: Option<String>,
    pub mark: Option<AnyElement>,
    pub words: Option<SharedString>,
    pub has_failed: bool,
    pub act: Option<Act>,
    pub remove: Option<AnyElement>,
    pub opens: bool,
}

pub struct Drawn {
    pub who: Div,
    pub ends: Vec<AnyElement>,
    pub has_chevron: bool,
}

impl Entry {
    fn fit(&self, room: f32, window: &Window) -> Fit {
        let quiet =
            |words: &str| ui::width_of(words, ui::text::CONTROL, FontWeight::NORMAL, window);
        let from = self.from.as_deref().map(quiet);
        let name = ui::width_of(&self.name, ui::text::CONTROL, FontWeight::SEMIBOLD, window);
        let is_a_host = matches!(self.leads_to, LeadsTo::Host(_));
        let host = host_width(self.leads_to.as_str(), window);
        let who = |host| wants_for_who(name, from, host, is_a_host);
        let cut = |who| host_width(&self.host_within(who, window), window);
        fit_around(room, self.wants(window), host, who, cut)
    }

    fn host_within(&self, room: f32, window: &Window) -> String {
        let fits = |words: &str| host_width(words, window) <= room;
        self.leads_to.within(fits)
    }

    fn wants(&self, window: &Window) -> Wants {
        let quiet =
            |words: &str| ui::width_of(words, ui::text::CONTROL, FontWeight::NORMAL, window);
        let button = |act: &Act| {
            let words = act.words.map(|words| ui::button_width(words, window));
            words.unwrap_or(ICON_BUTTON)
        };
        let only_for = self.only_for.as_deref();
        Wants {
            who: 0.,
            mark: self.mark.as_ref().map_or(0., |_| MARK),
            words: self.words.as_deref().map_or(0., quiet),
            button: self.act.as_ref().map_or(0., button),
            tag: only_for.map_or(0., |name| ui::tag_width(name, window)),
            remove: self.remove.as_ref().map_or(0., |_| ICON_BUTTON),
            chevron: if self.opens { CHEVRON } else { 0. },
            has_failed: self.has_failed,
        }
    }

    pub fn draw(self, room: f32, window: &Window, cx: &App) -> Drawn {
        let room = room - f32::from(icon_tiles::IN_A_ROW) - BESIDE_THE_ICON;
        let fit = self.fit(room, window);
        let host = self.host_within(fit.who, window);
        let from = self.from.map(|from| {
            let name = ui::width_of(&self.name, ui::text::CONTROL, FontWeight::SEMIBOLD, window);
            let whole = ui::width_of(&from, ui::text::CONTROL, FontWeight::NORMAL, window);
            (from, room_for_from(fit.who, name, whole))
        });
        let words = self.words.filter(|_| fit.words > 0.).map(|words| {
            let words = ui::quiet(words, cx).truncate().flex_none();
            words.w(px(fit.words)).into_any_element()
        });
        let tag = self.only_for.filter(|_| fit.tag > 0.).map(|name| {
            let tag = ui::tag(name, true, cx);
            tag.w(px(fit.tag)).into_any_element()
        });
        let mark = self.mark.filter(|_| fit.has_mark).map(|mark| {
            let mark = div().flex().flex_none().w(px(MARK)).child(mark);
            mark.justify_center().into_any_element()
        });
        let act = self.act.map(|it| (it.draw)(fit.is_the_button_an_icon));
        let remove = self.remove.filter(|_| fit.has_remove);
        let ends = [tag, mark, words, act, remove];
        Drawn {
            who: div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(BESIDE_THE_ICON))
                .child(self.icon)
                .child(name_and_host(self.name, from, host, cx)),
            ends: ends.into_iter().flatten().collect(),
            has_chevron: fit.has_chevron,
        }
    }
}

fn host_width(words: &str, window: &Window) -> f32 {
    ui::width_of(words, HOST, FontWeight::NORMAL, window)
}

pub fn name_and_host(
    name: SharedString,
    from: Option<(String, f32)>,
    host: String,
    cx: &App,
) -> Div {
    let line = || div().min_w_0().line_height(px(18.)).truncate();
    let name = line()
        .text_size(ui::text::CONTROL)
        .font_weight(FontWeight::SEMIBOLD)
        .child(name);
    let from = from.map(|(from, width)| {
        let from = ui::quiet(from, cx).line_height(px(18.)).flex_none();
        from.w(px(width)).truncate()
    });
    let named = div().flex().items_baseline().gap(px(BEFORE_FROM));
    let host = (!host.is_empty()).then(|| {
        line()
            .text_size(HOST)
            .text_color(look(cx).quiet)
            .child(host)
    });
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(named.child(name).children(from))
        .children(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const BETWEEN: f32 = 2.;
    const NARROWEST: f32 = 224. - 32. - 28. - BESIDE_THE_ICON;
    const WIDEST: f32 = 700. - 32. - 28. - BESIDE_THE_ICON;

    fn waits_for_a_sign_in(who: f32) -> Wants {
        Wants {
            who,
            mark: MARK,
            words: 78.,
            button: 65.,
            tag: 41.,
            remove: ICON_BUTTON,
            chevron: CHEVRON,
            has_failed: false,
        }
    }

    fn taken(fit: Fit, wants: Wants) -> f32 {
        let button = match fit.is_the_button_an_icon {
            true => ICON_BUTTON,
            false => wants.button,
        };
        let there = |is_there: bool, width: f32| if is_there { width } else { 0. };
        let ends = [
            fit.words,
            fit.tag,
            button,
            there(fit.has_mark, wants.mark),
            there(fit.has_remove, wants.remove),
            there(fit.has_chevron, wants.chevron),
        ];
        fit.who
            + ends
                .iter()
                .filter(|it| **it > 0.)
                .map(|it| it + GAP)
                .sum::<f32>()
    }

    #[test]
    fn an_ordinary_host_is_whole_in_the_smallest_window() {
        for who in [62., 92., 100.] {
            let fit = fit(NARROWEST, waits_for_a_sign_in(who));
            assert!(fit.who >= who, "{who}: {fit:?}");
            assert!(fit.is_the_button_an_icon && fit.words == 0.);
        }
    }

    #[test]
    fn nothing_covers_the_name_and_host_and_nothing_sticks_out() {
        for room in (NARROWEST as u16)..=(WIDEST as u16) {
            for who in [20., 100., 290., 2000.] {
                for (has_failed, button) in [(false, 65.), (true, 0.), (false, ICON_BUTTON)] {
                    let wants = Wants {
                        button,
                        has_failed,
                        ..waits_for_a_sign_in(who)
                    };
                    let fit = fit(f32::from(room), wants);
                    let all = taken(fit, wants);
                    assert!((all - f32::from(room)).abs() < 0.1, "{room}: {fit:?}");
                    let state = match button > 0. {
                        true => button.min(ICON_BUTTON),
                        false => wants.mark,
                    };
                    let most = who.min(MOST_FOR_A_HOST).min(f32::from(room) - state - GAP);
                    assert!(fit.who >= most - 0.1, "{room}, {who}: {fit:?}");
                }
            }
        }
    }

    #[test]
    fn words_go_before_the_tag_shrinks_and_all_is_there_with_room() {
        let wants = waits_for_a_sign_in(100.);
        let mut was = fit(WIDEST, wants);
        assert_eq!((was.words, was.tag), (78., 41.));
        assert!(was.has_mark && was.has_remove && was.has_chevron);
        for room in (NARROWEST as u16..WIDEST as u16).rev() {
            let now = fit(f32::from(room), wants);
            assert!(now.words == 0. || now.tag == wants.tag, "{now:?}");
            assert!(now.words <= was.words, "{now:?}");
            was = now;
        }
    }

    #[test]
    fn a_tag_stays_whole_beside_where_a_server_is_from() {
        let room = (700. - BETWEEN) / 2. - 28. - 28. - BESIDE_THE_ICON;
        for who in [
            wants_for_who(52., Some(146.), 104., true),
            wants_for_who(60., Some(146.), 40., false),
            wants_for_who(260., Some(146.), 900., false),
        ] {
            let wants = Wants {
                who,
                tag: 41.,
                button: ICON_BUTTON,
                ..Wants::default()
            };
            assert_eq!(fit(room, wants).tag, 41., "{who}");
        }
        assert_eq!(wants_for_who(52., None, 180., true), 180.);
        let long = wants_for_who(52., Some(146.), 2000., true);
        let wants = Wants {
            who: long,
            tag: 41.,
            button: ICON_BUTTON,
            ..Wants::default()
        };
        assert_eq!(fit(room, wants).tag, 41.);
    }

    #[test]
    fn what_a_cut_host_leaves_goes_to_the_tag() {
        let ends = [400., 150., 30.];
        let cut = |who: f32| {
            let fits = ends.into_iter().find(|end| *end <= who);
            fits.unwrap_or(30.)
        };
        let who = |host| wants_for_who(52., None, host, true);
        let wants = Wants {
            tag: 41.,
            button: ICON_BUTTON,
            ..Wants::default()
        };
        let around = |room| fit_around(room, wants, ends[0], who, cut);
        let has_none = Wants {
            who: who(ends[0]),
            ..wants
        };
        assert_eq!(fit(240., has_none).tag, 0., "the whole host has its room");
        assert_eq!(around(240.).tag, 41.);
        assert_eq!(cut(around(240.).who), 150.);
        assert_eq!(around(180.).tag, 41.);
        for room in NARROWEST as u16..WIDEST as u16 {
            let room = f32::from(room);
            let (before, now) = (fit(room, has_none), around(room));
            assert_eq!(cut(before.who), cut(now.who), "{room}: {now:?}");
            assert!((taken(now, wants) - room).abs() < 0.1, "{room}: {now:?}");
        }
    }

    #[test]
    fn where_it_is_from_leaves_room_for_the_name_but_never_goes() {
        assert_eq!(room_for_from(200., 40., 105.), 105.);
        assert_eq!(room_for_from(112., 40., 105.), 66.);
        assert_eq!(room_for_from(100., 260., 105.), 40.);
    }

    #[test]
    fn a_failure_is_always_marked_and_never_has_two_crosses_side_by_side() {
        let wants = Wants {
            has_failed: true,
            button: 0.,
            ..waits_for_a_sign_in(100.)
        };
        for who in [100., 2000.] {
            for room in NARROWEST as u16..WIDEST as u16 {
                let fit = fit(f32::from(room), Wants { who, ..wants });
                assert!(!fit.has_remove || fit.words > 0., "{room}: {fit:?}");
                assert!(fit.has_mark, "nothing says that it failed at {room}");
            }
        }
    }
}
