use crate::{
    Down,
    look::look,
    names::{self, Named as _},
    over::{Kind, Line, NOTHING, Over},
    setup::{Setup, Step, Whose},
    shell::Shell,
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::devices;
use meh_desktop::ssh;
use meh_link::api::Index;

const SPOT: &str = "servers";
const PICK_ONE: &str = "Pick one, or type a name";

#[derive(Default)]
pub struct Servers {
    known: Vec<String>,
    narrows: bool,
}

impl Setup {
    fn offers_servers(&self) -> bool {
        let asks_for_one = match &self.step {
            Step::Another { whose, by_hand, .. } => *whose == Whose::New && !by_hand,
            Step::Computer(new) => new.asks_for_a_server(),
            _ => false,
        };
        asks_for_one && !self.waiting && !self.servers.known.is_empty()
    }

    pub fn hint(&self, like: &'static str) -> &'static str {
        match self.offers_servers() {
            true => PICK_ONE,
            false => like,
        }
    }
}

fn not_added_yet(index: &Index, mut known: Vec<String>) -> Vec<String> {
    let hosts = index.workers.keys();
    let hosts: Vec<_> = hosts
        .filter_map(|device| devices::host_of(index, *device))
        .collect();
    known.retain(|name| !hosts.iter().any(|host| host.eq_ignore_ascii_case(name)));
    known
}

fn matching(known: &[String], typed: &str) -> Vec<String> {
    let lower = typed.to_lowercase();
    let found = known.iter().filter_map(|name| {
        let at = name.to_lowercase().find(&lower)?;
        Some(((name != typed, at > 0), name))
    });
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|(how_far, _)| *how_far);
    found.into_iter().map(|(_, name)| name.clone()).collect()
}

fn likely(matching: &[String], typed: &str) -> usize {
    let first = matching.first().map(|name| name.to_lowercase());
    match first.is_some_and(|name| name.starts_with(&typed.to_lowercase())) {
        true => 0,
        false => NOTHING,
    }
}

impl Shell {
    pub fn is_offering_servers(&self) -> bool {
        matches!(&self.over, Some(Over::List(list)) if matches!(list.kind, Kind::Servers))
    }

    pub fn look_for_servers(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.setup.as_ref().map(|setup| setup.id) else {
            return;
        };
        let known = cx.background_spawn(async { ssh::known_hosts() });
        cx.spawn_in(window, async move |shell, cx| {
            let known = known.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let known = not_added_yet(&shell.hub.read(cx).index, known);
                let Some(setup) = shell.setup.as_mut().filter(|setup| setup.id == id) else {
                    return;
                };
                setup.servers.known = known;
                if setup.offers_servers() {
                    setup.field.update(cx, |field, cx| {
                        field.set_placeholder(PICK_ONE, window, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn typed_server(&self, cx: &App) -> String {
        let field = self.setup.as_ref().map(|setup| setup.field.read(cx));
        field.map_or_else(String::new, |field| field.value().trim().to_owned())
    }

    fn servers_to_offer(&self, cx: &App) -> Vec<String> {
        let Some(setup) = self.setup.as_ref().filter(|setup| setup.offers_servers()) else {
            return vec![];
        };
        match setup.servers.narrows {
            true => matching(&setup.servers.known, &self.typed_server(cx)),
            false => setup.servers.known.clone(),
        }
    }

    pub fn server_lines(&self, cx: &App) -> Vec<Line> {
        let servers = self.servers_to_offer(cx).into_iter();
        let line = |name: String| {
            let picked = name.clone();
            Line::new(name, move |shell, window, cx| {
                shell.pick_server(&picked, window, cx)
            })
        };
        servers.map(line).collect()
    }

    fn pick_server(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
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
            setup.servers.narrows = false;
        }
        let servers = self.servers_to_offer(cx);
        if servers.is_empty() {
            return;
        }
        let typed = self.typed_server(cx);
        let typed = servers.iter().position(|name| *name == typed);
        let first = if by_key { 0 } else { NOTHING };
        self.opener = None;
        self.put_over(Kind::Servers, None);
        self.choose(typed.unwrap_or(first));
        cx.notify();
    }

    pub fn close_servers(&mut self, cx: &mut Context<Self>) {
        if self.is_offering_servers() {
            self.over = None;
            cx.notify();
        }
    }

    pub fn leave_servers(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.list_focus.is_focused(window) {
            self.close_servers(cx);
        }
    }

    pub fn narrow_servers(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed_server(cx);
        if let Some(setup) = &mut self.setup {
            setup.servers.narrows = true;
        }
        let servers = self.servers_to_offer(cx);
        let likely = likely(&servers, &typed);
        if typed.is_empty() || servers.is_empty() || servers == [typed] {
            return self.close_servers(cx);
        }
        if self.over.is_none() {
            self.opener = None;
            self.put_over(Kind::Servers, None);
        }
        if self.is_offering_servers() {
            self.choose(likely);
        }
    }

    pub fn take_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over::List(list)) = &self.over else {
            return;
        };
        let picked = self.servers_to_offer(cx).into_iter().nth(list.chosen);
        self.close_servers(cx);
        match picked.filter(|name| *name != self.typed_server(cx)) {
            Some(name) => self.pick_server(&name, window, cx),
            None => self.setup_next(window, cx),
        }
    }

    pub fn is_on_the_server_field(&self, at: Point<Pixels>) -> bool {
        self.is_offering_servers() && self.spots.is_on(SPOT, at)
    }

    pub fn server_list_fits(&self) -> (Pixels, Point<Pixels>) {
        (
            self.spots.width_of(SPOT),
            self.spots.menu_from_the_left(SPOT),
        )
    }

    pub fn render_server_field(
        &self,
        setup: &Setup,
        name: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = ui::input(&setup.field).aria_label(name);
        if !setup.offers_servers() {
            return names::field(name, input);
        }
        let is_open = self.is_offering_servers();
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
        names::field(name, input.ends_with(chevron))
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
            .child(self.spots.record_borderless(SPOT.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{NOTHING, likely, matching};
    use std::prelude::v1::test;

    #[test]
    fn what_starts_with_the_typed_comes_first() {
        let known = ["old-db", "atlas", "DB-1", "db-2"].map(str::to_owned);
        assert_eq!(matching(&known, "db"), ["DB-1", "db-2", "old-db"]);
        assert_eq!(matching(&known, "atlas"), ["atlas"]);
        assert!(matching(&known, "sam@atlas").is_empty());
    }

    #[test]
    fn enter_never_takes_another_name_for_the_one_you_typed() {
        let known = ["atlas-2", "atlas", "raspi"].map(str::to_owned);
        let taken = |typed: &str| {
            let matching = matching(&known, typed);
            matching.get(likely(&matching, typed)).cloned()
        };
        assert_eq!(taken("atlas").as_deref(), Some("atlas"));
        assert_eq!(taken("Ras").as_deref(), Some("raspi"));
        assert_eq!(taken("pi"), None);
        assert_eq!(likely(&[], "pi"), NOTHING);
    }
}
