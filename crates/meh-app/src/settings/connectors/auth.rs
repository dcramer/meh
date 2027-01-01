use crate::{
    overlays::Line,
    shell::Shell,
    theme::{button_ground, look},
    ui::{
        self, Weight,
        rows::{Row, needs_you},
    },
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::connectors::{self, Act, Row as Connector};
use meh_link::api::connectors::TryConnector;
use meh_link::{api::connectors::SignOut, shared::ToolOwner};

const MORE: &str = "more-of-sign-in";

impl Shell {
    pub(in crate::settings) fn way_in_rows(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut rows = vec![self.way_in_row(it, cx)];
        if self.how_far_it_is(it.id, cx).is_none() {
            let page = self.page_of_connector(it.id);
            let scopes = page.map(|page| connectors::scopes(&page));
            rows.extend(self.scopes_row(&scopes.unwrap_or_default(), cx));
        }
        rows
    }

    pub(in crate::settings) fn way_in_row(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, way) = (it.id, &it.way_in);
        if let Some(words) = self.how_far_it_is(id, cx) {
            let cancel = self.sign_in_button(id, "Sign in", false, cx);
            let row = match way.acts.contains(&Act::SwitchAccount) {
                true => Row::new(way.words.clone()).detail(words),
                false => Row::new(words),
            };
            let row = row.lead(ui::spinner(&look(cx)));
            return row.control(cancel).render(cx);
        }
        let is_leaving = self.is_doing(|its: &SignOut| its.connector == id, cx)
            && way.acts.contains(&Act::SignOut);
        let row = Row::new(way.words.clone()).detail(way.about.clone());
        let row = match way.needs_you {
            true => row.lead(needs_you(cx)),
            false => row,
        };
        let row = if is_leaving {
            row.show(ui::busy("Signing out", cx))
        } else if way.acts.is_empty() {
            row
        } else {
            let buttons = way.acts.iter().map(|act| self.way_in_button(it, act, cx));
            row.control(div().flex().items_center().gap(px(8.)).children(buttons))
        };
        row.render(cx)
    }

    fn scopes_row(&self, scopes: &[String], cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if scopes.is_empty() {
            return None;
        }
        let shows_all = self.fields.connectors.shows_scopes;
        let (all, brief) = (scopes.join(" "), connectors::scopes_in_brief(scopes));
        let is_long = all != brief;
        let row = Row::new("Access").code(if shows_all { all } else { brief });
        let row = match is_long {
            true => {
                let words = if shows_all { "Show less" } else { "Show all" };
                let more = ui::button("scopes", words, Weight::Plain, cx).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.fields.connectors.shows_scopes = !shows_all;
                        cx.notify();
                    },
                ));
                row.control(more)
            }
            false => row,
        };
        Some(row.render(cx))
    }

    fn way_in_button(&self, it: &Connector, act: &Act, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, name) = (it.id, &it.name);
        let button = |words: &'static str, cx: &App| ui::button(words, words, Weight::Plain, cx);
        match act {
            Act::SignIn => self
                .sign_in_button(id, "Sign in", false, cx)
                .named(format!("Sign in to {name}")),
            Act::SignInAgain => self
                .sign_in_button(id, "Sign in again", false, cx)
                .named(format!("Sign in to {name} again")),
            Act::SignOut => button("Sign out", cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.sign_out_of_connector(id, cx)))
                .named(format!("Sign out of {name}")),
            Act::SwitchAccount => ui::more(MORE, &self.spots, &self.holes, cx)
                .bg(button_ground(&look(cx)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let at = shell.spots.menu(MORE);
                    let switch = Line::new("Switch account", move |shell, window, cx| {
                        shell.sign_in_to_connector(id, window, cx)
                    });
                    shell.show_menu(at, vec![switch], window, cx);
                })),
            Act::AddKey => {
                button("Add a key…", cx).on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(id) = id.connector() {
                        shell.add_connector_key(id, window, cx);
                    }
                }))
            }
            Act::SetKey(secret) | Act::ChangeKey(secret) => {
                let words = match act {
                    Act::SetKey(_) => "Set key…",
                    _ => "Change key…",
                };
                let secret = secret.clone();
                button(words, cx).on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(id) = id.connector() {
                        shell.set_connector_secret(id, secret.clone(), window, cx);
                    }
                }))
            }
        }
    }

    fn sign_out_of_connector(&self, connector: ToolOwner, cx: &mut Context<Self>) {
        self.stops(|its: &TryConnector| its.connector == connector, cx);
        self.does(SignOut { connector }, cx);
    }
}
