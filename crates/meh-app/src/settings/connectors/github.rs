use super::Key;
use crate::{
    look::look,
    names::Named as _,
    over::{Answer, then},
    rows::{Head, Row, group, needs_you, section_with},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    connectors::{GitHub, Row as Connector},
    popular::{self, GITHUB, GITHUB_TOKENS},
};
use meh_link::shared::Op;
use meh_proto::id::ConnectorId;

const AUTHORIZATION: &str = "Authorization";

fn together<E: IntoElement>(controls: impl IntoIterator<Item = E>) -> Div {
    div().flex().items_center().gap(px(8.)).children(controls)
}

impl Shell {
    pub(super) fn github_row(&self, it: &GitHub, cx: &mut Context<Self>) -> Stateful<Div> {
        let github = &self.hub.read(cx).index.github;
        let mut tools = it.tools.iter();
        let trouble = tools.find_map(|its| {
            let problem = self.fields.connectors.problems_of(its).into_iter().next();
            its.wants_sign_in.map(str::to_owned).or(problem)
        });
        let row = Row::new(GITHUB.name);
        let row = match trouble {
            _ if it.needs_you => row.lead(needs_you(cx)).detail(it.about),
            Some(why) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                row.lead(mark).detail(why)
            }
            None => row.icon("github", cx).detail(it.about),
        };
        let row = match github.who.clone().filter(|_| github.is_signed_in()) {
            Some(who) => row.state(who, cx),
            None if it.needs_you => row.control(self.github_sign_in(cx)),
            None => row,
        };
        let open = cx.listener(|shell, _, window, cx| shell.go(At::GitHub, window, cx));
        row.opens("github-row", open).render(cx)
    }

    fn github_sign_in(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::button("github", "Sign in", Weight::Plain, cx)
            .bg(look(cx).raise_3)
            .on_click(cx.listener(|shell, _, window, cx| {
                cx.stop_propagation();
                shell.sign_in_to_github(window, cx)
            }))
            .named("Sign in to GitHub")
    }

    pub fn render_github_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let GitHub {
            needs_you: is_needed,
            tools,
            offers,
            ..
        } = self.shown_connectors(cx).github;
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
            None => row.control(self.github_sign_in(cx)),
        };
        let row = match is_needed {
            true => row.lead(needs_you(cx)),
            false => row,
        };

        let is_there = |id: ConnectorId| tools.iter().any(|it| it.id == id);
        let offers = offers
            .into_iter()
            .filter(|it| !it.added.is_some_and(is_there));
        let offers: Vec<_> = offers.collect();
        let has_none = tools.is_empty();
        let where_it_goes = self
            .where_it_goes(cx)
            .filter(|_| has_none || !offers.is_empty());
        let refused = tools.iter().find(|it| self.wants_another_token(it, cx));
        let refused = refused.map(|it| it.id);
        let tools = tools.into_iter().enumerate();
        let mut rows: Vec<_> = tools
            .map(|(at, it)| self.render_connector_line(at, it, cx))
            .collect();
        for (at, offer) in offers.into_iter().enumerate() {
            let row = Row::new("Found on your devices").detail(offer.about.clone());
            let row = row.show_some(offer.group.clone().map(|group| ui::tag(group, true, cx)));
            let row = match offer.added {
                Some(_) => row.show(ui::busy("Checking", cx)),
                None => row.control(
                    ui::button(("found", at), "Add", Weight::Plain, cx).on_click(cx.listener(
                        move |shell, _, window, cx| shell.add_offered(offer.clone(), window, cx),
                    )),
                ),
            };
            rows.push(row.render(cx));
        }
        if has_none || refused.is_some() {
            let make = ui::button("make-token", "Make one", Weight::Plain, cx)
                .on_click(|_, _, cx| cx.open_url(GITHUB_TOKENS))
                .named("Make a token on GitHub");
            let paste = ui::button("paste-token", "Paste it", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.paste_github_token(refused, window, cx)
                }))
                .named("Paste a GitHub token");
            let words = match refused {
                Some(_) => "Another token",
                None => "A token of your own",
            };
            let row = Row::new(words).detail("Agents can do whatever it allows");
            rows.push(row.control(together([make, paste])).render(cx));
        }
        vec![
            Head::new(GITHUB.name)
                .below(self.at, &cx.weak_entity(), cx)
                .render(),
            group([row.render(cx)]),
            section_with("Tools for agents", div().children(where_it_goes), rows),
        ]
    }

    fn wants_another_token(&self, it: &Connector, cx: &App) -> bool {
        let connectors = &self.hub.read(cx).index.state.connectors;
        let server = connectors.get(&it.id).map(|connector| &connector.server);
        let takes_one = server.is_some_and(popular::takes_a_token);
        takes_one && !self.fields.connectors.problems_of(it).is_empty()
    }

    fn paste_github_token(
        &mut self,
        instead_of: Option<ConnectorId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_secret(
            "What's the token? Your gateway keeps it for every device that needs it.",
            move |shell, token, window, cx| {
                match instead_of {
                    None => shell.add_github_tools(token, window, cx),
                    Some(id) => shell.replace_github_token(id, token, window, cx),
                }
                Answer::Done
            },
            window,
            cx,
        );
    }

    fn replace_github_token(
        &mut self,
        id: ConnectorId,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connectors = &self.hub.read(cx).index.state.connectors;
        let (Some(link), Some(it)) = (self.link(cx), connectors.get(&id).cloned()) else {
            return;
        };
        let (server, secret) = super::with_key(&it.name, it.server, AUTHORIZATION.into());
        let token = popular::as_sent(&server, token);
        let name = it.name;
        #[expect(
            clippy::disallowed_methods,
            reason = "the token after it needs it done"
        )]
        let changed = link.change(vec![Op::Connector { id, name, server }]);
        let work = async move {
            changed.await?;
            link.set_connector_secret(id, secret, token).await
        };
        self.try_connector_after(id, work, window, cx);
    }

    fn add_github_tools(&mut self, token: String, window: &mut Window, cx: &mut Context<Self>) {
        let server = GITHUB.server();
        let token = popular::as_sent(&server, token);
        let (server, secret) = super::with_key(GITHUB.name, server, AUTHORIZATION.into());
        let group = self.fields.connectors.adds_to.clone();
        self.set_up_connector(
            GITHUB.name.into(),
            server,
            group,
            Key::Typed { secret, token },
            window,
            cx,
        );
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
