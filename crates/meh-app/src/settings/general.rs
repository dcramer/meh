use crate::{
    settings::habitat::HabitatOf,
    shell::{At, Shell},
    ui::{
        self, Weight,
        rows::{Head, Row, section},
        segments::{segment, segments},
    },
    ui_inspector,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::credits;
use meh_link::{
    api::{devices::GetDebugReport, settings::Change},
    release::{VERSION, name_and_commit},
    shared::Telemetry,
};

const DEBUG_REPORT: &str = "debug-report";

impl Shell {
    pub fn render_general(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_admin = self.hub.read(cx).may(meh_link::api::Scope::Admin);
        let mut content = vec![Head::new("General").render(), self.render_this_app(cx)];
        if can_admin {
            content.push(section(
                "Your threads",
                [self.habitat_row(HabitatOf::Everything, cx)],
            ));
            content.push(self.render_telemetry(cx));
        }
        content.push(self.render_about(cx));
        content
    }

    fn render_this_app(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = &self.hub.read(cx).prefs;
        let finished = !prefs.finishes_quietly;
        let when = "Notify me when a thread finishes";
        let notify =
            ui::switch("finished", when, finished, cx).on_click(cx.listener(|shell, _, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.remember(cx, |prefs| prefs.finishes_quietly = !prefs.finishes_quietly)
                });
            }));
        let rows = [
            self.theme_row(cx),
            Row::new(when)
                .detail("You'll always hear when one needs you.")
                .control(notify),
        ];
        let rows = rows
            .into_iter()
            .chain(self.tray_row(cx))
            .chain(self.speech_row(cx))
            .chain([self.words_row(cx)]);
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

    fn render_telemetry(&self, cx: &mut Context<Self>) -> AnyElement {
        let can_share = self.hub.read(cx).index.can_share || meh_telemetry::is_built_in();
        let share = can_share.then(|| self.share_row(cx));
        let rows = share.into_iter().chain([self.debug_report_row(cx)]);
        section("Telemetry", rows.map(|row| row.render(cx)))
    }

    fn share_row(&self, cx: &mut Context<Self>) -> Row {
        let now = self.hub.read(cx).index.state.telemetry();
        let choices = [
            (Telemetry::Off, "Off"),
            (Telemetry::Basic, "Basic"),
            (Telemetry::Diagnostics, "Diagnostics"),
        ];
        let choices = choices.map(|(level, name)| {
            segment(("telemetry", level as usize), name, now == level, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.change(Change::Telemetry { level }, cx)),
            )
        });
        let what = match now {
            Telemetry::Off => "Nothing is sent.",
            Telemetry::Basic => "Install ID, version and channel, only to track rollouts.",
            Telemetry::Diagnostics => "Also crashes, errors, usage and timings, anonymized.",
        };
        Row::new("Share with the meh team")
            .detail(what)
            .control(segments(choices, cx))
    }

    fn debug_report_row(&self, cx: &mut Context<Self>) -> Row {
        let asking = self.is_doing(|_: &GetDebugReport| true, cx);
        let words = if asking {
            "Asking your devices"
        } else {
            "Copy"
        };
        let copy = self
            .copy_button(DEBUG_REPORT, words, cx)
            .when(asking, |button| button.opacity(0.5))
            .children(ui_inspector::off(asking))
            .on_click(cx.listener(Self::copy_debug_report));
        Row::new("Debug report")
            .detail("A checkup of each device and the end of its log, minus the secrets.")
            .control(copy)
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let changes = credits::changelog(self.hub.read(cx).channel());
        let changelog = ui::button("changelog", "Changelog", Weight::Plain, cx)
            .on_click(move |_, _, cx| cx.open_url(changes));
        let credits = ui::button("credits", "Credits", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.go(At::Credits, window, cx)));
        let (update, button) = self.app_update(cx);
        let version = Row::new(format!("meh {}", name_and_commit(VERSION)))
            .detail(update.unwrap_or_else(|| credits::LICENSE.to_owned()))
            .control(div().flex().gap(px(8.)).child(changelog).child(credits))
            .show_some(button);
        section("About", [version.render(cx)])
    }

    fn copy_debug_report(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.does_then(GetDebugReport {}, window, cx, |shell, report, _, cx| {
            let Some(report) = report else {
                return Ok(());
            };
            let app = format!("meh app {VERSION} on {}", std::env::consts::OS);
            shell.copy(DEBUG_REPORT, format!("{app}\n{}", report?), cx);
            Ok(())
        });
    }
}
