mod github;
mod lines;
mod offers;
mod still;

use crate::{
    groups::Grouped,
    look::look,
    over::{Answer, Line, Wait, then},
    rows::{Head, Row, failed, group, needs_you, panel},
    settings::search::Search,
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, mono, sentence},
};
use futures_channel::oneshot;
use gpui_kit::*;
use lines::{Mine, Pointed};
use meh_client::{
    connectors::{self, Found, GitHub, Row as Connector, Shown},
    link::Link,
    servers,
    sidebar::Page,
    words,
};
use meh_desktop::browser::Door;
use meh_link::{
    api::{FoundServer, for_worker},
    client::ClientError,
    popular::{self, Needs, Place},
    shared::{Connector as Added, McpServer, Op},
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::collections::{BTreeMap, BTreeSet};
use still::Still;

enum Key {
    None,
    Found(Found),
    Typed { secret: String, token: String },
}

struct SigningIn {
    _work: Task<()>,
    is_in_browser: bool,
}

#[derive(Default)]
pub struct State {
    found: BTreeMap<DeviceId, Vec<FoundServer>>,
    trying: BTreeMap<ConnectorId, Task<()>>,
    signing_in: BTreeMap<ConnectorId, SigningIn>,
    refused: BTreeMap<ConnectorId, String>,
    just_added: Vec<(ConnectorId, Added)>,
    arrived: BTreeSet<ConnectorId>,
    pointed: Option<Pointed>,
    still: Still,
    adds_to: Option<String>,
    open: bool,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            open: false,
            refused: BTreeMap::new(),
            just_added: vec![],
            arrived: BTreeSet::new(),
            pointed: None,
            still: Still::default(),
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

    fn how_far_it_is(&self, id: ConnectorId) -> Option<&'static str> {
        let it = self.signing_in.get(&id)?;
        Some(if it.is_in_browser { WAITING } else { OPENING })
    }

    pub fn hear_of(&mut self, connectors: &BTreeMap<ConnectorId, Added>) {
        let new = self.just_added.iter().map(|(id, _)| *id);
        self.arrived
            .extend(new.filter(|id| connectors.contains_key(id)));
    }

    fn take_up(
        &mut self,
        server: &McpServer,
        connectors: &BTreeMap<ConnectorId, Added>,
    ) -> Option<ConnectorId> {
        self.hear_of(connectors);
        let given_up = |id: &ConnectorId| !self.arrived.contains(id) && !self.is_busy_with(*id);
        let mut added = self.just_added.iter();
        let found = added.find(|(id, added)| added.server == *server && given_up(id));
        let found = found.map(|(id, _)| *id);
        let mut added = std::mem::take(&mut self.just_added);
        added.retain(|(id, _)| {
            let is_gone = self.arrived.contains(id) && !connectors.contains_key(id);
            Some(*id) != found && (!is_gone || self.is_busy_with(*id))
        });
        self.just_added = added;
        found
    }

    fn is_signing_in(&self, id: ConnectorId) -> bool {
        self.signing_in.contains_key(&id)
    }

    fn on_its_way(&self, it: Place, group: Option<&String>) -> Option<ConnectorId> {
        let server = it.server();
        let is_it = |added: &Added| added.server == server && added.group.as_ref() == group;
        let mut added = self.just_added.iter();
        let found = added.find(|(id, added)| self.is_busy_with(*id) && is_it(added));
        found.map(|(id, _)| *id)
    }

    fn is_busy_with(&self, id: ConnectorId) -> bool {
        self.is_signing_in(id) || self.trying.contains_key(&id)
    }
}

const NOT_SET_UP: &str = "Couldn't set up that connector";
const OPENING: &str = "Opening your browser";
const WAITING: &str = "Waiting for your browser";

impl Shell {
    pub fn look_for_connectors_early(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.connectors.found.is_empty() {
            self.arrive_at_connectors(window, cx);
        }
    }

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

    fn shown_connectors(&self, cx: &App) -> Shown {
        let index = &self.hub.read(cx).index;
        let its = &self.fields.connectors;
        let mut just_added = its.just_added.clone();
        just_added
            .retain(|(id, _)| index.state.connectors.contains_key(id) || its.is_busy_with(*id));
        connectors::shown(index, &its.found, &just_added)
    }

    pub fn render_connectors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut shown = self.shown_connectors(cx);
        let has_none = shown.yours.is_empty() && shown.github.tools.is_empty();
        let count = shown.yours.len() + shown.offers.len() + usize::from(shown.github.is_yours);
        let search = self.search_page(Page::Connectors, count, window, cx);
        let cover = self.cover(&shown, window, cx);
        shown.yours.retain(|it| {
            let is_pointed_at = self.focus_of(Mine::Connector(it.id)).is_some();
            is_pointed_at || search.finds(&it.name, &[Some(&it.address), it.group.as_deref()])
        });
        shown.offers.retain(|it| {
            let known = it.known.map(|known| known.about);
            search.finds(&it.name, &[Some(&it.about), known, it.group.as_deref()])
        });
        let github = &shown.github;
        let has_github =
            github.is_yours && search.finds(popular::GITHUB.name, &[Some(&inside_github(github))]);
        let github = has_github.then(|| self.github_row(github, cx));
        let rows = shown.yours.into_iter();
        let rows = rows.map(|it| self.render_connector_line(it, cx));
        let rows: Vec<_> = github.into_iter().chain(rows).collect();

        let add = ui::button("add-connector", "Add your own", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_connector(window, cx)));
        let mut head = Head::new("Connectors").action(add);
        if has_none {
            let words = "Give your agents more tools. Add a connector once, and they have it on every device.";
            head = head.about(ui::quiet(words, cx).text_size(px(13.)));
        }
        let is_empty = rows.is_empty() && shown.offers.is_empty();
        let mut content = vec![head.render()];
        content.extend(search.field);
        if !rows.is_empty() {
            content.push(group(rows));
        }
        if !shown.offers.is_empty() {
            let title = if has_none {
                "Start with one of these"
            } else {
                "Add more"
            };
            content.push(self.render_offers(title, shown.offers, window, cx));
        }
        if is_empty {
            content.push(Search::nothing(cx));
        }
        content.extend(cover);
        content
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
            let words = self.fields.connectors.how_far_it_is(id).unwrap_or(why);
            let sign_in = (!it.takes_a_token).then(|| self.connector_sign_in(id, cx));
            let row = Row::new(words).lead(needs_you(cx)).show_some(sign_in);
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
        let mut setup = Setup::connector(window, cx);
        setup.group.clone_from(&self.fields.connectors.adds_to);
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
        ("Add your own".into(), content)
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
        let (name, server) = match servers::as_listed(&server) {
            Some((it, server)) => (it.name.to_owned(), server),
            None => (name, server),
        };
        let group = setup.group.take();
        self.close_setup(window, cx);
        self.set_up_connector(name, server, group, Key::None, window, cx);
    }

    pub fn connect_to(
        &mut self,
        it: Place,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .fields
            .connectors
            .on_its_way(it, group.as_ref())
            .is_none()
        {
            self.set_up_connector(it.is.name.into(), it.server(), group, Key::None, window, cx);
        }
    }

    pub fn render_connect_to(
        &self,
        it: Place,
        group: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let its = &self.fields.connectors;
        match its.on_its_way(it, group.as_ref()) {
            Some(id) if its.is_signing_in(id) => self.connector_sign_in(id, cx).into_any_element(),
            Some(_) => ui::busy("Adding", cx).into_any_element(),
            None => {
                let words = match it.is.needs {
                    Needs::SignIn => "Sign in",
                    _ => "Add",
                };
                ui::button("connect", words, Weight::Plain, cx)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.connect_to(it, group.clone(), window, cx);
                    }))
                    .into_any_element()
            }
        }
    }

    fn set_up_connector(
        &mut self,
        name: String,
        server: McpServer,
        group: Option<String>,
        key: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let index = &self.hub.read(cx).index;
        let its = &mut self.fields.connectors;
        let given_up = its.take_up(&server, &index.state.connectors);
        let name = connectors::free_name(index, &its.just_added, &name);
        let id = given_up.unwrap_or_else(|| ConnectorId::made_at(meh_client::now_ms()));
        let signs_in = matches!(server, McpServer::Http { sign_in: true, .. });
        let is_githubs = servers::takes_a_token(&server);
        let mut ops = vec![Op::Connector {
            id,
            name: name.clone(),
            server: server.clone(),
        }];
        if group.is_some() || given_up.is_some() {
            let group = group.clone();
            ops.push(Op::ConnectorGroup { id, group });
        }
        let added = Added {
            name: name.clone(),
            server: server.clone(),
            group,
        };
        self.fields.connectors.just_added.push((id, added));
        #[expect(
            clippy::disallowed_methods,
            reason = "a new thing waits for the gateway"
        )]
        let changed = link.change(ops);
        let (tell, told) = oneshot::channel();
        cx.spawn(async move |shell, cx| {
            let changed = changed.await;
            if changed.is_ok() {
                let _ = shell.update(cx, |shell, _| shell.fields.connectors.arrived.insert(id));
            }
            let _ = tell.send(changed);
        })
        .detach();
        let work = async move {
            told.await.unwrap_or(Err(ClientError::Lost))?;
            match key {
                Key::Found(Found { worker, id: found }) => {
                    link.import_secrets(id, worker, found).await
                }
                Key::Typed { secret, token } => link.set_connector_secret(id, secret, token).await,
                Key::None => Ok(()),
            }
        };
        if signs_in {
            self.sign_in_after(id, name, server, work, window, cx);
        } else {
            self.try_connector_after(id, work, window, cx);
        }
        let is_inside_github = is_githubs && self.at == At::Settings(Page::Connectors);
        let there = match is_inside_github {
            true => Mine::GitHub,
            false => Mine::Connector(id),
        };
        self.stand_at(there, window, cx);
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
                        let its = &mut shell.fields.connectors;
                        its.refused.insert(id, NOT_SET_UP.to_owned());
                        shell.failed(NOT_SET_UP, &error.to_string(), cx);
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
        let connectors = &self.hub.read(cx).index.state.connectors;
        let is_busy = self.fields.connectors.is_busy_with(id);
        let Some(it) = connectors.get(&id).cloned().filter(|_| !is_busy) else {
            return;
        };
        let ready = std::future::ready(Ok(()));
        self.sign_in_after(id, it.name, it.server, ready, window, cx);
    }

    fn sign_in_after(
        &mut self,
        id: ConnectorId,
        name: String,
        server: McpServer,
        before: impl Future<Output = Result<(), ClientError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let work = cx.spawn_in(window, async move |shell, cx| {
            let done = match before.await {
                Err(error) => Err((NOT_SET_UP.to_owned(), said(error))),
                Ok(()) => {
                    let failed = format!("Couldn't sign in to {name}");
                    let work = async {
                        let (door, page) = open_the_browser(&link, id).await?;
                        let _ = shell.update(cx, |shell, cx| {
                            cx.open_url(&page);
                            if let Some(it) = shell.fields.connectors.signing_in.get_mut(&id) {
                                it.is_in_browser = true;
                            }
                            cx.notify();
                        });
                        let signs_in =
                            signing_in(&server).map(|server| Op::Connector { id, name, server });
                        come_back(&link, id, door, signs_in).await
                    };
                    work.await.map_err(|error| (failed, error))
                }
            };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.fields.connectors.signing_in.remove(&id);
                match done {
                    Ok(()) => {
                        shell.try_connector_after(id, std::future::ready(Ok(())), window, cx);
                    }
                    Err((what, error)) => shell.failed(&what, &error, cx),
                }
                cx.notify();
            });
        });
        let started = SigningIn {
            _work: work,
            is_in_browser: false,
        };
        self.fields.connectors.signing_in.insert(id, started);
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
                format!("Set {}…", servers::quoted(&secret)),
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
            format!(
                "What's {}? Your gateway keeps it for every device that needs it.",
                servers::quoted(&name)
            ),
            move |shell, value, _, cx| {
                let Some(link) = shell.link(cx) else {
                    return Answer::Done;
                };
                let connectors = &shell.hub.read(cx).index.state.connectors;
                let value = match connectors.get(&id) {
                    Some(it) => servers::as_sent(&it.server, &name, value),
                    None => value,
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

fn inside_github(github: &GitHub) -> String {
    let tools = github.tools.iter();
    let tools = tools.flat_map(|it| [&*it.name, &*it.address]);
    let all = std::iter::once(github.about).chain(tools);
    all.collect::<Vec<_>>().join(" ")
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
    use meh_link::api::Index;
    use std::prelude::v1::test;

    #[test]
    fn a_search_finds_what_is_inside_github() {
        let added = Added {
            name: "acme-code".into(),
            server: popular::github(),
            group: None,
        };
        let added = [(ConnectorId::made_at(1), added)];
        let shown = connectors::shown(&Index::default(), &BTreeMap::new(), &added);
        let words = inside_github(&shown.github);
        assert!(words.contains("acme-code") && words.contains("api.githubcopilot.com"));
        assert!(words.contains(shown.github.about));
    }

    fn started() -> SigningIn {
        SigningIn {
            _work: Task::ready(()),
            is_in_browser: false,
        }
    }

    fn cloudflare() -> Added {
        Added {
            name: "Cloudflare".into(),
            server: popular::at("mcp.cloudflare.com").unwrap().server(),
            group: None,
        }
    }

    #[test]
    fn adding_one_again_takes_up_what_was_given_up_before_it_arrived() {
        let (id, it) = (ConnectorId::made_at(1), cloudflare());
        let nowhere = BTreeMap::new();
        let mut state = State::default();
        assert_eq!(state.take_up(&it.server, &nowhere), None);
        state.just_added.push((id, it.clone()));
        state.signing_in.insert(id, started());
        assert_eq!(state.take_up(&it.server, &nowhere), None);
        state.signing_in.remove(&id);
        let linear = popular::at("mcp.linear.app").unwrap().server();
        assert_eq!(state.take_up(&linear, &nowhere), None);
        assert_eq!(state.take_up(&it.server, &nowhere), Some(id));
    }

    #[test]
    fn adding_one_again_makes_a_new_one_once_somebody_else_removed_it() {
        let (id, it) = (ConnectorId::made_at(1), cloudflare());
        let (name, server) = (it.name.clone(), it.server.clone());
        let mut index = Index::default();
        index.state.apply(Op::Connector { id, name, server });
        let there = index.state.connectors.clone();
        index.state.apply(Op::ConnectorGone { id });
        let gone = &index.state.connectors;

        let mut heard = State::default();
        heard.just_added.push((id, it.clone()));
        heard.hear_of(&there);
        let mut answered = State::default();
        answered.just_added.push((id, it.clone()));
        answered.arrived.insert(id);
        for mut state in [heard, answered] {
            assert_eq!(state.take_up(&it.server, gone), None);
            let name = connectors::free_name(&index, &state.just_added, &it.name);
            assert_eq!(name, "Cloudflare");
        }

        let mut still_there = State::default();
        still_there.just_added.push((id, it.clone()));
        assert_eq!(still_there.take_up(&it.server, &there), None);
        assert_eq!(still_there.just_added.len(), 1);
    }

    #[test]
    fn it_waits_for_the_browser_only_once_that_is_open() {
        let (mut state, id) = (State::default(), ConnectorId::made_at(1));
        assert_eq!(state.how_far_it_is(id), None);
        state.signing_in.insert(id, started());
        assert_eq!(state.how_far_it_is(id), Some(OPENING));
        state.signing_in.get_mut(&id).unwrap().is_in_browser = true;
        assert_eq!(state.how_far_it_is(id), Some(WAITING));
    }

    #[test]
    fn a_second_click_finds_the_one_on_its_way_until_it_is_given_up() {
        let (notion, id) = (
            popular::at("mcp.notion.com").unwrap(),
            ConnectorId::made_at(1),
        );
        let work = Some("work".to_owned());
        let added = Added {
            name: "Notion".into(),
            server: notion.server(),
            group: work.clone(),
        };
        let mut state = State::default();
        state.just_added.push((id, added));
        assert_eq!(state.on_its_way(notion, work.as_ref()), None);
        state.signing_in.insert(id, started());
        assert_eq!(state.on_its_way(notion, work.as_ref()), Some(id));
        assert_eq!(state.on_its_way(notion, None), None);
        let linear = popular::at("mcp.linear.app").unwrap();
        assert_eq!(state.on_its_way(linear, work.as_ref()), None);
        state.signing_in.clear();
        assert_eq!(state.on_its_way(notion, work.as_ref()), None);
    }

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
