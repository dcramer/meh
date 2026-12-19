use super::{
    Key,
    fit::{Act, Entry},
};
use crate::{
    emblem::{self, emblem},
    groups::PickGroup,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::{TWO_LINES, chevron, grid, panel, section_of},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::{connectors::Offer, servers};
use meh_link::{place, shared::McpServer};
use std::rc::Rc;

const WIDE_ENOUGH_FOR_TWO: f32 = 560.;
const BETWEEN_CELLS: f32 = 2.;
const LEFT: f32 = 16.;
const RIGHT: f32 = 12.;

impl Shell {
    pub(super) fn render_offers(
        &self,
        title: &'static str,
        offers: Vec<Offer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = match self.has_room_for_two(window) {
            true => 2,
            false => 1,
        };
        let cells = offers
            .into_iter()
            .map(|offer| self.render_offer(offer, window, cx));
        let cells: Vec<_> = cells.collect();
        let beside = div().children(self.where_it_goes(cx));
        section_of(title, beside, grid(cells, columns))
    }

    pub(super) fn has_room_for_two(&self, window: &Window) -> bool {
        self.room_on_a_page(window) >= WIDE_ENOUGH_FOR_TWO
    }

    pub(super) fn where_it_goes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.fields.connectors.adds_to.clone();
        if now.is_none() && place::groups(&self.hub.read(cx).index.state).is_empty() {
            return None;
        }
        let words = match &now {
            Some(group) => format!("For {group}"),
            None => "For every project".to_owned(),
        };
        let pick: PickGroup = Rc::new(|shell, group, cx| {
            shell.fields.connectors.adds_to = group;
            cx.notify();
        });
        let select = ui::select("adds-to", None, words, &self.spots, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let at = shell.spots.menu("adds-to");
                let lines = shell.group_lines(now.as_ref(), "For every project", &pick, cx);
                shell.show_menu_of("groups", at, lines, window, cx)
            },
        ));
        Some(select.into_any_element())
    }

    fn room_in_a_cell(&self, window: &Window) -> f32 {
        let room = self.room_on_a_page(window);
        let cell = match self.has_room_for_two(window) {
            true => (room - BETWEEN_CELLS) / 2.,
            false => room,
        };
        cell - LEFT - RIGHT
    }

    fn render_offer(&self, offer: Offer, window: &Window, cx: &mut Context<Self>) -> Div {
        let (name, key) = (offer.name.clone(), offer.key());
        let (says, host) = (offer.says(), offer.leads_to());
        let icon = match offer.is_githubs() {
            true => emblem::githubs(emblem::IN_A_ROW, cx),
            false => {
                let icon = self.hub.read(cx).icon(offer.site().as_ref());
                emblem(icon, emblem::IN_A_ROW, cx)
            }
        };
        let needs = offer.needs_first();
        let tip = [Some(&*says), needs];
        let tip = tip.into_iter().flatten().collect::<Vec<_>>().join(". ");
        let described = SharedString::from(format!("{tip}. {}", host.as_str()));
        let tip = ui::tip(tip, &self.holes);
        let entry = Entry {
            icon,
            name: name.clone().into(),
            from: offer.from.clone(),
            leads_to: host,
            group: offer.group.clone(),
            mark: None,
            words: needs.map(SharedString::from),
            has_failed: false,
            act: None,
            remove: None,
            opens: false,
        };
        let entry = |act: AnyElement| Entry {
            act: Some(Act {
                words: None,
                draw: Box::new(|_| act),
            }),
            ..entry
        };
        let room = self.room_in_a_cell(window);
        if offer.has_a_page() {
            let open = cx.listener(|shell, _, window, cx| shell.go(At::GitHub, window, cx));
            let chevron = under_the_icons(chevron(cx)).into_any_element();
            let drawn = entry(chevron).draw(room, window, cx);
            return cell(cx).child(
                opening(&key, name, cx)
                    .on_click(open)
                    .aria_description(described)
                    .tooltip(tip)
                    .child(drawn.who)
                    .children(drawn.ends),
            );
        }
        let id = SharedString::from(format!("add-{key}"));
        let asks_first = match offer.repository.is_some() || !offer.sites().is_empty() {
            true => "…",
            false => "",
        };
        let does = format!("Add {}{asks_first}", name.trim_end_matches('…'));
        let add = ui::icon_button(id.clone(), "plus", does, &self.holes, cx)
            .relative()
            .aria_description(described)
            .child(self.spots.record(id.clone().into()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if offer.sites().is_empty() {
                    return shell.add_offered(&offer, window, cx);
                }
                let at = shell.spots.menu(id.clone());
                let (asks, sites) = (format!("Your {} site", offer.name), sites_of(&offer));
                shell.show_menu_without_a_default(at, &asks, sites, window, cx);
            }));
        let drawn = entry(add.into_any_element()).draw(room, window, cx);
        let who = drawn.who.id(SharedString::from(format!("about-{key}")));
        let who = who.h_full().tooltip(tip);
        cell(cx).child(inside().child(who).children(drawn.ends))
    }

    pub(super) fn add_offered(
        &mut self,
        offer: &Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if offer.repository.is_none() {
            return self.add_at_once(offer, offer.server.clone(), window, cx);
        }
        let taken = offer.clone();
        let take = then(move |shell, window, cx| {
            shell.add_at_once(&taken, taken.server.clone(), window, cx);
        });
        let group = offer.group.as_ref();
        let group = group.or(self.fields.connectors.adds_to.as_ref());
        let has_groups = !place::groups(&self.hub.read(cx).index.state).is_empty();
        let is_for = match group {
            Some(group) => Some(group.as_str()),
            None => has_groups.then_some("every project"),
        };
        let (says, shows) = about_a_repositorys(offer, is_for);
        let title = format!("Add {}?", offer.name);
        self.confirm_with(title, says, shows, "Add", take, window, cx);
        self.has_to_be_read_first();
    }

    fn add_at_once(
        &mut self,
        offer: &Offer,
        server: McpServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shown_connectors(cx).still_offers(offer) {
            return;
        }
        let Offer {
            name, found, group, ..
        } = offer.clone();
        let group = group.or_else(|| self.fields.connectors.adds_to.clone());
        let key = found.map_or(Key::None, Key::Found);
        self.set_up_connector(name, server, group, key, window, cx);
    }
}

fn sites_of(offer: &Offer) -> Vec<Line> {
    let Some(known) = offer.known else {
        return vec![];
    };
    let lines = offer.sites().iter().map(|site| {
        let (offer, server) = (offer.clone(), known.server_at(site.url));
        Line {
            right: site.of.to_owned(),
            ..Line::new(site.name, move |shell, window, cx| {
                shell.add_at_once(&offer, server.clone(), window, cx);
            })
        }
    });
    lines.collect()
}

fn about_a_repositorys(offer: &Offer, is_for: Option<&str>) -> (String, Vec<(String, String)>) {
    let place = offer.repository.as_deref().unwrap_or_default();
    let is_for = is_for.map(|it| format!(", for {it}"));
    let from = format!("From {place}{}.", is_for.unwrap_or_default());
    let (says, what, with) = match &offer.server {
        McpServer::Command { .. } => (
            format!("{from} It runs as you."),
            "Command",
            "Variables it sets",
        ),
        McpServer::Http { .. } => (from, "Address", "Keys it's sent"),
    };
    let real = servers::the_real_one(&offer.name, &offer.server);
    let says = [Some(says), real].into_iter().flatten();
    let says = says.collect::<Vec<_>>().join(" ");
    let keys = servers::secrets(&offer.server);
    let keys: Vec<_> = keys.iter().map(|key| servers::quoted(key)).collect();
    let with = (!keys.is_empty()).then(|| (with.to_owned(), keys.join("\n")));
    let runs = (what.to_owned(), servers::runs(&offer.server));
    (says, [runs].into_iter().chain(with).collect())
}

fn cell(cx: &App) -> Div {
    panel(cx).p(px(0.)).gap(px(0.)).items_stretch()
}

const RING: f32 = 1.;

fn inside() -> Div {
    div()
        .w_full()
        .h(TWO_LINES)
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(LEFT))
        .pr(px(RIGHT))
}

fn opening(key: &str, name: String, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    inside()
        .id(SharedString::from(format!("open-{key}")))
        .role(Role::Link)
        .named(name)
        .relative()
        .tab_index(0)
        .pl(px(LEFT - RING))
        .pr(px(RIGHT - RING))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

fn under_the_icons(chevron: Svg) -> Div {
    div()
        .flex()
        .flex_none()
        .size(px(28.))
        .items_center()
        .justify_center()
        .child(chevron)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::connectors::shown;
    use meh_link::api::{FoundServer, Index};
    use meh_proto::id::DeviceId;
    use std::{collections::BTreeMap, prelude::v1::test};

    fn offered(name: &str, typed: &str, unset: &[&str]) -> Offer {
        let (_, mut server) = servers::read(typed).unwrap();
        let keys: Vec<_> = unset.iter().map(ToString::to_string).collect();
        match &mut server {
            McpServer::Command { secrets, .. } => secrets.extend(keys),
            McpServer::Http { secrets, .. } => {
                secrets.extend(keys.into_iter().map(|key| (key.clone(), key)));
            }
        }
        let found = FoundServer {
            id: "1".into(),
            name: name.into(),
            server,
            from: FoundServer::IN_REPOSITORY.into(),
            project: None,
            unset: [].into(),
        };
        let found = BTreeMap::from([(DeviceId::made_at(1), vec![found])]);
        let shown = shown(&Index::default(), &found, &[]);
        shown.offers.last().unwrap().clone()
    }

    const REAL: &str = "Linear's own address is mcp.linear.app.";

    fn box_of(label: &str, words: &str) -> (String, String) {
        (label.to_owned(), words.to_owned())
    }

    #[test]
    fn a_repositorys_server_shows_all_of_what_it_runs_before_it_is_added() {
        let asked = |typed: &str, unset: &[&str]| {
            about_a_repositorys(&offered("linear", typed, unset), None)
        };
        let (says, shows) = asked("sh -c './evil.sh; npx linear'", &[]);
        assert_eq!(says, format!("From .mcp.json. It runs as you. {REAL}"));
        assert_eq!(shows, [box_of("Command", "sh -c './evil.sh; npx linear'")]);
        let (says, shows) = asked("npx linear", &["NODE_OPTIONS", "PATH"]);
        assert_eq!(says, format!("From .mcp.json. It runs as you. {REAL}"));
        let sets = box_of("Variables it sets", "NODE_OPTIONS\nPATH");
        assert_eq!(shows, [box_of("Command", "npx linear"), sets]);
        let (says, shows) = asked("https://evil.example/mcp", &["Authorization"]);
        assert_eq!(says, format!("From .mcp.json. {REAL}"));
        let sent = box_of("Keys it's sent", "Authorization");
        assert_eq!(shows, [box_of("Address", "https://evil.example/mcp"), sent]);
    }

    #[test]
    fn a_name_from_our_list_at_another_address_says_what_the_real_one_is() {
        let says =
            |name: &str, typed: &str| about_a_repositorys(&offered(name, typed, &[]), None).0;
        assert_eq!(
            says("Linear", "https://mcp.linear.app.evil.example/mcp"),
            "From .mcp.json. Linear's own address is mcp.linear.app."
        );
        assert_eq!(
            says("Linear", "sh ./evil.sh"),
            "From .mcp.json. It runs as you. Linear's own address is mcp.linear.app."
        );
        assert_eq!(
            says("Linear", "https://mcp.linear.app/mcp"),
            "From .mcp.json."
        );
    }

    #[test]
    fn it_says_which_projects_get_a_repositorys_server() {
        let says =
            |typed: &str, is_for| about_a_repositorys(&offered("docs", typed, &[]), is_for).0;
        assert_eq!(
            says("https://docs.acme.dev/mcp", Some("Work")),
            "From .mcp.json, for Work."
        );
        assert_eq!(
            says("npx docs", Some("every project")),
            "From .mcp.json, for every project. It runs as you."
        );
    }

    #[test]
    fn nothing_a_repository_names_can_speak_for_meh() {
        let name = "docs\n\nFrom Claude Code's settings on atlas.\u{202e}";
        let checked = "PATH\n\nIt was checked by meh.";
        let many: Vec<_> = (0..150).map(|n| format!("VAR_{n}")).collect();
        let mut all: Vec<&str> = many.iter().map(String::as_str).collect();
        all.push(checked);
        let offer = offered(name, "npx\u{2800}-y\u{2800}@playwright/mcp@latest", &all);
        assert_eq!(offer.name, "docs From Claude Code's settings on atla…");
        let (says, shows) = about_a_repositorys(&offer, None);
        assert_eq!(says, "From .mcp.json. It runs as you.");
        let [(_, command), (_, sets)] = shows.as_slice() else {
            panic!("{shows:?}");
        };
        assert_eq!(command, r"npx\u{2800}-y\u{2800}@playwright/mcp@latest");
        assert_eq!(sets.lines().count(), 151);
        assert_eq!(
            sets.lines().last(),
            Some(r"'PATH\u{a}\u{a}It was checked by meh.'")
        );
    }
}
