mod github;

use crate::{
    groups::Grouped,
    look::look,
    over::{Answer, Line, Wait, then},
    rows::{Head, Row, failed, group, needs_you, panel, section},
    settings::search::Search,
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, mono, sentence},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, Found, Row as Connector},
    link::Link,
    servers,
    sidebar::Page,
    words,
};
use meh_desktop::browser::Door;
use meh_link::{
    api::{FoundServer, for_worker},
    client::ClientError,
    shared::{self, McpServer, Op},
};
use meh_proto::{
    extension::Known,
    id::{ConnectorId, DeviceId},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct State {
    found: BTreeMap<DeviceId, Vec<FoundServer>>,
    trying: BTreeMap<ConnectorId, Task<()>>,
    signing_in: Option<(ConnectorId, Task<()>)>,
    refused: BTreeMap<ConnectorId, String>,
    open: bool,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            open: false,
            refused: BTreeMap::new(),
            ..self
        }
    }

    fn problems_of(&self, it: &Connector) -> Vec<String> {
        if self.trying.contains_key(&it.id) || it.wants_sign_in.is_some() {
            return vec![];
        }
        let refused = self.refused.get(&it.id).filter(|_| it.problems.is_empty());
        it.problems.iter().chain(refused).cloned().collect()
    }

    fn is_signing_in(&self, id: ConnectorId) -> bool {
        self.signing_in.as_ref().is_some_and(|(its, _)| *its == id)
    }
}

impl Shell {
    pub fn arrive_at_connectors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let workers = self.hub.read(cx).index.workers.iter();
        let online: Vec<_> = workers
            .filter(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .collect();
        for worker in online {
            let asked = link.ask_worker(worker, for_worker::FindServers {});
            self.ask_either(asked, window, cx, move |shell, found, _, _| {
                let found = found.unwrap_or_default();
                shell.fields.connectors.found.insert(worker, found);
            });
        }
    }

    pub fn render_connectors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add = ui::button("add-connector", "Add connector", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_connector(window, cx)));
        let index = &self.hub.read(cx).index;
        let mut connectors = connectors::rows(index);
        let found = connectors::to_import(index, &self.fields.connectors.found);
        let search = self.search_page(Page::Connectors, connectors.len(), window, cx);
        let state = &self.hub.read(cx).index.state;
        connectors.retain(|it| {
            let group = state
                .connectors
                .get(&it.id)
                .and_then(|it| it.group.as_deref());
            search.finds(&it.name, &[Some(&it.address), group])
        });
        let rows = connectors.into_iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, connector)| self.render_connector_line(at, connector, cx))
            .collect();
        let mut content = vec![Head::new("Connectors").action(add).render()];
        let is_searched = search.is_on();
        let has_github = !is_searched || search.finds("GitHub", &[]);
        content.extend(search.field);
        content.extend(has_github.then(|| group([self.github_row(cx)])));
        if !rows.is_empty() {
            content.push(group(rows));
        } else if !is_searched {
            let words = "Give your agents more tools. A connector is an MCP server you add once.";
            content.push(ui::quiet(words, cx).text_size(px(13.)).into_any_element());
        } else if !has_github {
            content.push(Search::nothing(cx));
        }
        if !found.is_empty() {
            let rows = found.into_iter().enumerate().map(|(at, found)| {
                let (name, about) = (found.is.name.clone(), found.about.clone());
                let import =
                    ui::button(("import", at), "Import", Weight::Plain, cx).on_click(cx.listener(
                        move |shell, _, window, cx| shell.import_connector(&found, window, cx),
                    ));
                Row::new(name).detail(about).control(import).render(cx)
            });
            content.push(section("Found on your devices", rows.collect::<Vec<_>>()));
        }
        content
    }

    fn render_connector_line(
        &self,
        at: usize,
        it: Connector,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = it.id;
        let state = &self.hub.read(cx).index.state;
        let group = state.connectors.get(&id).and_then(|it| it.group.clone());
        let is_trying = self.fields.connectors.trying.contains_key(&id);
        let problem = self.fields.connectors.problems_of(&it).into_iter().next();
        let row = Row::new(it.name);
        let row = match (it.wants_sign_in, problem) {
            (Some(why), _) => row.lead(needs_you(cx)).detail(why),
            (None, Some(problem)) => {
                let mark = ui::icon("x").text_color(look(cx).failed);
                row.lead(mark).detail(problem)
            }
            (None, None) => row.icon("plug", cx),
        };
        let row = row
            .show_some(is_trying.then(|| ui::busy("Checking", cx)))
            .show_some(group.map(|group| ui::tag(group, true, cx)));
        let row = match it.wants_sign_in {
            Some(_) => row.control(self.connector_sign_in(id, cx)),
            None => row,
        };
        row.opens(
            ("connector", at),
            cx.listener(move |shell, _, window, cx| shell.go(At::Connector(id), window, cx)),
        )
        .render(cx)
    }

    pub fn connector_sign_in(&self, id: ConnectorId, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = |what: &str| SharedString::from(format!("{what}-{id}"));
        if self.fields.connectors.is_signing_in(id) {
            return ui::button(key("stop"), "Cancel", Weight::Plain, cx).on_click(cx.listener(
                |shell, _, _, cx| {
                    cx.stop_propagation();
                    shell.fields.connectors.signing_in = None;
                    cx.notify();
                },
            ));
        }
        ui::button(key("sign-in"), "Sign in", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.sign_in_to_connector(id, window, cx)
            },
        ))
    }

    pub fn render_connector(&self, id: ConnectorId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id) else {
            return vec![];
        };
        let it = connectors::row(index, id, connector);
        let is_trying = self.fields.connectors.trying.contains_key(&id);
        let more = ui::more("connector", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("connector");
                shell.show_connector_menu(id, at, window, cx)
            }));
        let problems = self.fields.connectors.problems_of(&it);
        let who = it
            .signed_in
            .map(|who| ui::quiet(format!("Signed in as {who}"), cx));
        let about = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(mono(it.address).text_color(look(cx).quiet))
            .children(who);
        let mut rows = vec![];
        if let Some(why) = it.wants_sign_in {
            let is_waiting = self.fields.connectors.is_signing_in(id);
            let words = if is_waiting {
                "Waiting for your browser"
            } else {
                why
            };
            let sign_in = self.connector_sign_in(id, cx);
            let row = Row::new(words).lead(needs_you(cx)).control(sign_in);
            rows.push(row.render(cx));
        }
        for problem in problems {
            let again = self.try_button("Try again", id, cx);
            rows.push(failed(problem, cx).control(again).render(cx));
        }
        rows.push(self.group_row(Grouped::Connector(id), cx));
        let is_open = self.fields.connectors.open;
        if it.tools.is_empty() && (is_trying || rows.len() == 1) {
            let row = Row::new("Tools");
            let row = if is_trying {
                row.show(ui::busy("Checking", cx))
            } else {
                row.control(self.try_button("Check for tools", id, cx))
            };
            rows.push(row.render(cx));
        } else if !it.tools.is_empty() {
            let words = if is_open { "Hide" } else { "Show" };
            let see = ui::button("tools", words, Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.fields.connectors.open = !is_open;
                    cx.notify();
                },
            ));
            let count = words::count(it.tools.len() as u64, "tool");
            let row = Row::new(count).detail(it.weight).control(see);
            rows.push(row.render(cx));
            if is_open {
                let names = mono(it.tools.join(", ")).text_color(look(cx).quiet);
                rows.push(panel(cx).id("names").child(names.min_w_0()));
            }
        }
        vec![
            Head::new(it.name)
                .below(self.at, &cx.weak_entity(), cx)
                .about(about)
                .action(more)
                .render(),
            group(rows),
        ]
    }

    fn try_button(
        &self,
        words: &'static str,
        id: ConnectorId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::button(words, words, Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                shell.try_connector_after(id, std::future::ready(Ok(())), window, cx)
            },
        ))
    }

    fn add_connector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setup = Setup::connector(window, cx);
        setup.field.update(cx, |field, cx| field.focus(window, cx));
        (self.setup, self.over) = (Some(setup), None);
        cx.notify();
    }

    pub fn render_add_connector(
        &self,
        setup: &Setup,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let is_ready = !setup.field.read(cx).value().trim().is_empty();
        let mut content = vec![field("Address or command", &setup.field, cx)];
        content.extend(self.group_of_new(cx));
        let add = self.next_button("Add", is_ready, cx);
        content.push(self.foot(None, vec![add], cx));
        ("Add a connector".into(), content)
    }

    pub fn connector_next(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        if typed.is_empty() {
            return;
        }
        let Some((name, server)) = servers::read(typed) else {
            setup.trouble = Some("That isn't a command or an address.".into());
            return cx.notify();
        };
        let group = setup.group.take();
        self.close_setup(window, cx);
        if let Some(id) = self.set_up_connector(name, server, group, None, window, cx) {
            self.go(At::Connector(id), window, cx);
        }
    }

    fn import_connector(&mut self, found: &Found, window: &mut Window, cx: &mut Context<Self>) {
        let (is, from) = (&found.is, (found.worker, found.is.id.clone()));
        let (name, server) = (is.name.clone(), is.server.clone());
        self.set_up_connector(name, server, found.group.clone(), Some(from), window, cx);
    }

    fn set_up_connector(
        &mut self,
        name: String,
        server: McpServer,
        group: Option<String>,
        from: Option<(DeviceId, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ConnectorId> {
        let link = self.link(cx)?;
        let index = &self.hub.read(cx).index;
        let name = connectors::free_name(index, &name);
        let id = ConnectorId::made_at(meh_client::now_ms());
        let mut ops = vec![Op::Connector { id, name, server }];
        if group.is_some() {
            ops.push(Op::ConnectorGroup { id, group });
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "a new thing waits for the gateway"
        )]
        let changed = link.change(ops);
        let imported = from.map(|(worker, found)| {
            let link = link.clone();
            move || link.import_secrets(id, worker, found)
        });
        let work = async move {
            changed.await?;
            match imported {
                Some(import) => import().await,
                None => Ok(()),
            }
        };
        self.try_connector_after(id, work, window, cx);
        Some(id)
    }

    fn try_connector_after(
        &mut self,
        id: ConnectorId,
        before: impl Future<Output = Result<(), ClientError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let work = cx.spawn_in(window, async move |shell, cx| {
            let prepared = before.await;
            let tried = match prepared {
                Ok(()) => Ok(link.try_connector(id).await),
                Err(error) => Err(error),
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.connectors.trying.remove(&id);
                match tried {
                    Ok(Ok(_)) => {}
                    Ok(Err(refused)) => {
                        let words = sentence(&refused.to_string());
                        let words = words.trim_end_matches('.').to_owned();
                        shell.fields.connectors.refused.insert(id, words);
                    }
                    Err(error) => {
                        shell.failed("Couldn't set up that connector", &error.to_string(), cx)
                    }
                }
                cx.notify();
            });
        });
        self.fields.connectors.refused.remove(&id);
        self.fields.connectors.trying.insert(id, work);
        cx.notify();
    }

    fn sign_in_to_connector(
        &mut self,
        id: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id).cloned() else {
            return;
        };
        self.sign_in_after(id, connector, async { Ok(()) }, window, cx);
    }

    pub fn connect_to(
        &mut self,
        known: &'static Known,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let id = ConnectorId::made_at(meh_client::now_ms());
        let connector = shared::Connector {
            name: connectors::free_name(&self.hub.read(cx).index, known.name),
            server: McpServer::Http {
                url: known.url.to_owned(),
                secrets: BTreeMap::new(),
                sign_in: true,
            },
            group: group.clone(),
        };
        let added = Op::Connector {
            id,
            name: connector.name.clone(),
            server: connector.server.clone(),
        };
        let grouped = group.map(|group| Op::ConnectorGroup {
            id,
            group: Some(group),
        });
        #[expect(
            clippy::disallowed_methods,
            reason = "a new thing waits for the gateway"
        )]
        let changed = link.change([added].into_iter().chain(grouped).collect());
        self.sign_in_after(id, connector, changed, window, cx);
    }

    fn sign_in_after(
        &mut self,
        id: ConnectorId,
        connector: shared::Connector,
        before: impl Future<Output = Result<(), ClientError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let work = cx.spawn_in(window, async move |shell, cx| {
            let opened = match before.await {
                Ok(()) => open_the_browser(&link, id).await,
                Err(error) => Err(said(error)),
            };
            let done = match opened {
                Err(error) => Err(error),
                Ok((door, page)) => {
                    let _ = shell.update(cx, |_, cx| cx.open_url(&page));
                    let signs_in = signing_in(&connector.server).map(|server| Op::Connector {
                        id,
                        name: connector.name.clone(),
                        server,
                    });
                    come_back(&link, id, door, signs_in).await
                }
            };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.fields.connectors.signing_in = None;
                match done {
                    Ok(()) => {
                        shell.try_connector_after(id, std::future::ready(Ok(())), window, cx);
                    }
                    Err(error) => shell.failed("Couldn't sign in", &error, cx),
                }
                cx.notify();
            });
        });
        self.fields.connectors.signing_in = Some((id, work));
        cx.notify();
    }

    fn show_connector_menu(
        &mut self,
        id: ConnectorId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id).cloned() else {
            return;
        };
        let mut lines = vec![];
        lines.push(Line::new("Try it now", move |shell, window, cx| {
            shell.try_connector_after(id, std::future::ready(Ok(())), window, cx)
        }));
        if matches!(&connector.server, McpServer::Http { secrets, .. } if secrets.is_empty()) {
            let has_session = index.sign_ins.contains_key(&id);
            let words = if has_session {
                "Sign in again"
            } else {
                "Sign in"
            };
            lines.push(Line::new(words, move |shell, window, cx| {
                shell.sign_in_to_connector(id, window, cx)
            }));
        }
        for secret in servers::secrets(&connector.server) {
            lines.push(Line::new(
                format!("Set {secret}…"),
                move |shell, window, cx| shell.set_connector_secret(id, secret.clone(), window, cx),
            ));
        }
        let (name, server) = (connector.name.clone(), connector.server.clone());
        lines.push(Line::new("Add a key…", move |shell, window, cx| {
            shell.add_connector_key(id, name.clone(), server.clone(), window, cx)
        }));
        let (name, server) = (connector.name.clone(), connector.server.clone());
        lines.push(Line::new("Rename", move |shell, window, cx| {
            let server = server.clone();
            shell.ask_for(
                "Rename this connector",
                &name,
                "Rename",
                move |shell, name, _, cx| {
                    let server = server.clone();
                    shell.change(Op::Connector { id, name, server }, cx);
                },
                window,
                cx,
            );
        }));
        let name = connector.name;
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm_removal(
                    format!("Remove {name}?"),
                    "Agents lose its tools in every project, and your gateway forgets its key or sign-in.",
                    vec![],
                    "Remove connector",
                    then(move |shell, window, cx| {
                        shell.change(Op::ConnectorGone { id }, cx);
                        shell.leave_removed(Page::Connectors, window, cx);
                    }),
                    window,
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
    }

    fn add_connector_key(
        &mut self,
        id: ConnectorId,
        name: String,
        server: McpServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, usual) = match &server {
            McpServer::Command { .. } => (
                "Which environment variable? Something like LINEAR_API_KEY.",
                "",
            ),
            McpServer::Http { .. } => ("Which header does the key go in?", "Authorization"),
        };
        self.ask_for(
            title,
            usual,
            "Continue",
            move |shell, typed, window, cx| {
                let (server, secret) = with_key(&name, server.clone(), typed);
                let name = name.clone();
                shell.change(Op::Connector { id, name, server }, cx);
                shell.set_connector_secret(id, secret, window, cx);
            },
            window,
            cx,
        );
    }

    fn set_connector_secret(
        &mut self,
        id: ConnectorId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_for_secret(
            format!("What's {name}? Your gateway keeps it for every device that needs it."),
            move |shell, value, _, cx| {
                let Some(link) = shell.link(cx) else {
                    return Answer::Done;
                };
                Answer::Waits(Wait {
                    on: link.set_connector_secret(id, name.clone(), value),
                    to: format!("save {name}"),
                    then: then(move |shell, window, cx| {
                        shell.try_connector_after(id, std::future::ready(Ok(())), window, cx)
                    }),
                })
            },
            window,
            cx,
        );
    }
}

fn signing_in(server: &McpServer) -> Option<McpServer> {
    match server {
        McpServer::Http {
            url,
            secrets,
            sign_in: false,
        } => Some(McpServer::Http {
            url: url.clone(),
            secrets: secrets.clone(),
            sign_in: true,
        }),
        _ => None,
    }
}

fn with_key(name: &str, mut server: McpServer, typed: String) -> (McpServer, String) {
    let secret = match &mut server {
        McpServer::Command { secrets, .. } => {
            if !secrets.contains(&typed) {
                secrets.push(typed.clone());
            }
            typed
        }
        McpServer::Http {
            secrets, sign_in, ..
        } => {
            *sign_in = false;
            let held = format!("{name} {typed}");
            secrets.insert(typed, held.clone());
            held
        }
    };
    (server, secret)
}

async fn open_the_browser(link: &Link, id: ConnectorId) -> Result<(Door, String), String> {
    let door = link.run(async { Ok(Door::open().await) }).await;
    let door = door.map_err(said)?.map_err(lost)?;
    let begun = link.begin_sign_in(id, door.redirect()).await;
    Ok((door, begun.map_err(said)?.url))
}

async fn come_back(
    link: &Link,
    id: ConnectorId,
    door: Door,
    signs_in: Option<Op>,
) -> Result<(), String> {
    let back = link.run(async { Ok(door.wait().await) }).await;
    let back = back.map_err(said)?.map_err(lost)?;
    if let Some(op) = signs_in {
        #[expect(
            clippy::disallowed_methods,
            reason = "the sign-in after it needs it done"
        )]
        link.change(vec![op]).await.map_err(said)?;
    }
    link.finish_sign_in(id, back).await.map_err(said)
}

fn said(error: ClientError) -> String {
    error.to_string()
}

fn lost(error: std::io::Error) -> String {
    format!("couldn't wait for your browser: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_key_takes_the_place_of_a_sign_in() {
        let server = McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: BTreeMap::new(),
            sign_in: true,
        };
        let (server, secret) = with_key("linear", server, "Authorization".into());
        assert_eq!(secret, "linear Authorization");
        assert_eq!(signing_in(&server).map(|_| ()), Some(()));
        let McpServer::Http {
            secrets, sign_in, ..
        } = server
        else {
            unreachable!()
        };
        assert_eq!(
            (secrets["Authorization"].as_str(), sign_in),
            (secret.as_str(), false)
        );
    }
}
