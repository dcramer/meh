use crate::{
    motion::{self, News, Pace},
    row_transitions::RowTransitions,
    theme::{self, look},
    toasts,
    ui::{self, Compact as _, Holes, Weight},
    update_ring,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use meh_client::theme::Theme;
use meh_client::{devices::Shows, empty_states::Moment};
use meh_proto::thread::State;

const MARKS: [(State, bool, &str); 7] = [
    (State::Working, true, "Working"),
    (State::NeedsYou, false, "Needs you"),
    (State::NeedsYou, true, "Needs you, still working"),
    (State::Failed, false, "Failed"),
    (State::Unread, false, "Unread"),
    (State::Later, false, "Goes on later"),
    (State::Quiet, false, "Nothing"),
];

const BUTTONS: [(Weight, &str); 6] = [
    (Weight::Main, "Main"),
    (Weight::Danger, "Danger"),
    (Weight::SubtleDanger, "Subtle danger"),
    (Weight::Plain, "Plain"),
    (Weight::Quiet, "Quiet"),
    (Weight::Subtle, "Subtle"),
];

const ROWS: [&str; 5] = [
    "Fix the login page",
    "Sort out the tests",
    "Name the thing",
    "Update packages",
    "Look into the crash",
];

const UPDATES: [(Shows, &str); 7] = [
    (Shows::Ready, "Ready"),
    (Shows::Waiting, "Waiting"),
    (Shows::Sending(20), "Sending, 20%"),
    (Shows::Sending(75), "Sending, 75%"),
    (Shows::Restarting, "Restarting"),
    (Shows::Proving, "Checking"),
    (Shows::Updated, "Updated"),
];

struct Gallery {
    round: usize,
    slow: bool,
    less: bool,
    on: bool,
    level: f32,
    mark: usize,
    update: usize,
    leaving: bool,
    pinned: Vec<usize>,
    news: News,
    places: RowTransitions,
    holes: Holes,
}

pub fn open(cx: &mut App) {
    theme::apply(Theme::System, cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(860.), px(900.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("meh, how it moves".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let gallery = |_: &mut Window, cx: &mut App| {
        cx.new(|cx| Gallery {
            round: 0,
            slow: motion::pace(cx) != 1.,
            less: false,
            on: false,
            level: 0.3,
            mark: 0,
            update: 0,
            leaving: false,
            pinned: vec![],
            news: News::default(),
            places: RowTransitions::default(),
            holes: Holes::default(),
        })
    };
    gpui_kit::open_window(options, cx, gallery).detach_and_log_err(cx);
}

impl Gallery {
    fn button(
        &self,
        name: &'static str,
        does: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::button(name, name, Weight::Plain, cx)
            .on_click(cx.listener(move |gallery, _, _, cx| {
                does(gallery, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let slow = if self.slow { "Real speed" } else { "Slower" };
        let less = if self.less {
            "Full motion"
        } else {
            "Less motion"
        };
        row()
            .child(self.button(
                "Play again",
                |gallery, _| {
                    gallery.round += 1;
                    gallery.leaving = false;
                },
                cx,
            ))
            .child(self.button(
                slow,
                |gallery, cx| {
                    gallery.slow = !gallery.slow;
                    cx.set_global(Pace(if gallery.slow { motion::SLOWER } else { 1. }));
                },
                cx,
            ))
            .child(self.button(
                less,
                |gallery, cx| {
                    gallery.less = !gallery.less;
                    cx.set_reduce_motion(gallery.less);
                },
                cx,
            ))
            .child(self.button(
                "Light or dark",
                |_, cx| {
                    let next = if look(cx).dark {
                        Theme::MehLight
                    } else {
                        Theme::MehDark
                    };
                    theme::apply(next, cx);
                },
                cx,
            ))
    }

    fn buttons(cx: &App) -> Div {
        let sized = |size: &'static str, is_compact: bool| {
            row().children(BUTTONS.into_iter().flat_map(move |(weight, label)| {
                let id = SharedString::from(format!("{size} {label}"));
                let icon_id = SharedString::from(format!("{size} {label} with an icon"));
                [
                    ui::button(id, label, weight, cx),
                    ui::button_with_icon(icon_id.clone(), "copy", icon_id, label, weight, cx),
                ]
                .map(|button| if is_compact { button.compact() } else { button })
            }))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(sized("Regular", false))
            .child(sized("Compact", true))
    }

    fn arriving(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let tile = |words: String| {
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(ui::corner::CARD)
                .bg(look.raise)
                .child(words)
        };
        let lengths = [
            ("quick", motion::QUICK),
            ("usual", motion::USUAL),
            ("slow", motion::SLOW),
        ];
        let lengths = lengths.map(|(name, length)| {
            let tile = tile(format!("{name}, {} ms", length.as_millis()));
            motion::arrive(tile, (name, self.round), length, cx)
        });
        let turns = (0..8).map(|at| {
            let id = SharedString::from(format!("turn-{}-{at}", self.round));
            motion::arrive_in_turn(tile(format!("{}", at + 1)), id, at, cx)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(row().children(lengths))
            .child(row().children(turns))
    }

    fn following(&self, cx: &mut Context<Self>) -> Div {
        let flip = |gallery: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            gallery.on = !gallery.on;
            gallery.level = if gallery.on { 0.8 } else { 0.3 };
            cx.notify();
        };
        let percent = f64::from(self.level * 100.);
        row()
            .child(ui::switch("switch", "Switch", self.on, cx).on_click(cx.listener(flip)))
            .child(ui::checkbox("tick", "Tick", self.on, cx).on_click(cx.listener(flip)))
            .child(div().w(px(220.)).child(crate::panel::meter(
                "meter",
                &format!("{percent:.0}% of a meter"),
                percent,
                cx,
            )))
    }

    fn marks(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let (state, is_working, name) = MARKS[self.mark];
        let all = MARKS.map(|(state, is_working, name)| {
            let mark = ui::mark(state, is_working, &look, cx);
            row().gap(px(7.)).child(mark).child(ui::quiet(name, cx))
        });
        let live = ui::live_mark(state, is_working, "live", &self.news, &look, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(row().gap(px(18.)).children(all))
            .child(
                row()
                    .child(self.button(
                        "Change",
                        |gallery, _| gallery.mark = (gallery.mark + 1) % MARKS.len(),
                        cx,
                    ))
                    .child(div().w(px(16.)).flex().justify_center().child(live))
                    .child(name),
            )
    }

    fn updating(&self, cx: &mut Context<Self>) -> Div {
        let all = UPDATES.map(|(shows, name)| {
            let id = format!("{name}-{}", self.round);
            let ring = update_ring::draw(shows, 0.5, id, cx);
            row().gap(px(7.)).child(ring).child(ui::quiet(name, cx))
        });
        let (shows, name) = UPDATES[self.update];
        let live = update_ring::draw(shows, 0.5, "one", cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(row().gap(px(18.)).children(all))
            .child(
                row()
                    .child(self.button(
                        "Next step",
                        |gallery, _| {
                            gallery.update = (gallery.update + 1) % UPDATES.len();
                        },
                        cx,
                    ))
                    .child(live)
                    .child(name),
            )
    }

    fn changing_places(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let row = |at: usize, cx: &mut Context<Self>| {
            let line = div()
                .id(ROWS[at])
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(9.))
                .rounded(ui::corner::CONTROL)
                .cursor_pointer()
                .hover(|style| style.bg(look.pick))
                .child(ROWS[at])
                .on_click(cx.listener(move |gallery, _, _, cx| {
                    let before = gallery.pinned.len();
                    gallery.pinned.retain(|other| *other != at);
                    if gallery.pinned.len() == before {
                        gallery.pinned.insert(0, at);
                    }
                    cx.notify();
                }));
            self.places.row(ROWS[at], div().child(line), look.ink, cx)
        };
        let label = |name: &'static str, cx: &mut Context<Self>| {
            let label = div().px(px(9.)).pt(px(8.)).child(ui::label(name, cx));
            self.places.label(name, label, cx)
        };
        let mut list = div().w(px(260.));
        if !self.pinned.is_empty() {
            list = list.child(label("Pinned", cx));
        }
        for at in &self.pinned {
            list = list.child(row(*at, cx));
        }
        list = list.child(label("The rest", cx));
        for at in (0..ROWS.len()).filter(|at| !self.pinned.contains(at)) {
            list = list.child(row(at, cx));
        }
        list
    }

    fn over(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let lines =
            ["Pin", "Rename", "Archive"].map(|name| ui::item(name, name == "Pin", cx).child(name));
        let menu = ui::popup(cx).w(ui::MENU).children(lines);
        let toast = toasts::card(&look).child("Copied the link");
        let toast = if self.leaving {
            motion::leave(toast, ("leaves", self.round), cx)
        } else {
            motion::arrive(toast, ("toast", self.round), motion::USUAL, cx)
        };
        row()
            .items_start()
            .child(ui::float(menu, ("menu", self.round), &self.holes, cx))
            .child(toast)
            .child(self.button("Leave", |gallery, _| gallery.leaving = true, cx))
    }

    fn words(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let hours = [
            ("Morning", 8),
            ("Afternoon", 14),
            ("Evening", 20),
            ("Night", 2),
        ];
        let mut all = div().flex().flex_col().gap(px(12.));
        for moment in Moment::ALL {
            let mut shown = vec![];
            for (when, hour) in hours {
                let lines = moment.lines(hour);
                if shown.contains(&lines) {
                    continue;
                }
                shown.push(lines);
                let when = (moment == Moment::NewThread).then_some(when);
                let title = [Some(format!("{moment:?}")), when.map(str::to_owned)];
                let title: Vec<_> = title.into_iter().flatten().collect();
                all = all.child(
                    div().child(ui::label(title.join(", "), cx)).children(
                        lines
                            .iter()
                            .map(|line| div().text_color(look.text).child(*line)),
                    ),
                );
            }
        }
        all
    }
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(10.))
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        self.holes.0.borrow_mut().clear();
        self.places.next();
        let part = |name: &'static str, about: &'static str, what: Div| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(
                            div()
                                .text_color(look.quiet)
                                .text_size(ui::text::CONTROL)
                                .child(about),
                        ),
                )
                .child(what)
        };
        let parts = [
            part(
                "Buttons",
                "button and button_with_icon, regular and compact",
                Self::buttons(cx),
            ),
            part(
                "Turning up",
                "arrive, and arrive_in_turn for several at once",
                self.arriving(cx),
            ),
            part(
                "Following a value",
                "follow: only a change moves. Click the switch or the tick, halfway too",
                self.following(cx),
            ),
            part(
                "Marks",
                "live_mark: what needs you moves once, and a working ring takes its turn",
                self.marks(cx),
            ),
            part(
                "Updating a device",
                "update_ring: fills as far as it's known, and turns when it isn't",
                self.updating(cx),
            ),
            part(
                "Changing places",
                "Places: click a row to pin it, and again to put it back",
                self.changing_places(cx),
            ),
            part("Over everything", "float and leave", self.over(cx)),
            part(
                "Pleasantries",
                "meh_client::pleasantries. The first line of each is the plain one",
                self.words(cx),
            ),
        ];
        div()
            .size_full()
            .bg(look.ink)
            .text_color(look.text)
            .font_family(theme::SANS)
            .text_size(ui::text::CONTROL)
            .flex()
            .flex_col()
            .child(self.controls(cx).p(px(24.)).pb(px(14.)))
            .child(
                div()
                    .id("parts")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(28.))
                            .p(px(24.))
                            .pt(px(10.))
                            .children(parts),
                    ),
            )
    }
}
