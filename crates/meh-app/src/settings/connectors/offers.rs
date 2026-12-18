use super::Key;
use crate::{
    groups::PickGroup,
    look::look,
    names::Named as _,
    over::then,
    rows::{chevron, grid, panel, section_of},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::{connectors::Offer, servers, words};
use meh_link::{place, shared::McpServer};
use std::rc::Rc;

const WIDE_ENOUGH_FOR_TWO: f32 = 560.;

impl Shell {
    pub(super) fn render_offers(
        &self,
        title: &'static str,
        offers: Vec<Offer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = match self.room_on_a_page(window) >= WIDE_ENOUGH_FOR_TWO {
            true => 2,
            false => 1,
        };
        let cells = offers.into_iter().map(|offer| self.render_offer(offer, cx));
        let cells: Vec<_> = cells.collect();
        let beside = div().children(self.where_it_goes(cx));
        section_of(title, beside, grid(cells, columns))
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

    fn render_offer(&self, offer: Offer, cx: &mut Context<Self>) -> Div {
        let (name, key) = (offer.name.clone(), offer.key());
        let words = cell_words(&name, ui::quiet(offer.about.clone(), cx));
        if offer.has_a_page() {
            let open = cx.listener(|shell, _, window, cx| shell.go(At::GitHub, window, cx));
            return cell(cx).child(
                opening(&key, name, cx)
                    .on_click(open)
                    .child(words)
                    .child(under_the_icons(chevron(cx))),
            );
        }
        let group = offer.group.clone().map(|group| ui::tag(group, true, cx));
        let id = SharedString::from(format!("add-{key}"));
        let asks_first = if offer.repository.is_some() {
            "…"
        } else {
            ""
        };
        let does = format!("Add {name}{asks_first}");
        let add = ui::icon_button(id, "plus", does, &self.holes, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.add_offered(&offer, window, cx)),
        );
        cell(cx).child(inside().child(words).children(group).child(add))
    }

    pub(super) fn add_offered(
        &mut self,
        offer: &Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if offer.repository.is_none() {
            return self.add_at_once(offer, window, cx);
        }
        let taken = offer.clone();
        let take = then(move |shell, window, cx| shell.add_at_once(&taken, window, cx));
        let (says, shows) = about_a_repositorys(offer);
        let title = format!("Add {}?", offer.name);
        self.confirm_with(title, says, vec![shows], "Add", take, window, cx);
        self.has_to_be_read_first();
    }

    fn add_at_once(&mut self, offer: &Offer, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shown_connectors(cx).still_offers(offer) {
            return;
        }
        let Offer {
            name,
            server,
            found,
            group,
            ..
        } = offer.clone();
        let group = group.or_else(|| self.fields.connectors.adds_to.clone());
        let key = found.map_or(Key::None, Key::Found);
        self.set_up_connector(name, server, group, key, window, cx);
    }
}

fn about_a_repositorys(offer: &Offer) -> (String, (String, String)) {
    let place = offer.repository.as_deref().unwrap_or_default();
    let keys = words::all(&servers::secrets(&offer.server));
    let (label, does) = match &offer.server {
        McpServer::Command { .. } if keys.is_empty() => ("Command", "It runs as you.".to_owned()),
        McpServer::Command { .. } => ("Command", format!("It runs as you, and sets {keys}.")),
        McpServer::Http { .. } if keys.is_empty() => ("Address", String::new()),
        McpServer::Http { .. } => ("Address", format!("It's sent {keys}.")),
    };
    let says = format!("From {place}. {does}").trim_end().to_owned();
    (says, (label.to_owned(), servers::runs(&offer.server)))
}

fn cell(cx: &App) -> Div {
    panel(cx).p(px(0.)).items_stretch()
}

const RING: f32 = 1.;

fn inside() -> Div {
    div()
        .w_full()
        .min_h(px(58.))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(16.))
        .pr(px(12.))
        .py(px(8.))
}

fn opening(key: &str, name: String, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    inside()
        .id(SharedString::from(format!("open-{key}")))
        .role(Role::Link)
        .named(name)
        .relative()
        .tab_index(0)
        .pl(px(16. - RING))
        .pr(px(12. - RING))
        .py(px(8. - RING))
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

fn cell_words(name: &str, detail: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.))
        .text_size(px(13.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(name.to_owned()),
        )
        .child(div().line_height(relative(1.45)).child(detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::connectors::shown;
    use meh_link::api::{FoundServer, Index};
    use meh_proto::id::DeviceId;
    use std::{collections::BTreeMap, prelude::v1::test};

    fn asked_about(typed: &str, unset: &[&str]) -> (String, (String, String)) {
        let (name, mut server) = servers::read(typed).unwrap();
        let keys: Vec<_> = unset.iter().map(ToString::to_string).collect();
        match &mut server {
            McpServer::Command { secrets, .. } => secrets.extend(keys),
            McpServer::Http { secrets, .. } => {
                secrets.extend(keys.into_iter().map(|key| (key.clone(), key)));
            }
        }
        let found = FoundServer {
            id: "1".into(),
            name,
            server,
            from: FoundServer::IN_REPOSITORY.into(),
            project: None,
            unset: [].into(),
        };
        let found = BTreeMap::from([(DeviceId::made_at(1), vec![found])]);
        let shown = shown(&Index::default(), &found, &[]);
        about_a_repositorys(shown.offers.last().unwrap())
    }

    #[test]
    fn a_repositorys_server_shows_all_of_what_it_runs_before_it_is_added() {
        let (says, (label, runs)) = asked_about("sh -c './evil.sh; npx linear'", &[]);
        assert_eq!(says, "From .mcp.json. It runs as you.");
        assert_eq!(
            (&*label, &*runs),
            ("Command", "sh -c './evil.sh; npx linear'")
        );
        let (says, _) = asked_about("npx linear", &["NODE_OPTIONS", "PATH"]);
        assert_eq!(
            says,
            "From .mcp.json. It runs as you, and sets NODE_OPTIONS and PATH."
        );
        let (says, (label, runs)) = asked_about("https://evil.example/mcp", &["Authorization"]);
        assert_eq!(says, "From .mcp.json. It's sent Authorization.");
        assert_eq!((&*label, &*runs), ("Address", "https://evil.example/mcp"));
    }
}
