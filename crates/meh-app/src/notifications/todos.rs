use crate::{
    emblem::emblem,
    hub::Hub,
    logos,
    look::look,
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Weight},
    updates::Standing,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    connectors,
    sidebar::Page,
    sign_ins,
    skills::{self, details::Which},
    todos::{self, Logo, Row},
};
use meh_link::{
    api::{sign_ins::SignInTo, todos::What},
    concern::Concern,
    shared::Whose,
};
use meh_proto::id::DeviceId;

const HEIGHT: Pixels = px(38.);
const LOGO: Pixels = px(16.);
const IN_THE_BROWSER: &str = "Finish in your browser";

impl Shell {
    fn todos(&self, cx: &App) -> Vec<Row> {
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
                about: Concern::Outdated,
                ..
            }
            | What::FailedUpdate { .. } => {
                let index = &self.hub.read(cx).index;
                match todos::can_update(index, &row.devices()) {
                    ready if ready.is_empty() => {
                        self.go_from_the_bell(At::Settings(Page::Devices), window, cx);
                    }
                    ready => self.update_devices(ready, window, cx),
                }
            }
            What::FailedAgent { agent, .. } => {
                let index = &self.hub.read(cx).index;
                match todos::can_update_agent(index, agent, &row.devices()) {
                    ready if ready.is_empty() => {
                        self.go_from_the_bell(At::Settings(Page::Profiles), window, cx);
                    }
                    ready => self.update_agents([(agent, ready)].into(), window, cx),
                }
            }
            What::Device {
                device,
                about: Concern::CopiedKey,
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
            What::Skills { skills_of } => self.review_skills(skills_of, window, cx),
            What::WantedSkills { wanted_from } => {
                let its = skills::wanted(&self.hub.read(cx).index, wanted_from);
                if let Some(its) = its {
                    self.over = None;
                    self.show_skill(its.first, None, window, cx);
                }
            }
            What::RepositorySkills { .. } => {
                let changed = todos::changed_repositories(&self.hub.read(cx).index);
                let at = match &changed[..] {
                    [only] => At::Skills(only.id),
                    _ => At::Settings(Page::Skills),
                };
                self.go_from_the_bell(at, window, cx);
            }
        }
    }

    fn has_a_page(&self, device: DeviceId, cx: &App) -> bool {
        self.hub.read(cx).index.workers.contains_key(&device)
    }

    fn review_skills(&mut self, of: Whose, window: &mut Window, cx: &mut Context<Self>) {
        let its = connectors::row_of(&self.hub.read(cx).index, of);
        if let Some(changed) = its.and_then(|its| its.skills.changed()) {
            self.over = None;
            self.show_skill(Which::Connector(changed.first), None, window, cx);
        }
    }

    fn signing_in_to(&self, row: &Row) -> Option<Whose> {
        match row.whats[..] {
            [What::SignIn(SignInTo::Connector { connector })] => {
                let is_there = self.fields.connectors.is_signing_in(connector);
                is_there.then_some(connector)
            }
            _ => None,
        }
    }

    fn render_logo(&self, logo: &Logo, cx: &App) -> AnyElement {
        let look = look(cx);
        let icon = |name: &str| ui::icon(name).size(LOGO).flex_none();
        match logo {
            Logo::Agent(harness) => ui::agent(*harness, &look).size(LOGO).into_any_element(),
            Logo::Extension(name) => icon(name).text_color(look.quiet).into_any_element(),
            Logo::Site(site) => match self.hub.read(cx).icon(site.as_ref()) {
                Some(its) => emblem(Some(its), LOGO, cx).into_any_element(),
                None => icon("plug").text_color(look.quiet).into_any_element(),
            },
            Logo::Device(device) => icon(logos::device(self.hub.read(cx), *device))
                .text_color(look.quiet)
                .into_any_element(),
            Logo::Devices => icon("server").text_color(look.quiet).into_any_element(),
            Logo::Extensions => icon("puzzle").text_color(look.quiet).into_any_element(),
            Logo::Warning => icon("triangle-alert")
                .text_color(look.failed)
                .into_any_element(),
        }
    }

    fn render_todo(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        if let Some(connector) = self.signing_in_to(&row) {
            let cancel = ui::button("cancel-sign-in", "Cancel", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.stop_waiting_for(connector, cx)),
            );
            let mark = ui::spinner(&look(cx)).into_any_element();
            return line(&row.key, mark, IN_THE_BROWSER.to_owned(), None, cancel);
        }
        let logo = self.render_logo(&row.logo, cx);
        let whats = row.whats.clone();
        let away = row.can_wait().then(|| {
            let id = SharedString::from(format!("not-now-{}", row.key));
            ui::icon_button(id, "x", "Not now", &self.holes, cx)
                .size(px(22.))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let whats = whats.clone();
                    shell.hub.update(cx, |hub, cx| hub.put_off(whats, cx));
                }))
        });
        let (key, words) = (row.key.clone(), row.words.clone());
        let named = format!("{}, {words}", row.button);
        let id = SharedString::from(format!("do-{key}"));
        let button = ui::button_named(id, named, row.button, Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, window, cx| shell.take_todo(&row, window, cx)));
        line(&key, logo, words, away, button)
    }

    fn has_an_update(&self, cx: &App) -> bool {
        matches!(self.hub.read(cx).updates.standing, Standing::Ready(_))
    }

    pub(super) fn has_todos(&self, cx: &App) -> bool {
        !self.todos(cx).is_empty() || self.has_an_update(cx)
    }

    fn render_restart(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.has_an_update(cx).then(|| {
            let mark = ui::icon("circle-arrow-up")
                .size(LOGO)
                .text_color(look(cx).quiet)
                .into_any_element();
            let button = ui::button("restart", "Restart", Weight::Plain, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    shell.over = None;
                    shell.focus_main(window, cx);
                    shell.hub.update(cx, Hub::restart_to_update);
                    cx.notify();
                },
            ));
            line("restart", mark, "An update is ready".into(), None, button)
        })
    }

    pub(super) fn render_todos(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.todos(cx).into_iter();
        let mut rows: Vec<_> = rows.map(|row| self.render_todo(row, cx)).collect();
        rows.extend(self.render_restart(cx));
        (!rows.is_empty()).then(|| {
            div()
                .id("todos")
                .role(Role::Group)
                .named("Needs you")
                .flex()
                .flex_none()
                .flex_col()
                .mb(px(6.))
                .p(px(3.))
                .rounded(px(8.))
                .bg(look(cx).raise_2)
                .children(rows)
                .into_any_element()
        })
    }
}

fn line(
    key: &str,
    mark: AnyElement,
    words: String,
    away: Option<Stateful<Div>>,
    button: Stateful<Div>,
) -> AnyElement {
    let group = SharedString::from(format!("todo-{key}"));
    div()
        .id(group.clone())
        .role(Role::Group)
        .named(words.clone())
        .group(group.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(HEIGHT)
        .pl(px(7.))
        .pr(px(5.))
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(words))
        .when_some(away, |line, away| {
            let shown = |style: StyleRefinement| style.opacity(1.);
            line.child(
                away.mr(px(-6.))
                    .opacity(0.)
                    .group_hover(group, shown)
                    .focus_visible(shown),
            )
        })
        .child(button.h(px(26.)).flex_none())
        .into_any_element()
}
