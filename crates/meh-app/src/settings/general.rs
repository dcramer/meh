use crate::{
    names,
    rows::{Head, Row, section, segment, segments},
    settings::about::CHANGELOG,
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::words;
use meh_desktop::prefs::Look;
use meh_link::{
    api::{for_worker, settings::Change},
    release::{VERSION, name_and_commit},
    shared::Diagnostics,
};
use meh_proto::id::DeviceId;

const DEBUG_REPORT: &str = "debug-report";

#[derive(Default)]
pub struct UnsharedDiagnostics {
    chose_own_sentry: bool,
    dsn_before_a_bad_one: Option<Option<String>>,
    test_report: Option<TestReport>,
}

enum TestReport {
    Sending,
    Done(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reports {
    Off,
    WithMeh,
    MyOwn,
}

impl Reports {
    fn now(now: &Diagnostics, chose_own: bool, meh_has_a_place: bool) -> Self {
        let goes_somewhere = now.dsn.is_some() || meh_has_a_place;
        match now.dsn {
            None if chose_own => Self::MyOwn,
            _ if !now.is_on() || !goes_somewhere => Self::Off,
            Some(_) => Self::MyOwn,
            None => Self::WithMeh,
        }
    }

    fn change(self, now: &Diagnostics) -> Option<Diagnostics> {
        let share = |on| Diagnostics {
            share: Some(on),
            ..now.clone()
        };
        match self {
            Self::Off => Some(share(false)),
            Self::WithMeh => Some(anonymized_to_meh(&share(true))),
            Self::MyOwn => now.dsn.is_some().then(|| share(true)),
        }
    }
}

impl Shell {
    pub fn render_general(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            Head::new("General").render(),
            self.render_this_app(cx),
            self.render_diagnostics(window, cx),
            self.render_about(cx),
        ]
    }

    fn render_this_app(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = &self.hub.read(cx).prefs;
        let (now, finished) = (prefs.look, !prefs.finishes_quietly);
        let looks = [
            (Look::System, "System"),
            (Look::Light, "Light"),
            (Look::Dark, "Dark"),
        ];
        let looks = looks.map(|(value, name)| {
            segment(name, name, now == value, cx).on_click(cx.listener(move |shell, _, _, cx| {
                shell.hub.update(cx, |hub, cx| hub.set_look(value, cx));
            }))
        });
        let when = "Notify me when a thread finishes";
        let notify =
            ui::switch("finished", when, finished, cx).on_click(cx.listener(|shell, _, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.remember(cx, |prefs| prefs.finishes_quietly = !prefs.finishes_quietly)
                });
            }));
        let rows = [
            Row::new("Theme").control(segments(looks, cx)),
            Row::new(when)
                .detail("You'll always hear when one needs you.")
                .control(notify),
        ];
        let rows = rows
            .into_iter()
            .chain(self.tray_row(cx))
            .chain(self.speech_row(cx));
        section("This app", rows.map(|row| row.render(cx)))
    }

    #[cfg(target_os = "macos")]
    fn tray_row(&self, _: &mut Context<Self>) -> Option<Row> {
        None
    }

    #[cfg(not(target_os = "macos"))]
    fn tray_row(&self, cx: &mut Context<Self>) -> Option<Row> {
        let on = !self.hub.read(cx).prefs.quits_with_window;
        if on && !crate::tray::is_there(cx) {
            return None;
        }
        let name = "Close to the tray";
        let switch = ui::switch("tray", name, on, cx).on_click(cx.listener(|shell, _, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| prefs.quits_with_window ^= true);
            });
        }));
        let detail = "Notifications keep coming while the window is closed.";
        Some(Row::new(name).detail(detail).control(switch))
    }

    fn render_diagnostics(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = self.hub.read(cx).index.state.diagnostics.clone();
        let meh_has_a_place = meh_telemetry::is_built_in();
        let chose_own = self.fields.diagnostics.chose_own_sentry;
        let chosen = Reports::now(&now, chose_own, meh_has_a_place);
        let choices = [
            (Reports::Off, "Off"),
            (Reports::WithMeh, "With meh"),
            (Reports::MyOwn, "My own Sentry"),
        ];
        let choices = choices
            .into_iter()
            .filter(|(to, _)| *to != Reports::WithMeh || meh_has_a_place)
            .map(|(to, name)| {
                segment(("reports", to as usize), name, chosen == to, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.send_reports(to, cx)))
            })
            .collect::<Vec<_>>();
        let what = if now.is_full() && chosen == Reports::MyOwn {
            "Crashes, errors, what you open and how long it takes, with full details."
        } else {
            "Crashes, errors, what you open and how long it takes, anonymized."
        };
        let mut rows = vec![
            Row::new("Share diagnostics")
                .detail(what)
                .control(segments(choices, cx)),
        ];
        if chosen == Reports::MyOwn {
            rows.push(self.dsn_row(&now, window, cx).nested());
        }
        if chosen == Reports::MyOwn && now.dsn.is_some() {
            let to = Diagnostics {
                full: !now.full,
                ..now.clone()
            };
            let switch = ui::switch("full", "Full details", now.full, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.set_diagnostics(&to, cx)));
            rows.push(
                Row::new("Full details")
                    .detail("Adds messages, commands, paths and names. Keys and tokens are still removed.")
                    .control(switch)
                    .nested(),
            );
            rows.push(self.test_row(cx).nested());
        }
        rows.push(self.debug_report_row(cx));
        section("Diagnostics", rows.into_iter().map(|row| row.render(cx)))
    }

    fn dsn_row(&mut self, now: &Diagnostics, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let refused = self.fields.diagnostics.dsn_before_a_bad_one.as_ref() == Some(&now.dsn);
        let detail = match (refused, &now.dsn) {
            (true, Some(_)) => "That isn't a DSN, so meh is still using the last one.",
            (true, None) => "That isn't a DSN. Yours is in Sentry, under Client Keys.",
            (false, None) if now.is_on() && meh_telemetry::is_built_in() => {
                "Reports go to meh until you add it."
            }
            (false, None) => "Nothing is sent until you add it.",
            (false, Some(_)) => "",
        };
        let save = |shell: &mut Self, typed: String, cx: &mut Context<Self>| {
            let now = shell.hub.read(cx).index.state.diagnostics.clone();
            let unsaved = &mut shell.fields.diagnostics;
            unsaved.dsn_before_a_bad_one = None;
            if let Some(to) = with_dsn(&now, &typed) {
                unsaved.chose_own_sentry = false;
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
        let row = Row::new("DSN").detail(detail).refused(refused);
        self.field_row(row, (!refused).then_some("dsn"), field, true, window, cx)
    }

    fn test_row(&self, cx: &mut Context<Self>) -> Row {
        let test = self.fields.diagnostics.test_report.as_ref();
        let sending = matches!(test, Some(TestReport::Sending));
        let words = match test {
            None => String::new(),
            Some(TestReport::Sending) => "Sending".into(),
            Some(TestReport::Done(words)) => words.clone(),
        };
        let button = ui::button("test-report", "Send a test report", Weight::Plain, cx)
            .when(sending, |button| button.opacity(0.5))
            .children(names::off(sending))
            .on_click(cx.listener(|shell, _, window, cx| shell.send_test_report(window, cx)));
        Row::new("Check that it works")
            .detail(words)
            .control(button)
    }

    fn debug_report_row(&self, cx: &mut Context<Self>) -> Row {
        let asking = self.fields.report.is_some();
        let words = if asking {
            "Asking your devices"
        } else {
            "Copy"
        };
        let copy = self
            .copy_button(DEBUG_REPORT, words, cx)
            .when(asking, |button| button.opacity(0.5))
            .children(names::off(asking))
            .on_click(cx.listener(Self::copy_debug_report));
        Row::new("Debug report")
            .detail("A checkup of each device and the end of its log, minus the secrets.")
            .control(copy)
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
        self.change(Change::Diagnostics { diagnostics }, cx);
        cx.notify();
    }

    fn send_reports(&mut self, to: Reports, cx: &mut Context<Self>) {
        let now = self.hub.read(cx).index.state.diagnostics.clone();
        let unsaved = &mut self.fields.diagnostics;
        unsaved.chose_own_sentry = to == Reports::MyOwn && now.dsn.is_none();
        unsaved.dsn_before_a_bad_one = None;
        if let Some(to) = to.change(&now) {
            self.set_diagnostics(&to, cx);
        }
        cx.notify();
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let changelog = ui::button("changelog", "Changelog", Weight::Quiet, cx)
            .on_click(|_, _, cx| cx.open_url(CHANGELOG));
        let credits = ui::button("credits", "Credits", Weight::Quiet, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.go(At::Credits, window, cx)));
        let (update, button) = self.app_update(cx);
        let version =
            Row::new(format!("meh {}", name_and_commit(VERSION)))
                .detail(update.unwrap_or_else(|| {
                    concat!("Open source, ", env!("CARGO_PKG_LICENSE")).to_owned()
                }))
                .control(changelog)
                .control(credits)
                .show_some(button);
        section("About", [version.render(cx)])
    }

    fn copy_debug_report(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.report.is_some() {
            return;
        }
        let Some(link) = self.link(cx) else { return };
        let index = &self.hub.read(cx).index;
        let name = |id: &DeviceId| {
            index
                .state
                .devices
                .get(id)
                .map(|device| device.name.clone())
        };
        let computers = index.workers.iter().map(|(id, info)| {
            (
                *id,
                name(id).unwrap_or_else(|| "A device".into()),
                info.online,
            )
        });
        let (online, offline): (Vec<_>, Vec<_>) = computers.partition(|(.., online)| *online);
        let mut parts = vec![format!("meh app {} on {}", VERSION, std::env::consts::OS)];
        parts.extend(
            offline
                .into_iter()
                .map(|(_, name, _)| format!("== {name}\nOffline")),
        );
        if online.is_empty() {
            return self.cant("None of your devices are online.", cx);
        }
        self.fields.report = Some((parts, online.len()));
        for (worker, name, _) in online {
            let asked = link.ask_worker(worker, for_worker::DebugReport {});
            self.ask_either(asked, window, cx, move |shell, report, _, cx| {
                let Some((parts, waiting)) = &mut shell.fields.report else {
                    return;
                };
                let report = report.unwrap_or_else(|why| format!("No report: {why}"));
                parts.push(format!("== {name}\n{report}"));
                *waiting -= 1;
                if *waiting == 0 {
                    let text = parts.join("\n\n");
                    shell.fields.report = None;
                    shell.copy(DEBUG_REPORT, text, cx);
                }
            });
        }
        cx.notify();
    }
}

fn with_dsn(now: &Diagnostics, typed: &str) -> Option<Diagnostics> {
    meh_telemetry::is_dsn(typed).then(|| Diagnostics {
        share: Some(true),
        dsn: Some(typed.to_owned()),
        full: now.full,
    })
}

fn anonymized_to_meh(now: &Diagnostics) -> Diagnostics {
    Diagnostics {
        dsn: None,
        full: false,
        ..now.clone()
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
    fn one_choice_says_where_reports_go() {
        let own = everything_to_your_own_sentry();
        let off = Reports::Off.change(&own).unwrap();
        assert_eq!(Reports::now(&off, false, true), Reports::Off);
        assert_eq!(off.dsn, own.dsn, "it's kept for next time");
        assert_eq!(Reports::MyOwn.change(&off), Some(own.clone()));
        assert_eq!(Reports::now(&own, false, true), Reports::MyOwn);

        let meh = Reports::WithMeh.change(&off).unwrap();
        assert_eq!(meh, anonymized_to_meh(&own));
        assert_eq!(Reports::now(&meh, false, true), Reports::WithMeh);
        assert_eq!(Reports::now(&meh, false, false), Reports::Off, "nowhere");
        assert_eq!(Reports::now(&meh, true, true), Reports::MyOwn);
        assert_eq!(Reports::MyOwn.change(&meh), None, "it needs an address");
    }
}
