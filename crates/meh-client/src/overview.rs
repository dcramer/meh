use crate::{
    find::is_many,
    now_ms,
    tabs::{Tab, address, not_on},
};
use meh_link::{
    api::{OnScreen, threads::ThingPage},
    shared::Profile,
};
use meh_proto::{
    extension::{Kept, ours_in},
    thing::Thing,
};

pub const ASKS_BEFORE_THE_END: usize = 20;
pub const NOTHING_YET: &str = "Nothing to look at yet.";
pub const SEARCH: &str = "Search what it showed";
const NEWEST: usize = 5;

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

    pub fn thing(its: &Thing, icon_of: impl Fn(&str) -> String) -> Self {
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

fn about(thing: &Thing) -> String {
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
    is_above: impl Fn(&Thing) -> bool,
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
        "" => "puzzle",
        icon => icon,
    }
}

pub fn icon_of_screens(by: Option<&Kept>) -> String {
    let its = by.and_then(|kept| ours_in(&kept.manifest).ok());
    let icon = its.and_then(|its| Some(its.server.screens?.icon));
    icon.unwrap_or_else(|| "app-window".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words;
    use meh_proto::{
        content::{Block, Data, Looks},
        thing::{At, Kind, Used},
    };

    fn drawing(seq: u64) -> Thing {
        let block = Block::Resource {
            uri: format!("meh://shown/{seq}"),
            mime: "text/html".to_owned(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
        };
        Thing::shown(At { seq, index: 0 }, seq * 60_000, &block)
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
        few.items[0] = Thing {
            title: Some("Sign in".to_owned()),
            used: Some(Used {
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
                now.live[0].when(words::age).as_str()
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
            };
            about(&Thing::shown(At { seq: 1, index: 0 }, 0, &block))
        };
        assert_eq!(page("Acme"), "acme.dev");
        assert_eq!(page(""), "");
        assert_eq!(page("acme.dev"), "");
        assert_eq!(about(&drawing(1)), Kind::Drawing.word());
        assert_eq!(shown_by(None), "From The agent");
        assert_eq!(icon_of_screens(None), "app-window");
    }
}
