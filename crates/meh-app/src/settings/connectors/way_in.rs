use crate::{
    look::{button_ground, look},
    names::Named as _,
    over::Line,
    rows::{Row, needs_you},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::connectors::{self, Act, Row as Connector};
use meh_link::{api::connectors::SignOut, client::ClientError, shared::Whose};

const SCOPES_IN_SIGHT: usize = 12;
const MORE: &str = "more-of-sign-in";

fn together<E: IntoElement>(controls: impl IntoIterator<Item = E>) -> Div {
    div().flex().items_center().gap(px(8.)).children(controls)
}

impl Shell {
    pub(in crate::settings) fn way_in_rows(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let its = &self.fields.connectors;
        let mut rows = vec![self.way_in_row(it, cx)];
        if its.how_far_it_is(it.id).is_none() {
            let page = self.hub.read(cx).connector(it.id);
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
        let its = &self.fields.connectors;
        let (id, way) = (it.id, &it.way_in);
        if let Some(words) = its.how_far_it_is(id) {
            let cancel = self.sign_in_button(id, "Sign in", false, cx);
            let row = match way.acts.contains(&Act::SwitchAccount) {
                true => Row::new(way.words.clone()).detail(words),
                false => Row::new(words),
            };
            let row = row.lead(ui::spinner("signing-in", &look(cx)));
            return row.control(cancel).render(cx);
        }
        let is_leaving = its.signing_out.contains(&id) && way.acts.contains(&Act::SignOut);
        let row = Row::new(way.words.clone()).detail(way.about.clone());
        let settings = &self.hub.read(cx).index.state;
        let is_on = id.extension().is_none_or(|id| settings.has_on(id.as_str()));
        let row = match way.needs_you && is_on {
            true => row.lead(needs_you(cx)),
            false => row,
        };
        let says_so_elsewhere = settings.extensions.get(&id.to_string());
        let says_so_elsewhere = says_so_elsewhere.is_none_or(|kept| kept.service.is_some());
        let row = match is_on || says_so_elsewhere {
            true => row,
            false => row.state("Off", cx),
        };
        let row = if is_leaving {
            row.show(ui::busy("Signing out", cx))
        } else if way.acts.is_empty() {
            row
        } else {
            let buttons = way.acts.iter().map(|act| self.way_in_button(it, act, cx));
            row.control(together(buttons.collect::<Vec<_>>()))
        };
        row.render(cx)
    }

    fn scopes_row(&self, scopes: &[String], cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if scopes.is_empty() {
            return None;
        }
        let shows_all = self.fields.connectors.shows_scopes;
        let row = Row::new("Access").code(in_sight(scopes, shows_all));
        let row = match scopes.len() > SCOPES_IN_SIGHT {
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
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.sign_out_of_connector(id, window, cx)
                }))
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

    fn sign_out_of_connector(&mut self, id: Whose, window: &mut Window, cx: &mut Context<Self>) {
        let it = connectors::row_of(&self.hub.read(cx).index, id);
        let (Some(link), Some(it)) = (self.link(cx), it) else {
            return;
        };
        let failed = format!("Couldn't sign out of {}", it.name);
        let its = &mut self.fields.connectors;
        its.signing_out.insert(id);
        its.trying.remove(&id);
        let asked = link.ask(SignOut { connector: id });
        let asked = async move {
            match asked.await {
                Ok(_) | Err(ClientError::Lost) => Ok(()),
                Err(error) => Err(error),
            }
        };
        self.ask_either(asked, window, cx, move |shell, answer, _, cx| {
            shell.fields.connectors.signing_out.remove(&id);
            if let Err(why) = answer {
                shell.failed(&failed, &why, cx);
            }
        });
        cx.notify();
    }
}

fn in_sight(scopes: &[String], shows_all: bool) -> String {
    match scopes.get(..SCOPES_IN_SIGHT) {
        Some(first) if !shows_all && scopes.len() > SCOPES_IN_SIGHT => {
            let more = scopes.len() - SCOPES_IN_SIGHT;
            format!("{} and {more} more", first.join(" "))
        }
        _ => scopes.join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_long_list_of_what_it_may_do_starts_short() {
        let all: Vec<_> = (1..=SCOPES_IN_SIGHT + 2)
            .map(|at| format!("s{at}"))
            .collect();
        let first = all[..SCOPES_IN_SIGHT].join(" ");
        assert_eq!(in_sight(&all, false), format!("{first} and 2 more"));
        assert_eq!(in_sight(&all, true), all.join(" "));
        assert_eq!(in_sight(&all[..SCOPES_IN_SIGHT], false), first);
    }
}
