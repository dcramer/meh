use crate::{
    about::{CHANGELOG, SOURCE, web_link},
    names,
    settings::{section, setting},
    setup::text,
    shell::{At, Shell, heading, sentence},
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    prefs::{Look, Motion, Notify},
    words,
};
use meh_link::shared::{Diagnostics, Op};

#[derive(Default)]
pub struct UnsharedDiagnostics {
    chose_own_sentry: Option<bool>,
    dsn_before_a_bad_one: Option<Option<String>>,
    test_report: Option<TestReport>,
}

enum TestReport {
    Sending,
    Done(String),
}

impl Shell {
    pub fn render_general(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut content = vec![heading("General").into_any_element()];
        content.extend(self.render_this_app(cx));
        content.extend(self.render_updates(cx));
        content.extend(self.render_diagnostics(window, cx));
        content.extend(self.render_about(cx));
        content
    }

    fn render_this_app(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.hub.read(cx).prefs;
        let (now, motion, notify) = (prefs.look, prefs.motion, prefs.notify);
        let looks = [
            (Look::System, "Same as the system"),
            (Look::Dark, "Dark"),
            (Look::Light, "Light"),
        ];
        let looks = looks.map(|(value, name)| {
            ui::choice(name, name, now == value, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| hub.set_look(value, cx));
                },
            ))
        });
        let motions = [
            (Motion::System, "Same as the system"),
            (Motion::Less, "Less"),
        ];
        let motions = motions.map(|(value, name)| {
            ui::choice(("motion", value as usize), name, motion == value, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.set_motion(cx, |prefs| prefs.motion = value)
                    });
                },
            ))
        });
        let toggle = |id: &'static str,
                      words: &'static str,
                      on: bool,
                      flip: fn(&mut Notify),
                      cx: &mut Context<Self>| {
            setting(
                words,
                "",
                ui::switch(id, words, on, cx).on_click(cx.listener(move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.remember(cx, |prefs| flip(&mut prefs.notify))
                    });
                })),
                cx,
            )
        };
        vec![
            setting("Look", "", choices_aligned_with_text(looks), cx),
            setting("Motion", "", choices_aligned_with_text(motions), cx),
            section("Notify me when a thread", cx),
            toggle(
                "needs-you",
                "Needs an answer",
                notify.needs_you,
                |n| n.needs_you = !n.needs_you,
                cx,
            ),
            toggle(
                "failed",
                "Stops with an error",
                notify.failed,
                |n| n.failed = !n.failed,
                cx,
            ),
            toggle(
                "finished",
                "Finishes",
                notify.finished,
                |n| n.finished = !n.finished,
                cx,
            ),
            text(
                "Each notification goes to one device: the one you used last.",
                cx,
            )
            .into_any_element(),
        ]
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> [AnyElement; 3] {
        let on = !self.hub.read(cx).index.state.no_updates;
        let when = if on {
            "Computers wait until no turn is running, for up to a day. This app updates when you quit it."
        } else {
            "You start each update yourself, here and in Devices."
        };
        let switch = ui::switch("updates", "Update automatically", on, cx).on_click(
            cx.listener(move |shell, _, _, cx| shell.change(Op::AutomaticUpdates { on: !on }, cx)),
        );
        [
            section("Updates", cx),
            setting(
                "Automatically",
                when,
                switch_and_words(switch, "This app and every computer"),
                cx,
            ),
            setting(
                "This app",
                "",
                self.render_app_update("Restart to update", Weight::Plain, cx),
                cx,
            ),
        ]
    }

    fn render_diagnostics(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = self.hub.read(cx).index.state.diagnostics.clone();
        let built_in = meh_telemetry::is_built_in();
        if now.dsn.is_some() {
            self.fields.diagnostics.chose_own_sentry = None;
        }
        let own = now.dsn.is_some()
            || self
                .fields
                .diagnostics
                .chose_own_sentry
                .unwrap_or(!built_in);
        let mut content = vec![section("Diagnostics", cx)];

        let nowhere = !built_in && now.dsn.is_none();
        let what = if nowhere {
            "This copy of meh has nowhere to report to. Add your own Sentry."
        } else if now.is_full() {
            "Crash reports, errors and traces, with full details."
        } else {
            "Crash reports, errors and traces, anonymized."
        };
        content.push(if nowhere && !now.is_on() {
            setting("Share", "", text(what, cx), cx)
        } else {
            let to = Diagnostics {
                share: Some(!now.is_on()),
                ..now.clone()
            };
            let switch = ui::switch("share", "Share diagnostics", now.is_on(), cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.set_diagnostics(&to, cx)));
            setting(
                "Share",
                what,
                switch_and_words(switch, "From this app and every computer"),
                cx,
            )
        });

        let choices = [(false, "meh"), (true, "My own Sentry")].map(|(yours, name)| {
            ui::choice(("send-to", usize::from(yours)), name, own == yours, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.send_diagnostics_to(yours, cx)))
        });
        content.push(setting(
            "Send to",
            "",
            choices_aligned_with_text(choices),
            cx,
        ));

        if own {
            content.push(self.render_dsn(&now, window, cx));
        }
        if now.dsn.is_some() {
            let to = Diagnostics {
                full: !now.full,
                ..now.clone()
            };
            let switch = ui::switch("full", "Don't anonymize", now.full, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.set_diagnostics(&to, cx)));
            content.push(setting(
                "Full details",
                "Adds messages, tool calls and their output, commands, paths and names. Keys and tokens are still removed. Only with your own Sentry.",
                switch_and_words(switch, "Don't anonymize"),
                cx,
            ));
        }
        if meh_telemetry::is_on() {
            content.push(self.render_test(cx));
        }
        content.extend(
            self.reporting_elsewhere(cx)
                .into_iter()
                .map(|words| ui::quiet(words, cx).into_any_element()),
        );
        content
    }

    fn render_dsn(
        &mut self,
        now: &Diagnostics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let refused = self.fields.diagnostics.dsn_before_a_bad_one.as_ref() == Some(&now.dsn);
        let detail = match (refused, &now.dsn) {
            (true, Some(_)) => "That isn't a DSN, so the last one is still used.",
            (true, None) => {
                "That isn't a DSN. Sentry shows yours in your project's settings, under Client Keys."
            }
            (false, None) if now.is_on() && meh_telemetry::is_built_in() => {
                "Reports go to meh until you add it."
            }
            _ => "",
        };
        let save = |shell: &mut Self, typed: String, cx: &mut Context<Self>| {
            let now = shell.hub.read(cx).index.state.diagnostics.clone();
            let unsaved = &mut shell.fields.diagnostics;
            unsaved.dsn_before_a_bad_one = None;
            if let Some(to) = with_dsn(&now, &typed) {
                shell.set_diagnostics(&to, cx);
            } else if !typed.is_empty() || now.dsn.is_some() {
                unsaved.dsn_before_a_bad_one = Some(now.dsn);
                cx.notify();
            }
        };
        let field = self.saved_field(
            "dsn",
            now.dsn.as_deref().unwrap_or_default(),
            "https://key@o1.ingest.sentry.io/2",
            save,
            window,
            cx,
        );
        setting(
            "DSN",
            detail,
            names::field("DSN", field.aria_label("DSN")),
            cx,
        )
    }

    fn render_test(&self, cx: &mut Context<Self>) -> AnyElement {
        let test = self.fields.diagnostics.test_report.as_ref();
        let sending = matches!(test, Some(TestReport::Sending));
        let words = match test {
            None => String::new(),
            Some(TestReport::Sending) => "Sending".into(),
            Some(TestReport::Done(words)) => words.clone(),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(
                ui::button("test-report", "Send a test report", Weight::Plain, cx)
                    .when(sending, |button| button.opacity(0.5))
                    .children(names::off(sending))
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.send_test_report(window, cx);
                    })),
            )
            .child(ui::quiet(words, cx))
            .into_any_element()
    }

    fn send_test_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let test = &mut self.fields.diagnostics.test_report;
        if matches!(test, Some(TestReport::Sending)) {
            return;
        }
        *test = Some(TestReport::Sending);
        let sent = self.hub.read(cx).runtime().spawn(meh_telemetry::test());
        cx.spawn_in(window, async move |shell, cx| {
            let answer = sent.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = shell.update(cx, |shell, cx| {
                if let Some(test @ TestReport::Sending) = &mut shell.fields.diagnostics.test_report
                {
                    *test = TestReport::Done(match answer {
                        Ok(()) => {
                            format!("Arrived at {}.", words::clock(meh_client::now_ms()))
                        }
                        Err(why) => sentence(&why),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn set_diagnostics(&mut self, to: &Diagnostics, cx: &mut Context<Self>) {
        self.fields.diagnostics.test_report = None;
        let diagnostics = to.clone();
        self.change(Op::Diagnostics { diagnostics }, cx);
        cx.notify();
    }

    fn send_diagnostics_to(&mut self, yours: bool, cx: &mut Context<Self>) {
        let now = self.hub.read(cx).index.state.diagnostics.clone();
        self.fields.diagnostics.chose_own_sentry = Some(yours);
        self.fields.diagnostics.dsn_before_a_bad_one = None;
        if !yours && now.dsn.is_some() {
            self.set_diagnostics(&anonymized_to_meh(&now), cx);
        }
        cx.notify();
    }

    fn reporting_elsewhere(&self, cx: &App) -> Vec<String> {
        let hub = self.hub.read(cx);
        let app = meh_telemetry::own_place().map(|place| ("This app".to_owned(), place));
        let workers = hub.index.workers.iter().filter_map(|(&worker, info)| {
            Some((hub.device_name(worker), info.reports_to.clone()?))
        });
        app.into_iter()
            .chain(workers)
            .map(|(who, place)| says_where_it_reports(&who, &place))
            .collect()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> [AnyElement; 5] {
        let credits = ui::button("credits", "Credits and licenses", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.go(At::Credits, window, cx)));
        let changelog = ui::button("changelog", "Changelog", Weight::Plain, cx)
            .on_click(|_, _, cx| cx.open_url(CHANGELOG));
        [
            section("About", cx),
            setting(
                "Version",
                "",
                concat!("meh ", env!("CARGO_PKG_VERSION")),
                cx,
            ),
            setting(
                "Source",
                "",
                web_link("source", "github.com/dcramer/meh", SOURCE, cx),
                cx,
            ),
            setting("License", "", env!("CARGO_PKG_LICENSE"), cx),
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(credits)
                .child(changelog)
                .into_any_element(),
        ]
    }
}

fn switch_and_words(switch: impl IntoElement, words: &'static str) -> Div {
    div()
        .min_h(px(28.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(switch)
        .child(div().flex_1().min_w_0().child(words))
}

fn choices_aligned_with_text(choices: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(2.))
        .ml(px(-10.))
        .children(choices)
}

fn with_dsn(now: &Diagnostics, typed: &str) -> Option<Diagnostics> {
    meh_telemetry::is_dsn(typed).then(|| Diagnostics {
        dsn: Some(typed.to_owned()),
        ..now.clone()
    })
}

fn anonymized_to_meh(now: &Diagnostics) -> Diagnostics {
    Diagnostics {
        dsn: None,
        full: false,
        ..now.clone()
    }
}

fn says_where_it_reports(who: &str, place: &str) -> String {
    match place {
        "nowhere" => format!("{who} has its own setting, so it reports nowhere."),
        _ => format!("{who} has its own setting, so it reports to {place}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn everything_to_your_own_sentry() -> Diagnostics {
        Diagnostics {
            share: Some(true),
            dsn: Some("https://key@o1.ingest.sentry.io/2".into()),
            full: true,
        }
    }

    #[test]
    fn emptying_the_address_does_not_send_your_reports_to_meh_instead() {
        let now = everything_to_your_own_sentry();
        assert_eq!(with_dsn(&now, ""), None);
        assert_eq!(with_dsn(&now, "sentry.io"), None);
        let other = "https://key@o1.ingest.sentry.io/3";
        assert_eq!(with_dsn(&now, other).unwrap().dsn.as_deref(), Some(other));
    }

    #[test]
    fn meh_never_gets_full_details() {
        let to = anonymized_to_meh(&everything_to_your_own_sentry());
        assert_eq!((to.share, to.dsn, to.full), (Some(true), None, false));
    }

    #[test]
    fn names_a_computer_that_reports_somewhere_else() {
        assert_eq!(
            says_where_it_reports("linux-02", "o48211.ingest.sentry.io"),
            "linux-02 has its own setting, so it reports to o48211.ingest.sentry.io."
        );
        assert_eq!(
            says_where_it_reports("This app", "nowhere"),
            "This app has its own setting, so it reports nowhere."
        );
    }
}
