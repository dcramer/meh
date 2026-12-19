mod calls;
mod devices;
mod fit;
mod github;
mod lines;
mod offers;
mod page;
mod still;
pub mod tools;
mod way_in;

use crate::{
    emblem::{self, emblem},
    groups::Grouped,
    look::look,
    over::{Answer, Line, Wait, then},
    rows::{Head, group},
    settings::search::Search,
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, mono},
};
use gpui_kit::*;
use lines::{Mine, Pointed};
use meh_client::{
    connectors::{self, Act, GitHub, JustAdded, Offer, Row as Connector, Shown},
    link::Link,
    servers,
    sidebar::Page,
};
use meh_desktop::browser::Door;
use meh_link::{
    api::{
        connectors::{
            AddConnector, AddFrom, Added, ChangeConnector, NewKey, Next, RemoveConnector,
        },
        settings::{Change, Named},
    },
    client::ClientError,
    shared::{Connector as Known, McpServer},
};
use meh_proto::id::ConnectorId;
use std::collections::{BTreeMap, BTreeSet};
use still::Still;

struct Adding {
    _work: Task<()>,
    signs_in: bool,
}

struct SigningIn {
    _work: Task<()>,
    is_in_browser: bool,
}

#[derive(Default)]
pub struct State {
    offers: offers::Seen,
    adding: BTreeMap<ConnectorId, Adding>,
    unsure: Option<(AddFrom, ConnectorId)>,
    trying: BTreeMap<ConnectorId, Task<()>>,
    signing_in: BTreeMap<ConnectorId, SigningIn>,
    refused: BTreeMap<ConnectorId, String>,
    signing_out: BTreeSet<ConnectorId>,
    just_added: Vec<JustAdded>,
    pointed: Option<Pointed>,
    still: Still,
    adds_to: Option<String>,
    page: page::Seen,
    tools: tools::Seen,
    calls: calls::Seen,
    shows_scopes: bool,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            offers: self.offers.start_over(),
            page: self.page.start_over(),
            tools: self.tools.start_over(),
            calls: self.calls.start_over(),
            shows_scopes: false,
            refused: BTreeMap::new(),
            just_added: vec![],
            pointed: None,
            still: Still::default(),
            ..self
        }
    }

    fn problems_of(&self, it: &Connector) -> Vec<String> {
        if self.is_tried(it) || it.wants_sign_in.is_some() {
            return vec![];
        }
        let refused = self.refused.get(&it.id).filter(|_| it.problems.is_empty());
        it.problems.iter().chain(refused).cloned().collect()
    }

    fn is_tried(&self, it: &Connector) -> bool {
        it.is_being_tried || self.trying.contains_key(&it.id) || self.is_adding(it.id)
    }

    fn how_far_it_is(&self, id: ConnectorId) -> Option<&'static str> {
        if self.adding.get(&id).is_some_and(|it| it.signs_in) {
            return Some(OPENING);
        }
        let it = self.signing_in.get(&id)?;
        Some(if it.is_in_browser { WAITING } else { OPENING })
    }

    fn is_signing_in(&self, id: ConnectorId) -> bool {
        self.signing_in.contains_key(&id)
    }

    fn is_busy_with(&self, id: ConnectorId) -> bool {
        self.is_signing_in(id) || self.trying.contains_key(&id) || self.is_adding(id)
    }

    fn is_adding(&self, id: ConnectorId) -> bool {
        self.adding.contains_key(&id)
    }

    fn id_for(&mut self, from: &AddFrom) -> ConnectorId {
        let asked = self.unsure.take().filter(|(asked, _)| asked == from);
        asked.map_or_else(|| ConnectorId::made_at(meh_client::now_ms()), |(_, id)| id)
    }
}

const NOT_SET_UP: &str = "Couldn't set up that connector";
const OPENING: &str = "Opening your browser";
const WAITING: &str = "Waiting for your browser";

impl Shell {
    fn shown_connectors(&self, cx: &App) -> Shown {
        let index = &self.hub.read(cx).index;
        let its = &self.fields.connectors;
        let mut just_added = its.just_added.clone();
        just_added
            .retain(|it| index.state.connectors.contains_key(&it.id) || its.is_busy_with(it.id));
        connectors::shown(index, its.offers.known(), &just_added)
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
            let about = [
                Some(&*it.address),
                Some(it.leads_to.as_str()),
                it.group.as_deref(),
            ];
            is_pointed_at || search.finds(&it.name, &about)
        });
        shown.offers.retain(|it| {
            let (says, host, needs) = (it.says(), &it.is.leads_to, it.needs_first());
            let about = [
                Some(&*says),
                Some(host.as_str()),
                needs.as_deref(),
                it.is.group.as_deref(),
            ];
            search.finds(&it.is.name, &about)
        });
        let github = &shown.github;
        let has_github =
            github.is_yours && search.finds(connectors::GITHUB, &[Some(&inside_github(github))]);
        let github = has_github.then(|| self.github_row(github, window, cx));
        let rows = shown.yours.into_iter();
        let rows = rows.map(|it| self.render_connector_line(it, window, cx));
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
        let more = ui::more("connector", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("connector");
                shell.show_connector_menu(id, at, window, cx)
            }));
        let icon = match it.takes_a_token {
            true => emblem::githubs(emblem::ON_ITS_OWN, cx),
            false => {
                let icon = self.hub.read(cx).icon(it.site.as_ref());
                emblem(icon, emblem::ON_ITS_OWN, cx)
            }
        };
        let about = mono(it.address.clone()).text_color(look(cx).quiet);
        let way_in = self.way_in_rows(&it, cx);
        let on_devices = self.render_on_devices(&it, cx);
        let called = self.recent_calls(&it, cx);
        let brings = self.what_it_brings(&it, cx);
        let group_row = self.group_row(Grouped::Connector(id), cx);
        let head = Head::new(it.name)
            .lead(icon)
            .below(self.at, &cx.weak_entity(), cx)
            .about(about)
            .action(more)
            .render();
        let mut content = vec![head, group(way_in)];
        content.extend(on_devices);
        content.extend(called);
        content.extend(brings);
        content.push(group([group_row]));
        content
    }

    fn check_again(&mut self, id: ConnectorId, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.connectors.page.may_ask_again();
        self.fields.connectors.tools.may_ask_again();
        self.fields.connectors.calls.may_ask_again();
        self.learn_page(cx);
        self.learn_tools(cx);
        self.learn_calls(cx);
        if !self.fields.connectors.is_busy_with(id) {
            self.try_connector_after(id, std::future::ready(Ok(())), window, cx);
        }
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
        let Some(link) = self.link(cx) else { return };
        let Some(setup) = &mut self.setup else { return };
        if typed.is_empty() || setup.waiting {
            return;
        }
        (setup.waiting, setup.trouble) = (true, None);
        let (of, group) = (setup.id, setup.group.clone());
        let from = AddFrom::Typed {
            words: typed.to_owned(),
        };
        let id = self.fields.connectors.id_for(&from);
        let asked = link.add_connector(AddConnector {
            connector: id,
            from: from.clone(),
            group,
            key: None,
            agreed: false,
        });
        cx.spawn_in(window, async move |shell, cx| {
            let added = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.typed_is_added(of, id, from, added, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn typed_is_added(
        &mut self,
        setup: u64,
        id: ConnectorId,
        from: AddFrom,
        added: Result<Added, ClientError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.setup.as_ref().is_some_and(|its| its.id == setup);
        match added {
            Ok(Added { next }) => {
                if is_open {
                    self.close_setup(window, cx);
                }
                self.fields.connectors.just_added.push(JustAdded {
                    id,
                    offer: None,
                    group: None,
                });
                self.goes_on(id, &next, window, cx);
                self.stand_at(Mine::Connector(id), window, cx);
            }
            Err(error) => {
                if matches!(error, ClientError::Lost) {
                    self.fields.connectors.unsure = Some((from, id));
                }
                let why = self.hub.read(cx).why(&error);
                match self.setup.as_mut().filter(|_| is_open) {
                    Some(setup) => {
                        (setup.waiting, setup.trouble) = (false, Some(why));
                    }
                    None => self.failed(NOT_SET_UP, &why, cx),
                }
            }
        }
    }

    fn set_up_connector(
        &mut self,
        offer: &Offer,
        place: Option<String>,
        group: Option<String>,
        key: Option<NewKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let from = AddFrom::Offer {
            offer: offer.is.id.clone(),
            place,
        };
        let id = self.fields.connectors.id_for(&from);
        let signs_in = offer.signs_in() && key.is_none();
        let asked = link.add_connector(AddConnector {
            connector: id,
            from: from.clone(),
            group: group.clone(),
            key,
            agreed: offer.is.ask_first.is_some(),
        });
        let work = cx.spawn_in(window, async move |shell, cx| {
            let added = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let its = &mut shell.fields.connectors;
                its.adding.remove(&id);
                match added {
                    Ok(Added { next }) => shell.goes_on(id, &next, window, cx),
                    Err(error) => {
                        its.just_added.retain(|it| it.id != id);
                        if matches!(error, ClientError::Lost) {
                            its.unsure = Some((from, id));
                        }
                        shell.failed(NOT_SET_UP, &error.to_string(), cx);
                        shell.look_for_offers(cx);
                    }
                }
                cx.notify();
            });
        });
        let its = &mut self.fields.connectors;
        let adding = Adding {
            _work: work,
            signs_in,
        };
        its.adding.insert(id, adding);
        its.just_added.push(JustAdded {
            id,
            offer: Some(offer.is.clone()),
            group: offer.is.group.clone().or(group),
        });
        let is_inside_github = offer.is_githubs() && self.at == At::Settings(Page::Connectors);
        let there = match is_inside_github {
            true => Mine::GitHub,
            false => Mine::Connector(id),
        };
        self.stand_at(there, window, cx);
    }

    fn goes_on(
        &mut self,
        id: ConnectorId,
        next: &Next,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ready = std::future::ready(Ok(()));
        match next {
            Next::SignIn => self.sign_in_after(id, ready, window, cx),
            _ => self.try_connector_after(id, ready, window, cx),
        }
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
                    Ok(_) => {}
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
        if is_busy || !connectors.contains_key(&id) {
            return;
        }
        self.sign_in_after(id, std::future::ready(Ok(())), window, cx);
    }

    fn sign_in_after(
        &mut self,
        id: ConnectorId,
        before: impl Future<Output = Result<(), ClientError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let it = self.hub.read(cx).index.state.connectors.get(&id).cloned();
        let mut added = self.fields.connectors.just_added.iter();
        let offer = added
            .find(|it| it.id == id)
            .and_then(|it| it.offer.as_ref());
        let name = match (&it, offer) {
            (Some(it), _) => it.name.clone(),
            (None, Some(offer)) => offer.name.clone(),
            (None, None) => "that connector".to_owned(),
        };
        let signs_in = it.and_then(|it| signing_in(&it.server));
        let signs_in = signs_in.map(|server| ChangeConnector {
            connector: id,
            server,
        });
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
        let it = connectors::row(index, id, &connector);
        if !devices::are_shown(&it) {
            lines.push(Line::new("Check again", move |shell, window, cx| {
                shell.check_again(id, window, cx)
            }));
        }
        for act in it.in_the_menu {
            lines.extend(match act {
                Act::SignIn => Some(Line::new("Sign in", move |shell, window, cx| {
                    shell.sign_in_to_connector(id, window, cx)
                })),
                Act::SetKey(secret) => Some(Line::new(
                    format!("Set {}…", servers::quoted(&secret)),
                    move |shell, window, cx| {
                        shell.set_connector_secret(id, secret.clone(), window, cx)
                    },
                )),
                Act::AddKey => Some(Line::new("Add a key…", move |shell, window, cx| {
                    shell.add_connector_key(id, window, cx)
                })),
                _ => None,
            });
        }
        let name = connector.name.clone();
        lines.push(Line::new("Rename", move |shell, window, cx| {
            shell.ask_for(
                "Rename this connector",
                &name,
                "Rename",
                move |shell, name, _, cx| {
                    let of = Named::Connector(id);
                    shell.change(Change::Name { of, name }, cx);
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
                        shell.change(RemoveConnector { connector: id }, cx);
                        shell.leave_removed(Page::Connectors, window, cx);
                    }),
                    window,
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
    }

    fn add_connector_key(&mut self, id: ConnectorId, window: &mut Window, cx: &mut Context<Self>) {
        let connectors = &self.hub.read(cx).index.state.connectors;
        let Some(Known { name, server, .. }) = connectors.get(&id).cloned() else {
            return;
        };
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
                let connector = id;
                shell.change(ChangeConnector { connector, server }, cx);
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
    let all = [github.about, connectors::GITHUBS_SITE]
        .into_iter()
        .chain(tools);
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
    signs_in: Option<ChangeConnector>,
) -> Result<(), String> {
    let back = link.run(async { Ok(door.wait().await) }).await;
    let back = back.map_err(said)?.map_err(lost)?;
    if let Some(change) = signs_in {
        #[expect(
            clippy::disallowed_methods,
            reason = "the sign-in after it needs it done"
        )]
        link.set_now(change).await.map_err(said)?;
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
    use meh_link::api::{
        Index,
        connectors::{Agree, Offer as Offered},
    };
    use std::prelude::v1::test;

    #[test]
    fn a_search_finds_what_is_inside_github() {
        let offer = Offered {
            name: "acme-code".into(),
            known_as: Some(connectors::GITHUB.into()),
            ask_first: Some(Agree {
                runs: "https://api.githubcopilot.com/mcp/".into(),
                ..Agree::default()
            }),
            ..Offered::default()
        };
        let added = JustAdded {
            id: ConnectorId::made_at(1),
            offer: Some(offer),
            group: None,
        };
        let shown = connectors::shown(&Index::default(), &[], &[added]);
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

    #[test]
    fn adding_one_again_after_nobody_answered_asks_for_the_same_one() {
        let offer = |offer: &str| AddFrom::Offer {
            offer: offer.into(),
            place: None,
        };
        let mut state = State::default();
        let id = state.id_for(&offer("known-linear"));
        state.unsure = Some((offer("known-linear"), id));
        assert_eq!(state.id_for(&offer("known-linear")), id);
        assert_ne!(state.id_for(&offer("known-linear")), id, "it was answered");
        state.unsure = Some((offer("known-linear"), id));
        assert_ne!(state.id_for(&offer("known-sentry")), id);
    }

    #[test]
    fn it_waits_for_the_browser_only_once_that_is_open() {
        let (mut state, id) = (State::default(), ConnectorId::made_at(1));
        assert_eq!(state.how_far_it_is(id), None);
        state.signing_in.insert(id, started());
        assert_eq!(state.how_far_it_is(id), Some(OPENING));
        state.signing_in.get_mut(&id).unwrap().is_in_browser = true;
        assert_eq!(state.how_far_it_is(id), Some(WAITING));

        let other = ConnectorId::made_at(2);
        for signs_in in [true, false] {
            let _work = Task::ready(());
            state.adding.insert(other, Adding { _work, signs_in });
            assert_eq!(state.how_far_it_is(other), signs_in.then_some(OPENING));
        }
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
