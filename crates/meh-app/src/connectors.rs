use crate::{
    look::look,
    over::{Line, Over, then},
    settings::{add, row, section, setting},
    setup::text,
    shell::{Shell, heading, sentence},
    ui::{self, Weight, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    browser::Door,
    connectors::{self, Found, Row},
    link::Link,
    servers,
};
use meh_link::{
    api::{FoundServer, WorkerCommand},
    client::ClientError,
    shared::{McpServer, Op},
};
use meh_proto::id::{ConnectorId, DeviceId, ProjectId};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct State {
    found: BTreeMap<DeviceId, Vec<FoundServer>>,
    trying: BTreeMap<ConnectorId, Task<()>>,
    signing_in: Option<(ConnectorId, Task<()>)>,
    open: Option<ConnectorId>,
}

impl State {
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
            let asked = link.ask_worker::<Vec<FoundServer>>(worker, WorkerCommand::FindServers);
            self.ask_either(asked, window, cx, move |shell, found, _, _| {
                let found = found.unwrap_or_default();
                shell.fields.connectors.found.insert(worker, found);
            });
        }
    }

    pub fn render_connectors(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let rows = connectors::rows(index);
        let found = connectors::to_import(index, &self.fields.connectors.found);
        let mut content = vec![
            heading("Connectors").into_any_element(),
            text(
                "Tools for every agent: an MCP server you add once, and turn on in the projects that need it. Your gateway keeps its key or sign-in, and agents never see it.",
                cx,
            )
            .into_any_element(),
        ];
        for (at, connector) in rows.into_iter().enumerate() {
            content.push(self.render_connector(at, connector, cx));
        }
        content.push(self.render_built_in(cx));
        content.push(
            add("add-connector", "Add a connector", cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_connector(window, cx)))
                .into_any_element(),
        );
        if !found.is_empty() {
            content.push(section("Found on your devices", cx));
            content.push(
                text(
                    "Set up for the agents themselves. In meh, Claude and Codex only get what's here. Import one and every agent can use it.",
                    cx,
                )
                .mt(px(-8.))
                .into_any_element(),
            );
            for (at, found) in found.into_iter().enumerate() {
                content.push(self.render_found(at, found, cx));
            }
        }
        content
    }

    fn render_connector(&self, at: usize, connector: Row, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let id = connector.id;
        let is_trying = self.fields.connectors.trying.contains_key(&id);
        let is_signing_in = self.fields.connectors.is_signing_in(id);
        let is_open = self.fields.connectors.open == Some(id);
        let sign_in = |name: &'static str, cx: &mut Context<Self>| {
            ui::button(("connector-sign-in", at), name, Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.sign_in_to_connector(id, window, cx)),
            )
        };
        let action = if is_signing_in {
            let stop = ui::button(("stop-sign-in", at), "Cancel", Weight::Plain, cx).on_click(
                cx.listener(|shell, _, _, cx| {
                    shell.fields.connectors.signing_in = None;
                    cx.notify();
                }),
            );
            Some(stop)
        } else {
            connector.wants_sign_in.then(|| sign_in("Sign in", cx))
        };
        let state = if is_signing_in {
            Some("Waiting for your browser".to_owned())
        } else if is_trying {
            Some("Trying it".to_owned())
        } else {
            connector.calls
        };
        let problems = connector.problems.into_iter().map(|problem| {
            div()
                .flex()
                .gap(px(6.))
                .text_size(px(13.))
                .child(
                    ui::icon("x")
                        .size(px(13.))
                        .mt(px(2.))
                        .text_color(look.failed),
                )
                .child(div().flex_1().min_w_0().child(sentence(&problem)))
        });
        row(cx)
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(named(connector.name, connector.kind, cx))
                    .child(ui::quiet(connector.about, cx))
                    .children(connector.cost.map(|cost| {
                        let words = if is_open { "Hide them" } else { "Show them" };
                        let open = ui::link(("tools", at), words, cx).on_click(cx.listener(
                            move |shell, _, _, cx| {
                                let open = &mut shell.fields.connectors.open;
                                *open = (!is_open).then_some(id);
                                cx.notify();
                            },
                        ));
                        ui::quiet(format!("{cost}."), cx)
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(open)
                    }))
                    .when(is_open, |about| {
                        about.child(mono(connector.tools.join(", ")).text_color(look.quiet))
                    })
                    .children(problems.filter(|_| !is_trying)),
            )
            .children(state.map(|state| {
                div()
                    .flex_none()
                    .pt(px(4.))
                    .text_size(px(13.))
                    .text_color(look.quiet)
                    .child(state)
            }))
            .children(action)
            .child(
                ui::more(("connector", at), &self.spots, &self.holes, cx)
                    .bg(look.raise)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let at = shell.spots.menu(("connector", at));
                        shell.show_connector_menu(id, at, window, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_built_in(&self, cx: &mut Context<Self>) -> AnyElement {
        row(cx)
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(named("meh".into(), "built in", cx))
                    .child(ui::quiet(
                        "Threads, waiting, questions and pull requests. Always on, and each thread sees only its own.",
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn render_found(&self, at: usize, found: Found, cx: &mut Context<Self>) -> AnyElement {
        let import = found.import.clone();
        row(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(found.is.name.clone()),
                    )
                    .child(ui::quiet(sentence(&found.about), cx)),
            )
            .child(
                ui::button(("import", at), import, Weight::Plain, cx).on_click(cx.listener(
                    move |shell, _, window, cx| shell.import_connector(&found, window, cx),
                )),
            )
            .into_any_element()
    }

    pub fn render_project_connectors(
        &self,
        project: ProjectId,
        content: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let mut all: Vec<_> = state
            .connectors
            .iter()
            .map(|(id, it)| (*id, it.name.clone()))
            .collect();
        if all.is_empty() {
            return;
        }
        all.sort_by_key(|(_, name)| name.to_lowercase());
        let its = state.projects.get(&project);
        let on = its.map(|its| its.connectors.clone()).unwrap_or_default();
        content.push(section("Connectors", cx));
        for (at, (id, name)) in all.into_iter().enumerate() {
            let is_on = on.contains(&id);
            let switch = ui::switch(("use-connector", at), name.clone(), is_on, cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    let on = !is_on;
                    let connector = id;
                    let id = project;
                    shell.change(Op::ProjectConnector { id, connector, on }, cx);
                }),
            );
            content.push(setting(name, "", switch, cx));
        }
    }

    fn add_connector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_for(
            "What does it run? A command, or an address.",
            "",
            "Add connector",
            |shell, typed, window, cx| match servers::read(&typed) {
                Some((name, server)) => {
                    shell.set_up_connector(name, server, None, None, window, cx)
                }
                None => shell.toast("That isn't a command or an address.", None, cx),
            },
            window,
            cx,
        );
    }

    fn import_connector(&mut self, found: &Found, window: &mut Window, cx: &mut Context<Self>) {
        let (is, from) = (&found.is, (found.worker, found.is.id.clone()));
        self.set_up_connector(
            is.name.clone(),
            is.server.clone(),
            is.project,
            Some(from),
            window,
            cx,
        );
    }

    fn set_up_connector(
        &mut self,
        name: String,
        server: McpServer,
        project: Option<ProjectId>,
        from: Option<(DeviceId, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let index = &self.hub.read(cx).index;
        let name = connectors::free_name(index, &name);
        let id = ConnectorId::made_at(meh_client::now_ms());
        let mut projects = index.state.projects.keys().copied();
        let only = projects.next().filter(|_| projects.next().is_none());
        let on = project.or(only).map(|id_of_project| Op::ProjectConnector {
            id: id_of_project,
            connector: id,
            on: true,
        });
        let ops = std::iter::once(Op::Connector { id, name, server });
        let changed = link.change(ops.chain(on).collect());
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
            let trouble = match prepared {
                Ok(()) => {
                    let _ = link.try_connector(id).await;
                    None
                }
                Err(error) => Some(error.to_string()),
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.connectors.trying.remove(&id);
                if let Some(trouble) = trouble {
                    shell.toast(sentence(&trouble), None, cx);
                }
                cx.notify();
            });
        });
        self.fields.connectors.trying.insert(id, work);
        cx.notify();
    }

    fn sign_in_to_connector(
        &mut self,
        id: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id).cloned() else {
            return;
        };
        let work = cx.spawn_in(window, async move |shell, cx| {
            let opened = open_the_browser(&link, id).await;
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
                        shell.toast(format!("Signed in to {}", connector.name), None, cx);
                        shell.try_connector_after(id, std::future::ready(Ok(())), window, cx);
                    }
                    Err(error) => shell.toast(sentence(&error), None, cx),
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
        let mut projects: Vec<_> = index.state.projects.iter().collect();
        projects.sort_by_key(|(_, project)| project.name.to_lowercase());
        for (&project, its) in projects {
            let is_on = its.connectors.contains(&id);
            let line = Line::new(format!("On in {}", its.name), move |shell, _, cx| {
                let op = Op::ProjectConnector {
                    id: project,
                    connector: id,
                    on: !is_on,
                };
                shell.change(op, cx);
            });
            lines.push(Line { on: is_on, ..line });
        }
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
            ..Line::new("Remove", move |shell, window, cx| {
                shell.confirm(
                    format!("Remove {name}?"),
                    "Agents lose its tools in every project. Your gateway forgets its key or ends its sign-in.",
                    "Remove",
                    then(move |shell, _, cx| shell.change(Op::ConnectorGone { id }, cx)),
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
            McpServer::Command { .. } => {
                ("Which environment variable? Such as LINEAR_API_KEY.", "")
            }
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
        self.ask_for(
            format!("What's {name}? Your gateway keeps it, for every device that needs it."),
            "",
            "Save it",
            move |shell, value, window, cx| {
                let Some(link) = shell.link(cx) else { return };
                let set = link.set_connector_secret(id, name.clone(), value);
                shell.try_connector_after(id, set, window, cx);
            },
            window,
            cx,
        );
        if let Some(Over::Dialog(dialog)) = &self.over
            && let Some(field) = &dialog.field
        {
            field.update(cx, |field, cx| field.set_masked(true, window, cx));
        }
    }
}

fn named(name: String, kind: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(ui::tag(kind, false, cx))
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
