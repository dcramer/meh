use super::row_layout::{Act, Entry};
use crate::{
    groups::line_of_new,
    icon_tiles::{self, emblem},
    overlays::{Line, then},
    rows::{TWO_LINES, grid, panel, section_of},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::connectors::{self, Offer};
use meh_link::{api::connectors::Agree, placement, shared::ProjectScope};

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
        let columns = self.columns(window);
        let offers = self.render_cells(offers, columns, window, cx);
        let beside = div().children(self.where_it_goes(cx));
        section_of(title, beside, offers)
    }

    pub(super) fn columns(&self, window: &Window) -> usize {
        match self.has_room_for_two(window) {
            true => 2,
            false => 1,
        }
    }

    pub(super) fn render_cells(
        &self,
        offers: Vec<Offer>,
        columns: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = self.room_in_a_cell(columns, window);
        let cells = offers
            .into_iter()
            .map(|offer| self.render_offer(offer, room, window, cx));
        let cells = cells.collect();
        grid(cells, columns)
    }

    pub(super) fn has_room_for_two(&self, window: &Window) -> bool {
        self.room_on_a_page(window) >= WIDE_ENOUGH_FOR_TWO
    }

    pub(super) fn where_it_goes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.could_go_elsewhere(cx) {
            return None;
        }
        let now = self.fields.connectors.adds_to.clone();
        let pick = |shell: &mut Self, _, used_in, _: &mut Window, cx: &mut Context<Self>| {
            shell.fields.connectors.adds_to = used_in;
            shell.follow_whats_shown(cx);
            cx.notify();
        };
        let select = self.select_used_in("adds-to", now, pick, cx);
        let label = ui::quiet("Used in", cx);
        let both = div().flex().min_w_0().items_center().gap(px(8.));
        Some(both.child(label).child(select).into_any_element())
    }

    fn could_go_elsewhere(&self, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let state = &index.state;
        state.real_projects().next().is_some() || !placement::groups(state).is_empty()
    }

    pub(super) fn who_uses_the_new_one(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.setup.as_ref()?.used_in.clone();
        if matches!(self.at, At::AddConnector(_)) || !self.could_go_elsewhere(cx) {
            return None;
        }
        let pick = |shell: &mut Self, _, used_in, _: &mut Window, cx: &mut Context<Self>| {
            if let Some(setup) = &mut shell.setup {
                setup.used_in = used_in;
            }
            cx.notify();
        };
        let select = self.select_used_in("new-used-in", now, pick, cx);
        Some(line_of_new("Used in", select))
    }

    fn room_in_a_cell(&self, columns: usize, window: &Window) -> f32 {
        let room = self.room_on_a_page(window);
        let cell = match columns {
            2 => (room - BETWEEN_CELLS) / 2.,
            _ => room,
        };
        cell - LEFT - RIGHT
    }

    fn render_offer(
        &self,
        offer: Offer,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (name, key) = (offer.is.name.clone(), offer.is.id.clone());
        let (says, host) = (offer.says(), offer.is.leads_to.clone());
        let icon = self.hub.read(cx).icon(offer.is.site.as_ref());
        let icon = emblem(icon, icon_tiles::IN_A_ROW, cx);
        let is_for_one = matches!(self.at, At::AddConnector(_));
        let described = SharedString::from(format!("{says}. {}", host.as_str()));
        let tip = ui::tip(says, &self.holes);
        let entry = Entry {
            icon,
            name: name.clone().into(),
            from: self.says_where_from(&offer),
            leads_to: host,
            only_for: offer.only_for.clone().filter(|_| !is_for_one),
            mark: None,
            words: None,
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
        let id = SharedString::from(format!("add-{key}"));
        let asks_first = match offer.asks_first() {
            true => "…",
            false => "",
        };
        let with_its_key = match offer.brings_its_key_from() {
            Some(from) => format!(" with its key from {from}"),
            None => String::new(),
        };
        let name = name.trim_end_matches('…');
        let does = format!("Add {name}{with_its_key}{asks_first}");
        let add = ui::icon_button(id.clone(), "plus", does, &self.holes, cx)
            .relative()
            .aria_description(described)
            .child(self.spots.record(id.clone().into()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.adds_offer(&offer, id.clone(), window, cx);
            }));
        let drawn = entry(add.into_any_element()).draw(room, window, cx);
        let who = drawn.who.id(SharedString::from(format!("about-{key}")));
        let who = who.h_full().tooltip(tip);
        cell(cx).child(inside().child(who).children(drawn.ends))
    }

    fn adds_offer(
        &mut self,
        offer: &Offer,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if offer.is.places.is_empty() {
            return self.add_offered(offer, window, cx);
        }
        let at = self.spots.menu(id);
        let (asks, sites) = (format!("Your {} site", offer.is.name), places_of(offer));
        self.show_menu_without_a_default(at, &asks, sites, window, cx);
    }

    pub(in crate::settings) fn offer_line_of_a_project(
        &self,
        offer: Offer,
        file: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let icon = self.hub.read(cx).icon(offer.is.site.as_ref());
        let id = SharedString::from(format!("add-{}", offer.is.id));
        let name = SharedString::from(offer.is.name.clone());
        let leads_to = offer.is.leads_to.clone();
        let does = match offer.asks_first() {
            true => "Add…",
            false => "Add",
        };
        let add = ui::button_named(id.clone(), format!("Add {name}"), does, Weight::Plain, cx)
            .relative()
            .child(self.spots.record(id.clone().into()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.adds_offer(&offer, id.clone(), window, cx);
            }));
        let entry = Entry {
            icon: emblem(icon, icon_tiles::IN_A_ROW, cx),
            name,
            from: None,
            leads_to,
            only_for: None,
            mark: None,
            words: Some(format!("In {file}").into()),
            has_failed: false,
            act: Some(Act {
                words: None,
                draw: Box::new(|_| add.into_any_element()),
            }),
            remove: None,
            opens: false,
        };
        self.connector_row(entry, window, cx).render(cx)
    }

    pub(super) fn add_offered(
        &mut self,
        offer: &Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agree) = &offer.is.ask_first else {
            return self.add_at_once(offer, None, window, cx);
        };
        let taken = offer.clone();
        let take = then(move |shell, window, cx| shell.add_at_once(&taken, None, window, cx));
        let own = offer.is.is_for.clone().map(ProjectScope::from);
        let used_in = own.unwrap_or_else(|| self.fields.connectors.adds_to.clone());
        let state = &self.hub.read(cx).index.state;
        let who = match connectors::limited_to(state, &used_in) {
            Some(who) => Some(format!("only for {who}")),
            None if used_in == ProjectScope::default() => None,
            None => Some(format!("for {}", used_in.words(state))),
        };
        let (says, shows) = what_you_agree_to(offer.place.as_deref(), agree, who.as_deref());
        let title = format!("Add {}?", offer.is.name);
        self.confirm_with(title, says, shows, "Add", take, window, cx);
        self.has_to_be_read_first();
    }

    fn add_at_once(
        &mut self,
        offer: &Offer,
        place: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shown_connectors(cx).still_offers(&offer.is.id) {
            let is_for = self.fields.connectors.adds_to.clone();
            self.set_up_connector(offer, place, is_for, window, cx);
        }
    }
}

fn places_of(offer: &Offer) -> Vec<Line> {
    let lines = offer.is.places.iter().map(|place| {
        let (offer, name) = (offer.clone(), place.name.clone());
        Line {
            right: place.leads_to.clone(),
            ..Line::new(place.name.clone(), move |shell, window, cx| {
                shell.add_at_once(&offer, Some(name.clone()), window, cx);
            })
        }
    });
    lines.collect()
}

fn what_you_agree_to(
    place: Option<&str>,
    agree: &Agree,
    is_for: Option<&str>,
) -> (String, Vec<(String, String)>) {
    let is_for = is_for.map(|it| format!(", {it}")).unwrap_or_default();
    let from = format!("From {}{is_for}.", place.unwrap_or("one of your devices"));
    let (says, what, with) = match agree.runs_as_you {
        true => (
            format!("{from} It runs as you."),
            "Command",
            "Variables it sets",
        ),
        false => (from, "Address", "Keys it's sent"),
    };
    let says = [Some(says), agree.isnt_the_real.clone()]
        .into_iter()
        .flatten();
    let says = says.collect::<Vec<_>>().join(" ");
    let sets = (!agree.sets.is_empty()).then(|| (with.to_owned(), agree.sets.join("\n")));
    let runs = (what.to_owned(), agree.runs.clone());
    (says, [runs].into_iter().chain(sets).collect())
}

fn cell(cx: &App) -> Div {
    panel(cx).p(px(0.)).gap(px(0.)).items_stretch()
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const REAL: &str = "Linear's own address is mcp.linear.app.";

    fn box_of(label: &str, words: &str) -> (String, String) {
        (label.to_owned(), words.to_owned())
    }

    fn agree(runs: &str, sets: &[&str], runs_as_you: bool) -> Agree {
        Agree {
            runs: runs.into(),
            sets: sets.iter().map(ToString::to_string).collect(),
            runs_as_you,
            isnt_the_real: Some(REAL.into()),
        }
    }

    #[test]
    fn all_of_what_runs_is_shown_before_it_is_added() {
        let place = Some(".mcp.json in calc");
        let command = agree(
            "sh -c './evil.sh; npx linear'",
            &["NODE_OPTIONS", "PATH"],
            true,
        );
        let (says, shows) = what_you_agree_to(place, &command, Some("for Work"));
        let from = "From .mcp.json in calc, for Work. It runs as you.";
        assert_eq!(says, format!("{from} {REAL}"));
        let sets = box_of("Variables it sets", "NODE_OPTIONS\nPATH");
        let runs = box_of("Command", "sh -c './evil.sh; npx linear'");
        assert_eq!(shows, [runs, sets]);

        let address = agree("https://evil.example/mcp", &["Authorization"], false);
        let (says, shows) = what_you_agree_to(place, &address, None);
        assert_eq!(says, format!("From .mcp.json in calc. {REAL}"));
        let sent = box_of("Keys it's sent", "Authorization");
        assert_eq!(shows, [box_of("Address", "https://evil.example/mcp"), sent]);

        let alone = Agree {
            sets: vec![],
            isnt_the_real: None,
            ..address
        };
        let (says, shows) = what_you_agree_to(None, &alone, Some("for every project"));
        assert_eq!(says, "From one of your devices, for every project.");
        assert_eq!(shows.len(), 1);
    }
}
