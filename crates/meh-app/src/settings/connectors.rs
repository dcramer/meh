mod adding;
mod calls;
mod devices;
mod fit;
mod found;
mod github;
mod lines;
mod offers;
mod page;
mod still;
pub mod tools;
mod way_in;

use crate::{
    emblem::{self, emblem},
    look::{button_ground, look},
    over::{Answer, Line, Wait, then},
    rows::{Head, group},
    settings::search::Search,
    setup::Setup,
    shell::{At, Shell},
    ui::{self, Weight, field, mono},
};
pub use adding::SEARCH as ADDING;
pub use found::SEARCH as FOUND;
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
        Hidden,
        connectors::{
            AddConnector, AddFrom, Added, FinishSignIn, NewKey, Next, RemoveConnector,
            SetConnectorKey, StartSignIn, TryConnector,
        },
        settings::{Change, Named},
    },
    client::ClientError,
    shared::{Connector as Known, For, McpServer, Whose},
};
use meh_proto::id::{ConnectorId, ProjectId};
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
    unsure: Option<(AddFrom, For, ConnectorId)>,
    trying: BTreeMap<Whose, Task<()>>,
    signing_in: BTreeMap<Whose, SigningIn>,
    signing_out: BTreeSet<Whose>,
    just_added: Vec<JustAdded>,
    pointed: Option<Pointed>,
    still: Still,
    adds_to: For,
    added_to_before: Option<For>,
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
            just_added: vec![],
            pointed: None,
            still: Still::default(),
            ..self
        }
    }

    pub fn adds_only_for(&mut self, project: ProjectId) {
        let before = std::mem::replace(&mut self.adds_to, For::Project(project));
        self.added_to_before.get_or_insert(before);
    }

    pub fn adds_as_before(&mut self) {
        if let Some(before) = self.added_to_before.take() {
            self.adds_to = before;
        }
    }

    fn problems_of(&self, it: &Connector) -> Vec<String> {
        match self.is_tried(it) || it.wants_sign_in.is_some() {
            true => vec![],
            false => it.problems.clone(),
        }
    }

    fn is_tried(&self, it: &Connector) -> bool {
        it.is_being_tried || self.trying.contains_key(&it.id) || self.is_adding(it.id)
    }

    fn how_far_it_is(&self, id: Whose) -> Option<&'static str> {
        let adding = id.connector().and_then(|id| self.adding.get(&id));
        if adding.is_some_and(|it| it.signs_in) {
            return Some(OPENING);
        }
        let it = self.signing_in.get(&id)?;
        Some(if it.is_in_browser { WAITING } else { OPENING })
    }

    fn is_signing_in(&self, id: Whose) -> bool {
        self.signing_in.contains_key(&id)
    }

    fn is_busy_with(&self, id: Whose) -> bool {
        self.is_signing_in(id) || self.trying.contains_key(&id) || self.is_adding(id)
    }

    fn is_adding(&self, id: Whose) -> bool {
        id.connector()
            .is_some_and(|id| self.adding.contains_key(&id))
    }

    fn id_for(&mut self, from: &AddFrom, is_for: &For) -> ConnectorId {
        let asked = self.unsure.take();
        let asked = asked.filter(|(asked, whose, _)| (asked, whose) == (from, is_for));
        asked.map_or_else(|| ConnectorId::made_at(meh_client::now_ms()), |(.., id)| id)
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
        just_added.retain(|it| {
            index.state.connectors.contains_key(&it.id) || its.is_busy_with(it.id.into())
        });
        let offers = its.offers.known(&its.adds_to);
        connectors::shown(index, offers, &its.adds_to, &just_added)
    }

    pub fn render_connectors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut shown = self.shown_connectors(cx);
        let has_none = shown.yours.is_empty() && shown.github.tools.is_empty();
        let offered = shown.offers.len() + shown.found.len();
        let count = shown.yours.len() + offered + usize::from(shown.github.is_yours);
        let search = self.search_page(Page::Connectors, count, window, cx);
        let cover = self.cover(&shown, window, cx);
        shown.yours.retain(|it| {
            let is_pointed_at = self.focus_of(Mine::Connector(it.id)).is_some();
            let about = [
                Some(&*it.address),
                Some(it.leads_to.as_str()),
                it.only_for.as_deref(),
            ];
            is_pointed_at || search.finds(&it.name, &about)
        });
        shown.offers.retain(|it| found::is_match(&search, it));
        shown.found.retain(|it| found::is_match(&search, it));
        let github = &shown.github;
        let has_github =
            github.is_yours && search.finds(connectors::GITHUB, &[Some(&inside_github(github))]);
        let github = has_github.then(|| self.github_row(github, window, cx));
        let rows = shown.yours.into_iter();
        let rows = rows.map(|it| self.render_connector_line(it, window, cx));
        let rows: Vec<_> = github.into_iter().chain(rows).collect();

        let mut head = Head::new("Connectors").action(self.add_your_own(cx));
        if has_none {
            let words = "Give your agents more tools. Add a connector once, and they have it on every device.";
            head = head.about(ui::quiet(words, cx).text_size(ui::CONTROL));
        }
        let is_empty = rows.is_empty() && shown.offers.is_empty() && shown.found.is_empty();
        let mut content = vec![head.render()];
        let is_searching = search.is_on();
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
        if !shown.found.is_empty() {
            content.push(match is_searching {
                true => self.render_found_matches(shown.found, window, cx),
                false => self.line_to_found(&shown.found, cx),
            });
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
            .bg(button_ground(&look(cx)))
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
        let how_it_goes = self.how_it_goes(&it, cx);
        let called = self.recent_calls(&it, cx);
        let brings = self.what_it_brings(&it, cx);
        let used_by = self.used_by_row(id, cx);
        let head = Head::new(it.name)
            .lead(icon)
            .below(self.at, &cx.weak_entity(), cx)
            .about(about)
            .action(more)
            .render();
        let mut content = vec![head, group(way_in)];
        content.extend(how_it_goes);
        content.extend(called);
        content.extend(brings);
        content.push(group([used_by]));
        content
    }

    pub(in crate::settings) fn check_again(&mut self, id: Whose, cx: &mut Context<Self>) {
        self.fields.connectors.page.may_ask_again();
        self.fields.connectors.tools.may_ask_again();
        self.fields.connectors.calls.may_ask_again();
        self.learn_page(cx);
        self.learn_tools(cx);
        self.learn_calls(cx);
        if !self.fields.connectors.is_busy_with(id) {
            self.try_connector(id, cx);
        }
    }

    fn add_your_own(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::button("add-connector", "Add your own", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_connector(window, cx)))
    }

    fn add_connector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut setup = Setup::connector(window, cx);
        setup.is_for = self.fields.connectors.adds_to.clone();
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
        content.extend(self.who_uses_the_new_one(cx));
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
        let (of, is_for) = (setup.id, setup.is_for.clone());
        let from = AddFrom::Typed {
            words: typed.to_owned(),
        };
        let id = self.fields.connectors.id_for(&from, &is_for);
        let asked = link.ask_again(AddConnector {
            connector: id,
            from: from.clone(),
            is_for: is_for.clone(),
            key: None,
            agreed: false,
        });
        cx.spawn_in(window, async move |shell, cx| {
            let added = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.typed_is_added(of, id, (from, is_for), added, window, cx);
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
        (from, is_for): (AddFrom, For),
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
                    is_for,
                });
                self.goes_on(id, &next, window, cx);
                self.stand_at(Mine::Connector(id.into()), window, cx);
            }
            Err(error) => {
                if matches!(error, ClientError::Lost) {
                    self.fields.connectors.unsure = Some((from, is_for, id));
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
        is_for: For,
        key: Option<NewKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let from = AddFrom::Offer {
            offer: offer.is.id.clone(),
            place,
        };
        let id = self.fields.connectors.id_for(&from, &is_for);
        let signs_in = offer.signs_in() && key.is_none();
        let asked = link.ask_again(AddConnector {
            connector: id,
            from: from.clone(),
            is_for: is_for.clone(),
            key,
            agreed: offer.is.ask_first.is_some(),
        });
        let goes_to = offer.is.is_for.clone().unwrap_or_else(|| is_for.clone());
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
                            its.unsure = Some((from, is_for, id));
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
            is_for: goes_to,
        });
        let is_inside_github = offer.is_githubs() && self.at == At::Settings(Page::Connectors);
        let there = match is_inside_github {
            true => Mine::GitHub,
            false => Mine::Connector(id.into()),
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
        if *next == Next::SignIn {
            self.sign_in(id.into(), window, cx);
        }
    }

    fn try_connector(&mut self, id: Whose, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let work = cx.spawn(async move |shell, cx| {
            let _ = link.ask(TryConnector { connector: id }).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.connectors.trying.remove(&id);
                cx.notify();
            });
        });
        self.fields.connectors.trying.insert(id, work);
        cx.notify();
    }

    fn sign_in_to_connector(&mut self, id: Whose, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = connectors::row_of(&self.hub.read(cx).index, id).is_some();
        if !is_there || self.fields.connectors.is_busy_with(id) {
            return;
        }
        self.sign_in(id, window, cx);
    }

    fn sign_in(&mut self, id: Whose, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let it = connectors::row_of(&self.hub.read(cx).index, id);
        let mut added = self.fields.connectors.just_added.iter();
        let offer = added
            .find(|it| Whose::from(it.id) == id)
            .and_then(|it| it.offer.as_ref());
        let name = match (it, offer) {
            (Some(it), _) => it.name,
            (None, Some(offer)) => offer.name.clone(),
            (None, None) => "that connector".to_owned(),
        };
        let work = cx.spawn_in(window, async move |shell, cx| {
            let work = async {
                let (door, page) = open_the_browser(&link, id).await?;
                let _ = shell.update(cx, |shell, cx| {
                    cx.open_url(&page);
                    if let Some(it) = shell.fields.connectors.signing_in.get_mut(&id) {
                        it.is_in_browser = true;
                    }
                    cx.notify();
                });
                come_back(&link, id, door).await
            };
            let done = work.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.connectors.signing_in.remove(&id);
                if let Err(error) = done {
                    shell.failed(format!("Couldn't sign in to {name}"), &error, cx);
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
        let mut lines = vec![Line::new("Check again", move |shell, _, cx| {
            shell.check_again(id.into(), cx)
        })];
        let it = connectors::row(index, id, &connector);
        for act in it.in_the_menu {
            lines.extend(match act {
                Act::SignIn => Some(Line::new("Sign in", move |shell, window, cx| {
                    shell.sign_in_to_connector(id.into(), window, cx)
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
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm_removing_connector(id, window, cx);
            })
        });
        self.show_menu(at, lines, window, cx);
    }

    pub(in crate::settings) fn confirm_removing_connector(
        &mut self,
        id: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(Known { name, is_for, .. }) = index.state.connectors.get(&id) else {
            return;
        };
        let used_by = connectors::used_by(index, is_for).replace("Every project", "every project");
        let what = format!(
            "Agents lose its tools in {used_by}, and your gateway forgets its key or sign-in."
        );
        self.confirm_removal(
            format!("Remove {name}?"),
            what,
            vec![],
            "Remove connector",
            then(move |shell, window, cx| {
                shell.change(RemoveConnector { connector: id }, cx);
                if shell.at.whose() == Some(id.into()) {
                    shell.leave_removed(Page::Connectors, window, cx);
                }
            }),
            window,
            cx,
        );
    }

    fn add_connector_key(&mut self, id: ConnectorId, window: &mut Window, cx: &mut Context<Self>) {
        let connectors = &self.hub.read(cx).index.state.connectors;
        let Some(Known { server, .. }) = connectors.get(&id) else {
            return;
        };
        let (title, usual) = match server {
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
            move |shell, name, window, cx| shell.set_connector_secret(id, name, window, cx),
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
            move |shell, value, _, cx| shell.saves_key(id, name.clone(), value, cx),
            window,
            cx,
        );
    }

    fn saves_key(&self, id: ConnectorId, name: String, value: String, cx: &App) -> Answer {
        let Some(link) = self.link(cx) else {
            return Answer::Done;
        };
        let to = format!("save {name}");
        let key = SetConnectorKey {
            connector: id,
            name,
            value: Hidden(value),
        };
        Answer::Waits(Wait {
            on: link.ask_again(key),
            to,
            then: then(|_, _, _| {}),
        })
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

async fn open_the_browser(link: &Link, id: Whose) -> Result<(Door, String), String> {
    let door = link.run(async { Ok(Door::open().await) }).await;
    let door = door.map_err(said)?.map_err(lost)?;
    let begun = link.ask(StartSignIn {
        connector: id,
        redirect: door.redirect(),
    });
    Ok((door, begun.await.map_err(said)?.url))
}

async fn come_back(link: &Link, id: Whose, door: Door) -> Result<(), String> {
    let back = link.run(async { Ok(door.wait().await) }).await;
    let back = back.map_err(said)?.map_err(lost)?;
    let finish = FinishSignIn {
        connector: id,
        back: Hidden(back),
    };
    link.ask_again(finish).await.map_err(said)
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
            is_for: For::Every,
        };
        let shown = connectors::shown(&Index::default(), &[], &For::Every, &[added]);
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
        let (linear, sentry) = (offer("known-linear"), offer("known-sentry"));
        let [calc, web] = [1, 2].map(|at| For::Project(ProjectId::made_at(at)));
        let id = state.id_for(&linear, &calc);
        let asked = || Some((linear.clone(), calc.clone(), id));
        state.unsure = asked();
        assert_eq!(state.id_for(&linear, &calc), id);
        assert_ne!(state.id_for(&linear, &calc), id, "it was answered");
        state.unsure = asked();
        assert_ne!(state.id_for(&sentry, &calc), id);
        state.unsure = asked();
        assert_ne!(state.id_for(&linear, &web), id, "it's calc's");
    }

    #[test]
    fn it_waits_for_the_browser_only_once_that_is_open() {
        let (mut state, id) = (State::default(), ConnectorId::made_at(1));
        assert_eq!(state.how_far_it_is(id.into()), None);
        state.signing_in.insert(id.into(), started());
        assert_eq!(state.how_far_it_is(id.into()), Some(OPENING));
        state.signing_in.get_mut(&id.into()).unwrap().is_in_browser = true;
        assert_eq!(state.how_far_it_is(id.into()), Some(WAITING));

        let other = ConnectorId::made_at(2);
        for signs_in in [true, false] {
            let _work = Task::ready(());
            state.adding.insert(other, Adding { _work, signs_in });
            assert_eq!(
                state.how_far_it_is(other.into()),
                signs_in.then_some(OPENING)
            );
        }
    }
}
