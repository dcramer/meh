use crate::{
    Down,
    overlays::{Kind, Line, NOTHING, Overlay},
    setup::{Setup, Step, Whose},
    shell::Shell,
    theme::look,
    ui,
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::devices;
use meh_desktop::ssh;
use meh_link::api::Index;

const SERVER_FIELD: &str = "servers";
const PLACEHOLDER: &str = "Pick one, or type a name";

#[derive(Default)]
pub struct Servers {
    hosts: Vec<String>,
    is_filtering: bool,
}

impl Setup {
    fn has_server_list(&self) -> bool {
        let asks_for_one = match &self.step {
            Step::Another { whose, by_hand, .. } => *whose == Whose::New && !by_hand,
            Step::Computer(new) => new.accepts_server_name(),
            _ => false,
        };
        asks_for_one && !self.waiting && !self.servers.hosts.is_empty()
    }

    pub fn placeholder(&self, default: &'static str) -> &'static str {
        match self.has_server_list() {
            true => PLACEHOLDER,
            false => default,
        }
    }
}

fn exclude_added(index: &Index, mut hosts: Vec<String>) -> Vec<String> {
    let devices = index.workers.keys();
    let added: Vec<_> = devices
        .filter_map(|device| devices::host_of(index, *device))
        .collect();
    hosts.retain(|host| !added.iter().any(|name| name.eq_ignore_ascii_case(host)));
    hosts
}

fn search(hosts: &[String], typed: &str) -> Vec<String> {
    let lower = typed.to_lowercase();
    let found = hosts.iter().filter_map(|name| {
        let at = name.to_lowercase().find(&lower)?;
        Some(((name != typed, at > 0), name))
    });
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|(how_far, _)| *how_far);
    found.into_iter().map(|(_, name)| name.clone()).collect()
}

fn default_selection(matches: &[String], typed: &str) -> usize {
    let first = matches.first().map(|name| name.to_lowercase());
    match first.is_some_and(|name| name.starts_with(&typed.to_lowercase())) {
        true => 0,
        false => NOTHING,
    }
}

impl Shell {
    pub fn is_server_list_open(&self) -> bool {
        matches!(&self.over, Some(Overlay::List(list)) if matches!(list.kind, Kind::Servers))
    }

    pub fn load_servers(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.setup.as_ref().map(|setup| setup.id) else {
            return;
        };
        let hosts = cx.background_spawn(async { ssh::configured_hosts() });
        cx.spawn_in(window, async move |shell, cx| {
            let hosts = hosts.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let hosts = exclude_added(&shell.hub.read(cx).index, hosts);
                let Some(setup) = shell.setup.as_mut().filter(|setup| setup.id == id) else {
                    return;
                };
                setup.servers.hosts = hosts;
                if setup.has_server_list() {
                    setup.field.update(cx, |field, cx| {
                        field.set_placeholder(PLACEHOLDER, window, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn server_input(&self, cx: &App) -> String {
        let field = self.setup.as_ref().map(|setup| setup.field.read(cx));
        field.map_or_else(String::new, |field| field.value().trim().to_owned())
    }

    fn visible_servers(&self, cx: &App) -> Vec<String> {
        let Some(setup) = self.setup.as_ref().filter(|setup| setup.has_server_list()) else {
            return vec![];
        };
        match setup.servers.is_filtering {
            true => search(&setup.servers.hosts, &self.server_input(cx)),
            false => setup.servers.hosts.clone(),
        }
    }

    pub fn server_lines(&self, cx: &App) -> Vec<Line> {
        let servers = self.visible_servers(cx).into_iter();
        let line = |name: String| {
            let picked = name.clone();
            Line::new(name, move |shell, window, cx| {
                shell.select_server(&picked, window, cx)
            })
        };
        servers.map(line).collect()
    }

    fn select_server(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        (setup.trouble, setup.switch_to) = (None, None);
        setup.field.update(cx, |field, cx| {
            field.set_value(name.to_owned(), window, cx);
            field.set_selected_range(name.len()..name.len(), cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn open_servers(&mut self, by_key: bool, cx: &mut Context<Self>) {
        if self.over.is_some() {
            return;
        }
        if let Some(setup) = &mut self.setup {
            setup.servers.is_filtering = false;
        }
        let servers = self.visible_servers(cx);
        if servers.is_empty() {
            return;
        }
        let typed = self.server_input(cx);
        let typed = servers.iter().position(|name| *name == typed);
        let first = if by_key { 0 } else { NOTHING };
        self.opener = None;
        self.put_over(Kind::Servers, None);
        self.choose(typed.unwrap_or(first));
        cx.notify();
    }

    pub fn close_servers(&mut self, cx: &mut Context<Self>) {
        if self.is_server_list_open() {
            self.over = None;
            cx.notify();
        }
    }

    pub fn close_servers_on_blur(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.list_focus.is_focused(window) {
            self.close_servers(cx);
        }
    }

    pub fn filter_servers(&mut self, cx: &mut Context<Self>) {
        let typed = self.server_input(cx);
        if let Some(setup) = &mut self.setup {
            setup.servers.is_filtering = true;
        }
        let servers = self.visible_servers(cx);
        let default_selection = default_selection(&servers, &typed);
        if typed.is_empty() || servers.is_empty() || servers == [typed] {
            return self.close_servers(cx);
        }
        if self.over.is_none() {
            self.opener = None;
            self.put_over(Kind::Servers, None);
        }
        if self.is_server_list_open() {
            self.choose(default_selection);
        }
    }

    pub fn confirm_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::List(list)) = &self.over else {
            return;
        };
        let picked = self.visible_servers(cx).into_iter().nth(list.chosen);
        self.close_servers(cx);
        match picked.filter(|name| *name != self.server_input(cx)) {
            Some(name) => self.select_server(&name, window, cx),
            None => self.setup_next(window, cx),
        }
    }

    pub fn is_over_server_field(&self, at: Point<Pixels>) -> bool {
        self.is_server_list_open() && self.spots.is_on(SERVER_FIELD, at)
    }

    pub fn server_list_bounds(&self) -> (Pixels, Point<Pixels>) {
        (
            self.spots.width_of(SERVER_FIELD),
            self.spots.menu_from_the_left(SERVER_FIELD),
        )
    }

    pub fn render_server_field(
        &self,
        setup: &Setup,
        name: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = ui::input(&setup.field).aria_label(name);
        if !setup.has_server_list() {
            return ui_inspector::field(name, input);
        }
        let is_open = self.is_server_list_open();
        let chevron = ui::icon("chevron-down").size(px(12.));
        let chevron = div()
            .id("show-servers")
            .role(Role::Button)
            .named("Show servers")
            .aria_expanded(is_open)
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .cursor_pointer()
            .child(chevron.text_color(look(cx).quiet))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    shell.focus_setup(window, cx);
                    match is_open {
                        true => shell.close_servers(cx),
                        false => shell.open_servers(false, cx),
                    }
                }),
            );
        ui_inspector::field(name, input.ends_with(chevron))
            .relative()
            .key_context(match is_open {
                true => "Servers List",
                false => "Servers",
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| shell.open_servers(false, cx)),
            )
            .when(!is_open, |field| {
                field.on_action(cx.listener(|shell, _: &Down, _, cx| {
                    shell.open_servers(true, cx);
                }))
            })
            .child(self.spots.record_borderless(SERVER_FIELD.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{NOTHING, default_selection, search};
    use std::prelude::v1::test;

    #[test]
    fn what_starts_with_the_typed_comes_first() {
        let hosts = ["old-db", "atlas", "DB-1", "db-2"].map(str::to_owned);
        assert_eq!(search(&hosts, "db"), ["DB-1", "db-2", "old-db"]);
        assert_eq!(search(&hosts, "atlas"), ["atlas"]);
        assert!(search(&hosts, "sam@atlas").is_empty());
    }

    #[test]
    fn enter_never_takes_another_name_for_the_one_you_typed() {
        let hosts = ["atlas-2", "atlas", "raspi"].map(str::to_owned);
        let taken = |typed: &str| {
            let matches = search(&hosts, typed);
            matches.get(default_selection(&matches, typed)).cloned()
        };
        assert_eq!(taken("atlas").as_deref(), Some("atlas"));
        assert_eq!(taken("Ras").as_deref(), Some("raspi"));
        assert_eq!(taken("pi"), None);
        assert_eq!(default_selection(&[], "pi"), NOTHING);
    }
}
