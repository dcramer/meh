use crate::{
    filter_threshold::is_many,
    now_ms,
    tabs::{Tab, address, not_on},
};
use meh_link::{
    api::{OnScreen, threads::ThingPage},
    shared::Profile,
};
use meh_proto::{shown_item::ShownItem, ui};

pub const ASKS_BEFORE_THE_END: usize = 20;
pub const NOTHING_YET: &str = "Nothing to look at yet.";
pub const SEARCH: &str = "Search what it showed";
const NEWEST: usize = 5;
const BUTTONS: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub tab: Tab,
    pub about: String,
    at_ms: Option<u64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Made {
    pub live: Vec<Row>,
    pub things: Vec<Row>,
    pub all: Option<String>,
}

impl Row {
    pub fn live(its: &OnScreen, icon_of: impl Fn(&str) -> String) -> Self {
        let mut tab = Tab::screen(its);
        if tab.icon.is_empty() {
            tab.icon = icon_of(&its.by);
        }
        Self {
            tab,
            about: its.about.clone(),
            at_ms: None,
        }
    }

    pub fn thing(its: &ShownItem, icon_of: impl Fn(&str) -> String) -> Self {
        let mut tab = Tab::thing(its);
        if let Some(used) = &its.used {
            tab.icon = icon_of(&used.by);
        }
        Self {
            tab,
            about: about(its),
            at_ms: Some(its.at_ms),
        }
    }

    pub fn when(&self, says: impl Fn(u64, u64) -> String) -> String {
        match self.at_ms {
            Some(at_ms) => says(at_ms, now_ms()),
            None => "Live".to_owned(),
        }
    }
}

pub struct Buttons<'a> {
    pub panels: Vec<&'a ui::Tab>,
    pub all: Option<String>,
}

pub fn buttons<'a>(tools: &[&'a ui::Tab], newest_first: &[String]) -> Buttons<'a> {
    if tools.len() <= BUTTONS {
        let panels = tools.to_vec();
        return Buttons { panels, all: None };
    }
    let mut by_use: Vec<_> = (0..tools.len()).collect();
    by_use.sort_by_key(|at| {
        let last = newest_first.iter().position(|id| *id == tools[*at].id);
        last.unwrap_or(newest_first.len())
    });
    by_use.truncate(BUTTONS - 1);
    by_use.sort_unstable();
    Buttons {
        panels: by_use.into_iter().map(|at| tools[at]).collect(),
        all: Some(format!("All {}", tools.len())),
    }
}

fn about(thing: &ShownItem) -> String {
    if let Some(used) = &thing.used {
        return used.about.clone();
    }
    let at = thing.url.as_deref().map(address);
    match (at, &thing.title) {
        (Some(at), Some(title)) if at != title => at.to_owned(),
        (Some(_), _) => String::new(),
        (None, _) => thing.kind.word().to_owned(),
    }
}

pub fn made(
    all: &ThingPage,
    screens: &[OnScreen],
    is_above: impl Fn(&ShownItem) -> bool,
    icon_of: impl Fn(&str) -> String,
) -> Made {
    let is_many = is_many(all.total);
    let most = if is_many { NEWEST } else { all.items.len() };
    let things = not_on(&all.items, screens).filter(|its| !is_above(its));
    let things = things.take(most);
    Made {
        live: screens.iter().map(|its| Row::live(its, &icon_of)).collect(),
        things: things.map(|its| Row::thing(its, &icon_of)).collect(),
        all: is_many.then(|| format!("All {}", all.total)),
    }
}

pub fn shown_by(profile: Option<&Profile>) -> String {
    let agent = profile.map_or("The agent", |profile| profile.harness.short_name());
    format!("From {agent}")
}

pub fn searches(total: usize) -> String {
    format!("Search {total}")
}

pub fn icon_or_puzzle(icon: &str) -> &str {
    match icon {
        "" => crate::icons::UNKNOWN,
        icon => icon,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatting;
    use meh_proto::{
        content::{Block, Data, Looks},
        shown_item::{Kind, ShownItemRef, ShownItemScreen},
    };

    fn drawing(seq: u64) -> ShownItem {
        let block = Block::Resource {
            uri: format!("meh://shown/{seq}"),
            mime: "text/html".to_owned(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
            card: None,
        };
        ShownItem::shown(ShownItemRef { seq, index: 0 }, seq * 60_000, &block)
    }

    fn page(count: u64) -> ThingPage {
        let items: Vec<_> = (1..=count).rev().map(drawing).collect();
        ThingPage {
            total: items.len(),
            items,
            next: None,
        }
    }

    fn icon(_: &str) -> String {
        "smartphone".to_owned()
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.tab.name.as_str()).collect()
    }

    #[test]
    fn whats_live_comes_first_and_many_things_are_the_newest_five_and_all() {
        let screen = OnScreen {
            by: "browser".to_owned(),
            id: "a".to_owned(),
            title: "Sign in".to_owned(),
            about: "localhost:5173/login".to_owned(),
            ..OnScreen::default()
        };
        let mut few = page(8);
        few.items[0] = ShownItem {
            title: Some("Sign in".to_owned()),
            used: Some(ShownItemScreen {
                by: "browser".to_owned(),
                id: "a".to_owned(),
                about: "before".to_owned(),
            }),
            ..drawing(8)
        };
        let shown = |page: &ThingPage, screens: &[OnScreen]| {
            made(page, screens, |its| its.at.seq == 6, icon)
        };
        let now = shown(&few, std::slice::from_ref(&screen));
        assert_eq!(names(&now.live), ["Sign in"]);
        assert_eq!(now.live[0].tab.icon, "smartphone", "it brought none");
        assert_eq!(
            (
                now.live[0].about.as_str(),
                now.live[0].when(formatting::age).as_str()
            ),
            ("localhost:5173/login", "Live")
        );
        assert_eq!((now.things.len(), now.all), (6, None));
        assert_eq!(names(&now.things)[..2], ["7", "5"], "each is there once");

        let later = shown(&few, &[]);
        assert_eq!(later.things[0].tab.icon, "smartphone");
        assert_eq!(later.things[0].about, "before");

        let many = shown(&page(23), &[]);
        assert_eq!(names(&many.things), ["23", "22", "21", "20", "19"]);
        assert_eq!(many.all.as_deref(), Some("All 23"));
    }

    #[test]
    fn a_thing_says_where_it_is_or_what_it_is() {
        let page = |name: &str| {
            let block = Block::ResourceLink {
                uri: "https://acme.dev/".to_owned(),
                name: name.to_owned(),
                mime: None,
                bytes: None,
                resource: None,
            };
            about(&ShownItem::shown(
                ShownItemRef { seq: 1, index: 0 },
                0,
                &block,
            ))
        };
        assert_eq!(page("Acme"), "acme.dev");
        assert_eq!(page(""), "");
        assert_eq!(page("acme.dev"), "");
        assert_eq!(about(&drawing(1)), Kind::Drawing.word());
        assert_eq!(shown_by(None), "From The agent");
    }

    #[test]
    fn up_to_six_panels_are_buttons_and_of_more_the_five_used_last() {
        let tabs = |ids: &str| {
            let tabs = ids.chars().map(|id| ui::Tab {
                id: id.to_string(),
                ..ui::Tab::default()
            });
            tabs.collect::<Vec<_>>()
        };
        let shown = |all: &str, newest_first: &str| {
            let all = tabs(all);
            let newest_first: Vec<_> = newest_first.chars().map(String::from).collect();
            let Buttons { panels, all } = buttons(&all.iter().collect::<Vec<_>>(), &newest_first);
            let panels: String = panels.iter().map(|its| its.id.as_str()).collect();
            (panels, all.unwrap_or_default())
        };
        let of = |panels: &str, all: &str| (panels.to_owned(), all.to_owned());
        assert_eq!(shown("", "a"), of("", ""));
        assert_eq!(shown("abcdef", "f"), of("abcdef", ""));
        assert_eq!(shown("abcdefg", ""), of("abcde", "All 7"));
        assert_eq!(shown("abcdefg", "g"), of("abcdg", "All 7"));
        assert_eq!(shown("abcdefg", "ag"), of("abcdg", "All 7"), "a had one");
        assert_eq!(
            shown("abcdefg", "zdeag"),
            of("abdeg", "All 7"),
            "z isn't here"
        );
        assert_eq!(
            shown("abcdefg", "fbdeag"),
            of("abdef", "All 7"),
            "not g now"
        );
    }
}
