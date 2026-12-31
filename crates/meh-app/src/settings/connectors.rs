mod adding;
mod auth;
mod catalog;
mod click_guard;
mod devices;
mod discovered;
pub mod row_layout;
mod rows;
pub mod tools;

use crate::{
    icon_tiles::{self, emblem},
    overlays::{Answer, Line, then},
    setup::Setup,
    shell::Shell,
    theme::{button_ground, look},
    ui::{
        self, Weight, field, mono,
        rows::{Head, group},
    },
};
pub use adding::{SEARCH as ADDING, TITLE as ADD_CONNECTOR};
use click_guard::Still;
pub use discovered::SEARCH as FOUND;
use gpui_kit::*;
use meh_client::{
    actions::{Ended, NotDone, SignedIn, SignsIn},
    connectors::{self, Act, JustAdded, Offer, Row as Connector, Shown},
    query::Fresh,
    servers,
    sidebar::Page,
    sign_ins,
};
use meh_link::{
    api::{
        Hidden,
        connectors::{
            AddConnector, AddFrom, Added, Needs, Next, RemoveConnector, SetConnectorKey,
            TryConnector,
        },
        settings::{Change, Named},
        sign_ins::SignInTo,
        tools::ConnectorTools,
    },
    shared::{Connector as Known, LegacyScope, McpServer, ProjectScope, ToolOwner},
};
use meh_proto::id::{ConnectorId, ProjectId};
use rows::Pointed;
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    unsure: Option<(AddFrom, ProjectScope, ConnectorId)>,
    just_added: Vec<JustAdded>,
    pointed: Option<Pointed>,
    still: Still,
    pub adds_to: ProjectScope,
    added_to_before: Option<ProjectScope>,
    tools: tools::Seen,
    shows_scopes: bool,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            tools: self.tools.start_over(),
            shows_scopes: false,
            just_added: vec![],
            pointed: None,
            still: Still::default(),
            ..self
        }
    }

    pub fn follow_tools(&mut self, its: Option<Arc<ConnectorTools>>) {
        self.tools.follow(its);
    }

    pub fn adds_only_for(&mut self, project: ProjectId) {
        let before = std::mem::replace(&mut self.adds_to, LegacyScope::Project(project).into());
        self.added_to_before.get_or_insert(before);
    }

    pub fn adds_as_before(&mut self) {
        if let Some(before) = self.added_to_before.take() {
            self.adds_to = before;
        }
    }

    fn id_for(&mut self, from: &AddFrom, used_in: &ProjectScope) -> ConnectorId {
        let asked = self.unsure.take();
        let asked = asked.filter(|(asked, whose, _)| (asked, whose) == (from, used_in));
        asked.map_or_else(|| ConnectorId::made_at(meh_client::now_ms()), |(.., id)| id)
    }
}

const OPENING: &str = "Opening your browser";
const WAITING: &str = "Waiting for your browser";

impl Shell {
    fn problems_of(&self, it: &Connector, cx: &App) -> Vec<String> {
        match self.is_tried(it, cx) || it.wants_sign_in.is_some() {
            true => vec![],
            false => it.problems.clone(),
        }
    }

    fn is_tried(&self, it: &Connector, cx: &App) -> bool {
        let is_its = |its: &TryConnector| its.connector == it.id;
        it.is_being_tried || self.is_doing(is_its, cx) || self.is_being_added(it.id, cx)
    }

    pub fn how_far_it_is(&self, id: ToolOwner, cx: &App) -> Option<&'static str> {
        let mut added = self.fields.connectors.just_added.iter();
        let signs_in = added.any(|it| {
            let needs = it.offer.as_ref().map(|offer| &offer.needs);
            ToolOwner::from(it.id) == id && needs == Some(&Needs::SignIn)
        });
        if signs_in && self.is_being_added(id, cx) {
            return Some(OPENING);
        }
        let page = |its: &SignsIn| its.connector == id;
        let has_a_page = self.hub.read(cx).board.page_of(page).is_some();
        let far = if has_a_page { WAITING } else { OPENING };
        self.is_signing_in(id, cx).then_some(far)
    }

    pub fn is_signing_in(&self, id: ToolOwner, cx: &App) -> bool {
        self.is_doing(|its: &SignsIn| its.connector == id, cx)
    }

    fn is_busy_with(&self, id: ToolOwner, cx: &App) -> bool {
        self.is_signing_in(id, cx)
            || self.is_being_added(id, cx)
            || self.is_doing(|its: &TryConnector| its.connector == id, cx)
    }

    fn is_being_added(&self, id: ToolOwner, cx: &App) -> bool {
        self.is_doing(
            |its: &AddConnector| ToolOwner::from(its.connector) == id,
            cx,
        )
    }

    pub(super) fn shown_connectors(&self, cx: &App) -> Shown {
        let index = &self.hub.read(cx).index;
        let mut just_added = self.fields.connectors.just_added.clone();
        just_added.retain(|it| {
            index.state.connectors.contains_key(&it.id) || self.is_busy_with(it.id.into(), cx)
        });
        let offers = self.offers();
        let offers = offers.here().map_or(&[][..], |its| &its.offers);
        connectors::shown(index, offers, &self.fields.connectors.adds_to, &just_added)
    }

    fn why_no_offers(&self, cx: &App) -> Option<AnyElement> {
        let offers = self.offers();
        let why = match (offers.here(), offers.is()) {
            (Some(_), _) => return None,
            (None, Fresh::Failed(why)) => why,
            (None, _) => return Some(ui::busy("Loading", cx).into_any_element()),
        };
        let why = ui::quiet(why, cx);
        Some(why.into_any_element())
    }

    pub fn render_connectors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut shown = self.shown_connectors(cx);
        let has_none = shown.yours.is_empty();
        let offered = shown.offers.len() + shown.found.len();
        let count = shown.yours.len() + offered;
        let search = self.search_page(Page::Connectors, count, window, cx);
        let cover = self.cover(&shown, window, cx);
        shown.yours.retain(|it| {
            let is_pointed_at = self.focus_of(it.id).is_some();
            let about = [
                Some(&*it.address),
                Some(it.leads_to.as_str()),
                it.only_for.as_deref(),
            ];
            is_pointed_at || search.finds(&it.name, &about)
        });
        shown.offers.retain(|it| discovered::is_match(&search, it));
        shown.found.retain(|it| discovered::is_match(&search, it));
        let rows = shown.yours.into_iter();
        let rows = rows.map(|it| self.render_connector_line(it, window, cx));
        let rows: Vec<_> = rows.collect();

        let can_admin = self.hub.read(cx).may(meh_link::api::Scope::Admin);
        let mut head = Head::new("Connectors");
        if can_admin {
            head = head.action(self.add_your_own(cx));
        }
        if has_none {
            let words = "Give your agents more tools. Add a connector once, and they have it on every device.";
            head = head.about(ui::quiet(words, cx));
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
            let why = self.why_no_offers(cx);
            content.push(why.unwrap_or_else(|| ui::nothing_found(cx)));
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
        let icon = self.hub.read(cx).icon(it.site.as_ref());
        let icon = emblem(icon, icon_tiles::ON_ITS_OWN, cx);
        let about = mono(it.address.clone()).text_color(look(cx).quiet);
        let way_in = self.way_in_rows(&it, cx);
        let how_it_goes = self.how_it_goes(&it, cx);
        let brings = self.what_it_brings(&it, cx);
        let used_in = self.used_in_row(id.into(), cx).map(|row| group([row]));
        let head = Head::new(it.name)
            .lead(icon)
            .below(self.at, &cx.weak_entity(), cx)
            .about(about)
            .action(more)
            .render();
        let mut content = vec![head];
        content.push(group(way_in));
        content.extend(how_it_goes);
        content.extend(used_in);
        content.extend(brings);
        content
    }

    pub(in crate::settings) fn check_again(&mut self, id: ToolOwner, cx: &mut Context<Self>) {
        self.asks_for_connector_again();
        if !self.is_busy_with(id, cx) {
            self.does(TryConnector { connector: id }, cx);
        }
    }

    fn add_your_own(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::button("add-connector", "Add your own", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_connector(window, cx)))
    }

    fn add_connector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut setup = Setup::connector(window, cx);
        setup.used_in = self.fields.connectors.adds_to.clone();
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
        let Some(setup) = &mut self.setup else { return };
        if typed.is_empty() || setup.waiting {
            return;
        }
        (setup.waiting, setup.trouble) = (true, None);
        let (of, used_in) = (setup.id, setup.used_in.clone());
        let from = AddFrom::Typed {
            words: typed.to_owned(),
        };
        let id = self.fields.connectors.id_for(&from, &used_in);
        let adds = AddConnector {
            connector: id,
            from: from.clone(),
            used_in: used_in.clone(),
            key: None,
            agreed: false,
        };
        self.does_then(adds, window, cx, move |shell, added, window, cx| {
            shell.typed_is_added(of, id, (from, used_in), added, window, cx)
        });
    }

    fn typed_is_added(
        &mut self,
        setup: u64,
        id: ConnectorId,
        (from, used_in): (AddFrom, ProjectScope),
        added: Option<Ended<Added>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), NotDone> {
        let is_open = self.setup.as_ref().is_some_and(|its| its.id == setup);
        match added {
            None if is_open => self.setup_waits_no_more(),
            None => {}
            Some(Ok(added)) => {
                if is_open {
                    self.close_setup(window, cx);
                }
                self.fields.connectors.just_added.push(JustAdded {
                    id,
                    offer: None,
                    used_in,
                });
                self.goes_on(id, &added.next, window, cx);
                self.stand_at(id.into(), window, cx);
            }
            Some(Err(why)) => {
                if why.may_have_arrived {
                    self.fields.connectors.unsure = Some((from, used_in, id));
                }
                let Some(setup) = self.setup.as_mut().filter(|_| is_open) else {
                    return Err(why);
                };
                (setup.waiting, setup.trouble) = (false, Some(why.words()));
            }
        }
        Ok(())
    }

    fn set_up_connector(
        &mut self,
        offer: &Offer,
        place: Option<String>,
        used_in: ProjectScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = AddFrom::Offer {
            offer: offer.is.id.clone(),
            place,
        };
        let id = self.fields.connectors.id_for(&from, &used_in);
        let goes_to = offer.is.is_for.clone().map(ProjectScope::from);
        let goes_to = goes_to.unwrap_or_else(|| used_in.clone());
        let its = &mut self.fields.connectors;
        its.just_added.push(JustAdded {
            id,
            offer: Some(offer.is.clone()),
            used_in: goes_to,
        });
        let adds = AddConnector {
            connector: id,
            from: from.clone(),
            used_in: used_in.clone(),
            key: None,
            agreed: offer.is.ask_first.is_some(),
        };
        self.does_then(adds, window, cx, move |shell, added, window, cx| {
            let its = &mut shell.fields.connectors;
            if !matches!(added, Some(Ok(_))) {
                its.just_added.retain(|it| it.id != id);
            }
            let Some(added) = added else {
                return Ok(());
            };
            let added = added.inspect_err(|why| {
                if why.may_have_arrived {
                    its.unsure = Some((from, used_in, id));
                }
            })?;
            shell.goes_on(id, &added.next, window, cx);
            Ok(())
        });
        self.stand_at(id.into(), window, cx);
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

    pub fn sign_in_to_connector(
        &mut self,
        id: ToolOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_there = connectors::row_of(&self.hub.read(cx).index, id).is_some();
        if !is_there {
            return;
        }
        self.stops(|its: &TryConnector| its.connector == id, cx);
        if self.is_busy_with(id, cx) {
            return;
        }
        self.sign_in(id, window, cx);
    }

    fn sign_in(&mut self, id: ToolOwner, window: &mut Window, cx: &mut Context<Self>) {
        let it = connectors::row_of(&self.hub.read(cx).index, id);
        let mut added = self.fields.connectors.just_added.iter();
        let offer = added
            .find(|it| ToolOwner::from(it.id) == id)
            .and_then(|it| it.offer.as_ref());
        let name = it.map(|it| it.name);
        let name = name.or_else(|| Some(offer?.name.clone()));
        let was_wanted = {
            let to = SignInTo::Connector { connector: id };
            sign_ins::wanted(&self.hub.read(cx).index).any(|its| its == to)
        };
        let signs_in = SignsIn {
            connector: id,
            name: name.clone(),
        };
        self.does_then(signs_in, window, cx, move |shell, signed_in, _, cx| {
            let Some(signed_in) = signed_in else {
                return Ok(());
            };
            if *signed_in? == SignedIn::Yes
                && let Some(name) = name.filter(|_| was_wanted)
            {
                shell.done_unseen(format!("Signed in to {name}"), cx);
            }
            Ok(())
        });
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
        let Some(Known { name, .. }) = index.state.connectors.get(&id) else {
            return;
        };
        self.confirm_removal(
            format!("Remove {name}?"),
            "Agents lose its tools, and your gateway forgets its key or sign-in.",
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
            move |_, value, _, _| {
                Answer::does(SetConnectorKey {
                    connector: id,
                    name: name.clone(),
                    value: Hidden(value),
                })
            },
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn adding_one_again_after_nobody_answered_asks_for_the_same_one() {
        let offer = |offer: &str| AddFrom::Offer {
            offer: offer.into(),
            place: None,
        };
        let mut state = State::default();
        let (linear, sentry) = (offer("known-linear"), offer("known-sentry"));
        let [calc, web] =
            [1, 2].map(|at| ProjectScope::from(LegacyScope::Project(ProjectId::made_at(at))));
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
}
