use super::github::together;
use crate::{
    look::look,
    names::Named as _,
    rows::{Row, needs_you},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::connectors::{Act, Row as Connector};
use meh_link::api::SignedOut;
use meh_proto::id::ConnectorId;

const SCOPES_IN_SIGHT: usize = 8;

impl Shell {
    pub(super) fn way_in_rows(&self, it: &Connector, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let its = &self.fields.connectors;
        let (id, way) = (it.id, &it.way_in);
        if let Some(words) = its.how_far_it_is(id) {
            let cancel = self.sign_in_button(id, "Sign in", false, cx);
            let row = Row::new(words).lead(ui::spinner("signing-in", &look(cx)));
            return vec![row.control(cancel).render(cx)];
        }
        let is_leaving = its.signing_out.contains(&id) && way.acts.contains(&Act::SignOut);
        let is_signed_out = it.wants_sign_in.is_some();
        let about = match its.may_still_be_let_in.contains(&id) && is_signed_out {
            true => still_open(it),
            false => way.about.clone(),
        };
        let row = Row::new(way.words.clone()).detail(about);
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
            row.control(together(buttons.collect::<Vec<_>>()))
        };
        let mut rows = vec![row.render(cx)];
        rows.extend(self.scopes_row(&way.scopes, cx));
        rows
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
            Act::AddKey => button("Add a key…", cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.add_connector_key(id, window, cx)),
            ),
            Act::PasteToken => {
                button("Paste a token…", cx).on_click(cx.listener(move |shell, _, window, cx| {
                    shell.paste_github_token(Some(id), window, cx)
                }))
            }
            Act::SetKey(secret) | Act::ChangeKey(secret) => {
                let words = match act {
                    Act::SetKey(_) => "Set key…",
                    _ => "Change key…",
                };
                let secret = secret.clone();
                button(words, cx).on_click(cx.listener(move |shell, _, window, cx| {
                    shell.set_connector_secret(id, secret.clone(), window, cx)
                }))
            }
        }
    }

    fn sign_out_of_connector(
        &mut self,
        id: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connectors = &self.hub.read(cx).index.state.connectors;
        let (Some(link), Some(it)) = (self.link(cx), connectors.get(&id)) else {
            return;
        };
        let failed = format!("Couldn't sign out of {}", it.name);
        let its = &mut self.fields.connectors;
        its.signing_out.insert(id);
        its.refused.remove(&id);
        its.trying.remove(&id);
        let asked = link.sign_out_of_connector(id);
        self.ask_either(asked, window, cx, move |shell, answer, _, cx| {
            let its = &mut shell.fields.connectors;
            its.signing_out.remove(&id);
            match answer {
                Ok(SignedOut {
                    may_still_be_let_in: true,
                }) if !its.is_signing_in(id) => {
                    its.may_still_be_let_in.insert(id);
                }
                Ok(_) => {}
                Err(why) => shell.failed(&failed, &why, cx),
            }
        });
        cx.notify();
    }
}

fn still_open(it: &Connector) -> String {
    let place = it.host.as_ref().unwrap_or(&it.name);
    format!("Couldn't end its access at {place}")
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
        let all: Vec<_> = (1..=10).map(|at| format!("s{at}")).collect();
        let eight = all[..8].join(" ");
        assert_eq!(in_sight(&all, false), format!("{eight} and 2 more"));
        assert_eq!(in_sight(&all, true), all.join(" "));
        assert_eq!(in_sight(&all[..8], false), eight);
    }
}
