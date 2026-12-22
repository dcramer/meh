use crate::{
    over::{Kind, Line},
    rows::Row,
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_link::{
    api::updates::UseChannel,
    release::{Channel, Keys, Version},
};

#[derive(Clone, Copy)]
struct Runs {
    channel: Channel,
    gateway: Option<Version>,
    app_is_for: Channel,
}

impl Runs {
    fn is_past_releases(self) -> bool {
        self.gateway.is_some_and(|version| !version.is_release())
    }
}

fn about(channel: Channel) -> &'static str {
    match channel {
        Channel::Production => "Releases only.",
        Channel::Nightly => "A new build each night. It's newer, and it may break.",
        Channel::Dev => "Only builds of your own.",
    }
}

fn says(runs: Runs) -> &'static str {
    match (runs.channel, runs.app_is_for) {
        (Channel::Production, _) if runs.is_past_releases() => {
            "You're still on a newer build. The next release replaces it."
        }
        (Channel::Dev, Channel::Dev) => "Your own builds, for all your devices.",
        (Channel::Dev, Channel::Production) => {
            "Your own builds, for all your devices. This app gets releases."
        }
        (Channel::Dev, Channel::Nightly) => {
            "Your own builds, for all your devices. This app gets nightlies."
        }
        (_, Channel::Dev) => {
            "For all your devices. You built this app, so get it from meh.tools to update it too."
        }
        (Channel::Production, _) => "Releases only, for this app and all your devices.",
        (Channel::Nightly, _) => "A new build each night, for this app and all your devices.",
    }
}

fn offered(now: Channel, has_nightlies: bool) -> Vec<Channel> {
    let is_offered = |channel: &Channel| match channel {
        Channel::Production => true,
        Channel::Nightly => has_nightlies || now == Channel::Nightly,
        Channel::Dev => now == Channel::Dev,
    };
    Channel::ALL.into_iter().filter(is_offered).collect()
}

fn choices(now: Channel) -> Vec<Channel> {
    offered(now, Keys::BUILT_IN.is_some_and(Keys::have_nightlies))
}

impl Shell {
    pub(super) fn channel_row(&self, cx: &mut Context<Self>) -> Option<Row> {
        let index = &self.hub.read(cx).index;
        let channel = index.state.channel?;
        let gateway = self.gateway(cx).and_then(|id| index.workers.get(&id));
        let runs = Runs {
            channel,
            gateway: gateway.and_then(|info| info.update.release.parse().ok()),
            app_is_for: Channel::built_for(),
        };
        if choices(channel).len() < 2 && !runs.is_past_releases() {
            return None;
        }
        let words = channel.name();
        let pick = ui::select("channel", None, words, &self.spots, cx)
            .aria_label(format!("Channel: {words}"))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.show_list(Kind::Channels, window, cx);
            }));
        Some(Row::new("Channel").detail(says(runs)).control(pick))
    }

    pub fn channel_lines(&self, cx: &App) -> Vec<Line> {
        let Some(now) = self.hub.read(cx).index.state.channel else {
            return vec![];
        };
        let line = |channel: Channel| Line {
            detail: about(channel).to_owned(),
            on: channel == now,
            ..Line::new(channel.name(), move |shell, _, cx| {
                if channel != now {
                    shell.change(UseChannel { channel }, cx);
                }
            })
        };
        choices(now).into_iter().map(line).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn dev_is_only_there_to_leave_it_and_nightly_once_there_are_any() {
        use Channel::{Dev, Nightly, Production};
        assert_eq!(offered(Production, false), [Production]);
        assert_eq!(offered(Production, true), [Production, Nightly]);
        assert_eq!(offered(Nightly, false), [Production, Nightly]);
        assert_eq!(offered(Dev, false), [Production, Dev]);
        assert_eq!(offered(Dev, true), [Production, Nightly, Dev]);
    }

    #[test]
    fn after_a_switch_to_production_it_says_whats_still_installed() {
        let runs = |channel, release: &str, app_is_for| {
            let gateway = release.parse().ok();
            says(Runs {
                channel,
                gateway,
                app_is_for,
            })
        };
        let nightly = "0.1.2-dev.1520+abcdef0";
        let is_past = "You're still on a newer build. The next release replaces it.";
        assert_eq!(
            runs(Channel::Production, nightly, Channel::Production),
            is_past
        );
        assert_eq!(runs(Channel::Production, nightly, Channel::Dev), is_past);
        assert!(
            runs(Channel::Production, "0.1.2", Channel::Production).starts_with("Releases only")
        );
        assert!(
            runs(Channel::Nightly, nightly, Channel::Production)
                .starts_with("A new build each night")
        );
        assert!(runs(Channel::Nightly, nightly, Channel::Dev).contains("You built this app"));
        assert_eq!(
            runs(Channel::Dev, nightly, Channel::Dev),
            "Your own builds, for all your devices."
        );
    }
}
