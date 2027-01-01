use super::security::AFTER;
use crate::{
    app_state::AppState,
    icon_tiles::emblem,
    logos,
    shell::{At, Shell},
    theme::look,
    ui::{self, Ring as _, Weight},
    ui_inspector::Named as _,
    updates::Standing,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    device_alerts::{About, Answer, Ask},
    sidebar::Page,
    sign_ins, skills,
    todos::{self, Logo, Row},
};
use meh_link::{
    api::{agents::InstallAgent, sign_ins::SignInTo, todos::What},
    shared::ToolOwner,
    trust_alert::TrustAlert,
};
use meh_proto::id::DeviceId;

const HEIGHT: Pixels = px(38.);
const ON_THE_PAGE: Pixels = px(40.);
const LOGO: Pixels = px(16.);
const IN_THE_BROWSER: &str = "Finish in your browser";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Bell,
    Page,
}

impl Shell {
    pub(super) fn todos(&self, cx: &App) -> Vec<Row> {
        let hub = self.hub.read(cx);
        match self.is_adding_a_device() {
            true => vec![],
            false => todos::rows(&hub.index, hub.device),
        }
    }

    pub(crate) fn sign_in_wanted(
        &mut self,
        to: SignInTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match to {
            SignInTo::Profile {
                profile,
                on: Some(device),
            } => self.sign_in_on(device, profile, window, cx),
            SignInTo::Profile { profile, on: None } => self.sign_in_to(profile, window, cx),
            SignInTo::Connector { connector } => self.sign_in_to_connector(connector, window, cx),
        }
    }

    pub(crate) fn sign_in_if_told(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.hub.read(cx).signs_in_to else {
            return;
        };
        let is_wanted = sign_ins::wanted(&self.hub.read(cx).index).any(|its| its == to);
        if is_wanted && self.is_the_last_used(window, cx) {
            self.hub.update(cx, |hub, _| hub.signs_in_to = None);
            window.activate_window();
            self.over = None;
            self.sign_in_wanted(to, window, cx);
        }
    }

    fn go_from_the_bell(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.over = None;
        self.go(at, window, cx);
        cx.notify();
    }

    fn sign_in_on_each(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(What::SignIn(to)) = row.whats.first().copied() else {
            return;
        };
        if let SignInTo::Connector { .. } = to {
            return self.sign_in_wanted(to, window, cx);
        }
        self.over = None;
        self.sign_in_wanted(to, window, cx);
        self.then_signs_in_on(row.devices().split_off(1.min(row.devices().len())));
        cx.notify();
    }

    fn take_todo(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = row.whats.first().copied() else {
            return;
        };
        let is_one = row.whats.len() == 1;
        match first {
            What::SignIn(_) => self.sign_in_on_each(row, window, cx),
            What::Device {
                about: TrustAlert::Outdated,
                ..
            }
            | What::FailedUpdate { .. } => {
                let index = &self.hub.read(cx).index;
                match todos::can_update(index, &row.devices()) {
                    ready if ready.is_empty() => {
                        self.go_from_the_bell(At::Settings(Page::Devices), window, cx);
                    }
                    ready => self.update_devices(ready, cx),
                }
            }
            What::FailedAgent { agent, .. } if row.isnt_installed => {
                let index = &self.hub.read(cx).index;
                let ready = todos::can_install_agent(index, &row.devices());
                if ready.is_empty() {
                    let its = agent.slug().parse().map(At::ExtensionSettings);
                    let its = its.unwrap_or(At::Settings(Page::Extensions));
                    return self.go_from_the_bell(its, window, cx);
                }
                for device in ready {
                    let asked = InstallAgent {
                        device,
                        harness: agent,
                        again: true,
                    };
                    self.does(asked, cx);
                }
            }
            What::FailedAgent { agent, .. } => {
                let index = &self.hub.read(cx).index;
                match todos::can_update_agent(index, agent, &row.devices()) {
                    ready if ready.is_empty() => {
                        self.go_from_the_bell(At::Settings(Page::Profiles), window, cx);
                    }
                    ready => self.update_agents([(agent, ready)].into(), cx),
                }
            }
            What::Device {
                device,
                about: TrustAlert::CopiedKey,
            } if self.is_asked_here(device, cx) => {
                self.go_from_the_bell(At::Notifications, window, cx);
            }
            What::Device {
                device,
                about: TrustAlert::CopiedKey,
            } if is_one && self.has_a_page(device, cx) => {
                self.go_from_the_bell(At::Device(device), window, cx);
            }
            What::Device { .. } => {
                self.go_from_the_bell(At::Settings(Page::Devices), window, cx);
            }
            What::Extension { extension } if is_one => {
                self.over = None;
                self.set_up_extension(extension, window, cx);
            }
            What::Extension { .. } => {
                self.go_from_the_bell(At::Settings(Page::Extensions), window, cx);
            }
            What::Skills { skills_from } => {
                let its = skills::marked(&self.hub.read(cx).index, skills_from);
                if let Some(first) = its.and_then(|its| its.first()) {
                    self.show_skill(first, None, window, cx);
                }
            }
        }
    }

    fn answers_here(&self, device: DeviceId, cx: &App) -> Option<Ask> {
        if !self.hub.read(cx).is_trusted_admin() {
            return None;
        }
        let about = About::Concern(TrustAlert::CopiedKey);
        let mut asks = self.asks(cx).into_iter();
        let mut its = asks.find(|its| (its.device, its.about) == (device, about))?;
        its.answers
            .retain(|answer| matches!(answer, Answer::Settle(_) | Answer::Suspend));
        (!its.answers.is_empty()).then_some(its)
    }

    fn is_asked_here(&self, device: DeviceId, cx: &App) -> bool {
        self.answers_here(device, cx).is_some()
    }

    fn has_a_page(&self, device: DeviceId, cx: &App) -> bool {
        self.hub.read(cx).index.state.devices.contains_key(&device)
    }

    fn signing_in_to(&self, row: &Row, cx: &App) -> Option<ToolOwner> {
        match row.whats[..] {
            [What::SignIn(SignInTo::Connector { connector })] => {
                let is_there = self.is_signing_in(connector, cx);
                is_there.then_some(connector)
            }
            _ => None,
        }
    }

    pub(super) fn render_logo(&self, logo: &Logo, cx: &App) -> AnyElement {
        let look = look(cx);
        let icon = |name: &str| ui::icon(name).size(LOGO).flex_none();
        match logo {
            Logo::Agent(harness) => ui::agent(*harness, &look).size(LOGO).into_any_element(),
            Logo::Extension(name) => icon(name).text_color(look.quiet).into_any_element(),
            Logo::Site(site) => match self.hub.read(cx).icon(site.as_ref()) {
                Some(its) => emblem(Some(its), LOGO, cx).into_any_element(),
                None => icon(meh_client::icons::CONNECTOR)
                    .text_color(look.quiet)
                    .into_any_element(),
            },
            Logo::Device(device) => icon(logos::device(self.hub.read(cx), *device))
                .text_color(look.quiet)
                .into_any_element(),
            Logo::Devices => icon(meh_client::icons::DEVICE)
                .text_color(look.quiet)
                .into_any_element(),
            Logo::Extensions => icon(meh_client::icons::EXTENSIONS)
                .text_color(look.quiet)
                .into_any_element(),
            Logo::Key => icon(meh_client::icons::SIGN_IN)
                .text_color(look.quiet)
                .into_any_element(),
            Logo::Warning => icon(meh_client::icons::WARNING)
                .text_color(look.failed)
                .into_any_element(),
        }
    }

    pub(super) fn render_todo(&self, row: Row, place: Place, cx: &mut Context<Self>) -> AnyElement {
        if let Some(connector) = self.signing_in_to(&row, cx) {
            let cancel = ui::button("cancel-sign-in", "Cancel", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.stop_waiting_for(connector, cx)),
            );
            let mark = ui::spinner(&look(cx)).into_any_element();
            let words = IN_THE_BROWSER.to_owned();
            return line(&row.key, place, mark, words, None, vec![cancel]);
        }
        let logo = self.render_logo(&row.logo, cx);
        let whats = row.whats.clone();
        let away = row.can_wait().then(|| {
            let id = SharedString::from(format!("not-now-{}", row.key));
            ui::icon_button(id, "x", "Not now", &self.holes, cx)
                .hide_until_focused(look(cx).focus)
                .size(px(22.))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let whats = whats.clone();
                    shell.hub.update(cx, |hub, cx| hub.put_off(whats, cx));
                }))
        });
        let (key, words) = (row.key.clone(), row.words.clone());
        let asked = row.copied_key().filter(|_| place == Place::Page);
        if let Some(ask) = asked.and_then(|device| self.answers_here(device, cx)) {
            let answers = self.answers_to(&ask, cx);
            return line(&key, place, logo, words, away, answers);
        }
        let named = format!("{}, {words}", row.button);
        let id = SharedString::from(format!("do-{key}"));
        let button = ui::button_named(id, named, row.button, Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, window, cx| shell.take_todo(&row, window, cx)));
        line(&key, place, logo, words, away, vec![button])
    }

    pub(super) fn has_an_update(&self, cx: &App) -> bool {
        matches!(self.hub.read(cx).updates.standing, Standing::Ready(_))
    }

    pub(super) fn has_todos(&self, cx: &App) -> bool {
        !self.todos(cx).is_empty() || self.has_an_update(cx)
    }

    pub(super) fn render_restart(
        &self,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.has_an_update(cx).then(|| {
            let mark = ui::icon("circle-arrow-up")
                .size(LOGO)
                .text_color(look(cx).quiet)
                .into_any_element();
            let button = ui::button("restart", "Restart", Weight::Plain, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    shell.over = None;
                    shell.focus_main(window, cx);
                    shell.hub.update(cx, AppState::restart_to_update);
                    cx.notify();
                },
            ));
            let words = "An update is ready".to_owned();
            line("restart", place, mark, words, None, vec![button])
        })
    }

    pub(super) fn render_todos(
        &self,
        is_followed: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.todos(cx).into_iter();
        let rows = rows.map(|row| self.render_todo(row, Place::Bell, cx));
        let mut rows: Vec<_> = rows.collect();
        rows.extend(self.render_restart(Place::Bell, cx));
        (!rows.is_empty()).then(|| {
            div()
                .id("todos")
                .role(Role::Group)
                .named("Needs you")
                .flex()
                .flex_none()
                .flex_col()
                .when(is_followed, |todos| {
                    let todos = todos.mb(px(6.)).pb(px(6.));
                    todos.border_b_1().border_color(look(cx).line)
                })
                .children(rows)
                .into_any_element()
        })
    }
}

fn line(
    key: &str,
    place: Place,
    mark: AnyElement,
    words: String,
    away: Option<Stateful<Div>>,
    buttons: Vec<Stateful<Div>>,
) -> AnyElement {
    let group = SharedString::from(format!("todo-{key}"));
    let is_page = place == Place::Page;
    let buttons = buttons.into_iter().map(|its| its.h(px(26.)).flex_none());
    div()
        .id(group.clone())
        .role(Role::Group)
        .named(words.clone())
        .group(group.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(if is_page { ON_THE_PAGE } else { HEIGHT })
        .when(is_page, |line| line.pr(AFTER))
        .when(!is_page, |line| line.pl(px(7.)).pr(px(5.)))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(is_page, |words| words.font_weight(FontWeight::SEMIBOLD))
                .child(words),
        )
        .when_some(away, |line, away| {
            line.child(
                away.mr(px(-6.))
                    .group_hover(group, |style| style.opacity(1.)),
            )
        })
        .child(div().flex().flex_none().gap(px(6.)).children(buttons))
        .into_any_element()
}
