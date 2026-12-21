use super::{
    fit::{Act, Entry},
    lines::{Mine, described},
};
use crate::{
    emblem,
    look::{button_ground, look},
    names::Named as _,
    over::{Answer, then},
    rows::{Head, Row, group, needs_you, section_with},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::{GITHUB, GITHUBS_SITE, GitHub, Row as Connector},
    servers::{AUTHORIZATION, LeadsTo},
};
use meh_link::api::{Hidden, connectors::NewKey};
use meh_proto::id::ConnectorId;

pub(super) fn together<E: IntoElement>(controls: impl IntoIterator<Item = E>) -> Div {
    div().flex().items_center().gap(px(8.)).children(controls)
}

impl Shell {
    pub(super) fn github_row(
        &self,
        it: &GitHub,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let github = &self.hub.read(cx).index.github;
        let tools = it.tools.iter().find_map(|its| self.standing(its, cx));
        let standing = match it.state {
            Some(words) if it.needs_you => {
                Some((needs_you(cx).into_any_element(), SharedString::from(words)))
            }
            _ => tools,
        };
        let says = standing.as_ref().map(|(_, words)| words.clone());
        let (mark, words) = match standing {
            Some((mark, words)) => (Some(mark), Some(words)),
            None => {
                let who = github.who.clone().filter(|_| github.is_signed_in());
                let in_a_list = || it.tools.iter().find_map(|its| its.way_in.in_a_list);
                let words = who.or_else(|| it.state.or_else(in_a_list).map(str::to_owned));
                (None, words.map(SharedString::from))
            }
        };
        let act = it.needs_you.then(|| {
            let [whole, icon] = [false, true].map(|is_an_icon| {
                let button = self.github_sign_in(is_an_icon, cx);
                button.into_any_element()
            });
            Act {
                words: Some("Sign in"),
                draw: Box::new(move |is_an_icon| if is_an_icon { icon } else { whole }),
            }
        });
        let entry = Entry {
            icon: emblem::githubs(emblem::IN_A_ROW, cx),
            name: GITHUB.into(),
            from: None,
            leads_to: LeadsTo::Host(GITHUBS_SITE.to_owned()),
            only_for: None,
            mark,
            words,
            has_failed: false,
            act,
            remove: None,
            opens: true,
        };
        let row = self.connector_row(entry, window, cx);
        let row = row.focus(self.focus_of(Mine::GitHub));
        let open = cx.listener(|shell, _, window, cx| shell.go(At::GitHub, window, cx));
        row.opens("github-row", open)
            .render(cx)
            .aria_description(described(it.about, says, None))
            .tooltip(ui::tip(it.about, &self.holes))
            .children(self.brings_into_view(Mine::GitHub))
    }

    fn github_sign_in(&self, is_an_icon: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let button = match is_an_icon {
            true => ui::icon_button("github", "log-in", "Sign in to GitHub", &self.holes, cx),
            false => ui::button("github", "Sign in", Weight::Plain, cx),
        };
        button
            .when(is_an_icon, |icon| icon.bg(button_ground(&look(cx))))
            .on_click(cx.listener(|shell, _, window, cx| {
                cx.stop_propagation();
                shell.sign_in_to_github(window, cx)
            }))
            .named("Sign in to GitHub")
    }

    pub fn render_github_page(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.shown_connectors(cx);
        let cover = self.cover(&shown, window, cx);
        let made_at = shown.github.token_made_at().map(str::to_owned);
        let GitHub {
            needs_you: is_needed,
            tools,
            offers,
            takes_a_token,
            ..
        } = shown.github;
        let github = self.hub.read(cx).index.github.clone();
        let row = Row::new("Pull requests").detail(match (github.cannot_sign_in, github.is_over) {
            (true, _) => "This build of meh can't sign in",
            (false, true) => "Its sign-in expired",
            (false, false) => "So meh can follow, open and merge them",
        });
        let row = match github.who.clone().filter(|_| github.is_signed_in()) {
            Some(who) => {
                let leave = ui::button("github", "Sign out", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.confirm_leaving_github(window, cx)),
                );
                let who = ui::quiet(who, cx).into_any_element();
                let leave = leave.named("Sign out of GitHub").into_any_element();
                row.control(together([who, leave]).gap(px(16.)))
            }
            None if github.cannot_sign_in => row,
            None => row.control(self.github_sign_in(false, cx)),
        };
        let row = match is_needed {
            true => row.lead(needs_you(cx)),
            false => row,
        };

        let takes_a_token = takes_a_token.is_some();
        let where_it_goes = self
            .where_it_goes(cx)
            .filter(|_| takes_a_token || !offers.is_empty());
        let connectors = &self.hub.read(cx).index.state.connectors;
        let adds_to = &self.fields.connectors.adds_to;
        let is_its = |it: &Connector| {
            let its = it.id.connector().and_then(|id| connectors.get(&id));
            its.is_some_and(|its| its.is_for == *adds_to)
        };
        let mut refused = tools.iter();
        let refused = refused.find(|it| is_its(it) && self.wants_another_token(it));
        let refused = refused.and_then(|it| it.id.connector());
        let mut rows: Vec<_> = tools
            .into_iter()
            .map(|it| self.render_connector_line(it, window, cx))
            .collect();
        for offer in offers {
            let place = offer.place.clone().unwrap_or_default();
            let row = Row::new("Found on your devices").detail(format!("From {place}"));
            let row = row.show_some(offer.only_for.clone().map(|name| ui::tag(name, true, cx)));
            let add = ui::button(
                SharedString::from(offer.is.id.clone()),
                "Add",
                Weight::Plain,
                cx,
            )
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.add_offered(&offer, window, cx)),
            );
            rows.push(row.control(add).render(cx));
        }
        if let Some(made_at) = made_at.filter(|_| takes_a_token || refused.is_some()) {
            let make = ui::button("make-token", "Make one", Weight::Plain, cx)
                .on_click(move |_, _, cx| cx.open_url(&made_at))
                .named("Make a token on GitHub");
            let paste = ui::button("paste-token", "Paste it", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.paste_github_token(refused, window, cx)
                }))
                .named("Paste a GitHub token");
            let words = match refused {
                Some(_) => "A new token",
                None => "A token of your own",
            };
            let row = Row::new(words).detail("Agents can do whatever it allows");
            rows.push(row.control(together([make, paste])).render(cx));
        }
        let mut content = vec![
            Head::new(GITHUB)
                .lead(emblem::githubs(emblem::ON_ITS_OWN, cx))
                .about(ui::quiet(GITHUBS_SITE, cx))
                .below(self.at, &cx.weak_entity(), cx)
                .render(),
            group([row.render(cx)]),
            section_with("Tools for agents", div().children(where_it_goes), rows),
        ];
        content.extend(cover);
        content
    }

    fn wants_another_token(&self, it: &Connector) -> bool {
        it.takes_a_token
            && (it.wants_sign_in.is_some() || !self.fields.connectors.problems_of(it).is_empty())
    }

    pub(super) fn paste_github_token(
        &mut self,
        instead_of: Option<ConnectorId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_secret(
            "What's the token? Your gateway keeps it for every device that needs it.",
            move |shell, token, window, cx| match instead_of {
                Some(id) => shell.saves_key(id, AUTHORIZATION.into(), token, cx),
                None => {
                    shell.add_github_tools(token, window, cx);
                    Answer::Done
                }
            },
            window,
            cx,
        );
    }

    fn add_github_tools(&mut self, token: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offer) = self.shown_connectors(cx).github.takes_a_token else {
            return;
        };
        let is_for = self.fields.connectors.adds_to.clone();
        let key = NewKey {
            name: None,
            value: Hidden(token),
        };
        self.set_up_connector(&offer, None, is_for, Some(key), window, cx);
    }

    fn confirm_leaving_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let what = "meh stops following pull requests, and agents can't open them. Any other \
                    gateway you signed in on is signed out too.";
        let leave = then(|shell, _, cx| {
            if let Some(link) = shell.link(cx) {
                let asked = link.leave_github();
                shell.hub.update(cx, |hub, cx| {
                    hub.report(asked, "Couldn't sign out of GitHub", cx)
                });
            }
        });
        self.confirm("Sign out of GitHub?", what, "Sign out", leave, window, cx);
    }
}
