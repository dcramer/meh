use crate::{
    cards,
    content::Block,
    event::{Event, EventKind},
};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

const UNTITLED: &str = "untitled";
const LONGEST_WORDS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(
    feature = "typescript",
    derive(ts_rs::TS),
    ts(rename = "At", type = "string")
)]
#[serde(try_from = "String", into = "String")]
pub struct ShownItemRef {
    pub seq: u64,
    pub index: usize,
}

impl fmt::Display for ShownItemRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.seq, self.index)
    }
}

impl FromStr for ShownItemRef {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let at = text.split_once('.').and_then(|(seq, index)| {
            Some(Self {
                seq: seq.parse().ok()?,
                index: index.parse().ok()?,
            })
        });
        at.ok_or_else(|| "that isn't a place in a conversation".to_owned())
    }
}

impl TryFrom<String> for ShownItemRef {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<ShownItemRef> for String {
    fn from(at: ShownItemRef) -> Self {
        at.to_string()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "ThingKind"))]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Page,
    Drawing,
    Table,
    Chart,
    Text,
    Picture,
    #[default]
    #[serde(other)]
    File,
}

impl Kind {
    pub fn of(block: &Block) -> Self {
        match block {
            Block::Structured { .. } => Self::Table,
            _ => cards::Kind::of(block).thing(),
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Page => "Page",
            Self::Drawing => "Drawing",
            Self::Picture => "Picture",
            Self::Table => "Table",
            Self::Chart => "Chart",
            Self::Text => "Text",
            Self::File => "File",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownItemScreen {
    pub by: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownItem {
    pub at: ShownItemRef,
    pub at_ms: u64,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<ShownItemScreen>,
}

impl ShownItem {
    pub fn all_in(event: &Event) -> Vec<Self> {
        let at = |index| ShownItemRef {
            seq: event.seq,
            index,
        };
        match &event.kind {
            EventKind::Shown { by, .. } if by == "artifact" => vec![],
            EventKind::Shown { content, title, .. } => {
                let title = title.as_deref().map(str::trim).filter(|t| !t.is_empty());
                let is_shown_file = |block: &Block| {
                    matches!(block, Block::Image { .. })
                        || matches!(block, Block::Resource { uri, .. } if uri.starts_with("meh://shown/"))
                };
                let is_prose_file = |block: &Block| {
                    matches!(block, Block::Resource { uri, .. } if uri.starts_with("meh://shown/"))
                        && Kind::of(block) == Kind::Text
                };
                let grouped = title.is_some()
                    || (content.len() > 1
                        && content.iter().all(is_shown_file)
                        && content.iter().any(is_prose_file));
                if grouped {
                    if content.is_empty() {
                        return vec![];
                    }
                    let primary = content.iter().position(is_prose_file).unwrap_or(0);
                    let mut thing = Self::shown(at(primary), event.at_ms, &content[primary]);
                    if let Some(title) = title {
                        thing.title = Some(in_short(title));
                    }
                    return vec![thing];
                }
                let all = content.iter().enumerate();
                all.map(|(index, block)| Self::shown(at(index), event.at_ms, block))
                    .collect()
            }
            EventKind::ScreenUsed {
                by,
                id,
                title,
                about,
                content,
            } => {
                let used = content.first().map(|block| Self {
                    at: at(0),
                    at_ms: event.at_ms,
                    kind: Kind::of(block),
                    title: Some(in_short(title)),
                    url: None,
                    used: Some(ShownItemScreen {
                        by: by.clone(),
                        id: id.clone(),
                        about: in_short(about),
                    }),
                });
                used.into_iter().collect()
            }
            _ => vec![],
        }
    }

    pub fn shown(at: ShownItemRef, at_ms: u64, block: &Block) -> Self {
        let url = match block {
            Block::ResourceLink { uri, .. } => Some(uri.clone()),
            _ => None,
        };
        let title = match block {
            Block::ResourceLink { name, uri, .. } => {
                (!name.is_empty() && name != uri).then(|| name.clone())
            }
            block => Some(block.name()).filter(|name| name != UNTITLED),
        };
        Self {
            at,
            at_ms,
            kind: Kind::of(block),
            title: title.as_deref().map(in_short),
            url,
            used: None,
        }
    }

    pub fn replaces(&self, before: &Self) -> bool {
        match (&self.used, &before.used) {
            (Some(now), Some(then)) => {
                now.by == then.by && (now.id == then.id || self.title == before.title)
            }
            (None, None) if self.url.is_some() => self.url == before.url,
            (None, None) => {
                self.title.is_some() && (self.kind, &self.title) == (before.kind, &before.title)
            }
            _ => false,
        }
    }

    pub fn is_opened_for_you(&self) -> bool {
        self.used.is_none() && matches!(self.kind, Kind::Page | Kind::Drawing)
    }

    pub fn has(&self, words: &str) -> bool {
        let about = self.used.as_ref().map(|used| used.about.as_str());
        let its = [
            Some(self.kind.word()),
            self.title.as_deref(),
            self.url.as_deref(),
            about,
        ];
        let its = its.into_iter().flatten().collect::<Vec<_>>();
        let its = its.join("\n").to_lowercase();
        let words = words.to_lowercase();
        words.split_whitespace().all(|word| its.contains(word))
    }
}

fn in_short(words: &str) -> String {
    words.chars().take(LONGEST_WORDS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Data;
    use crate::content::Looks;

    fn at(seq: u64) -> ShownItemRef {
        ShownItemRef { seq, index: 0 }
    }

    fn picture(seq: u64, name: &str) -> ShownItem {
        let block = Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: Some(name.into()),
            looks: Looks::default(),
        };
        ShownItem::shown(at(seq), 0, &block)
    }

    fn drawing(seq: u64, title: &str) -> ShownItem {
        let block = Block::Resource {
            uri: format!("meh://shown/{title}"),
            mime: "text/html".into(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
            card: None,
        };
        ShownItem::shown(at(seq), 0, &block)
    }

    fn page(seq: u64, uri: &str, name: &str) -> ShownItem {
        let block = Block::ResourceLink {
            uri: uri.into(),
            name: name.into(),
            mime: None,
            bytes: None,
            resource: None,
        };
        ShownItem::shown(at(seq), 0, &block)
    }

    fn used(seq: u64, id: &str, title: &str) -> ShownItem {
        let kind = EventKind::ScreenUsed {
            by: "browser".into(),
            id: id.into(),
            title: title.into(),
            about: "localhost:3000".into(),
            content: vec![Block::text("")],
        };
        let at_ms = 0;
        ShownItem::all_in(&Event { seq, at_ms, kind }).remove(0)
    }

    #[test]
    fn only_the_same_thing_shown_again_takes_its_place() {
        assert!(picture(2, "a.png").replaces(&picture(1, "a.png")));
        assert!(!picture(2, "a.png").replaces(&picture(1, "b.png")));
        assert!(!picture(2, "Logo").replaces(&drawing(1, "Logo")));
        assert!(!drawing(2, "untitled").replaces(&drawing(1, "untitled")));
        let docs = "http://localhost:5173/";
        assert!(page(2, docs, "Docs").replaces(&page(1, docs, docs)));
        assert!(!page(2, docs, "Docs").replaces(&page(1, "https://a.dev", "Docs")));
    }

    #[test]
    fn a_screen_is_the_same_one_by_its_id_or_its_title() {
        assert!(used(2, "a", "2 to-dos").replaces(&used(1, "a", "To-dos")));
        assert!(used(2, "b", "To-dos").replaces(&used(1, "a", "To-dos")));
        assert!(!used(2, "b", "Docs").replaces(&used(1, "a", "To-dos")));
        assert!(!picture(2, "To-dos").replaces(&used(1, "a", "To-dos")));
        assert!(!used(2, "a", "To-dos").replaces(&picture(1, "To-dos")));
    }

    #[test]
    fn its_found_by_each_word_a_row_says() {
        let its = picture(1, "Bulwark-sheet.jpg");
        for words in ["", "sheet", "SHEET bul", "picture .jpg"] {
            assert!(its.has(words), "{words}");
        }
        assert!(!its.has("sheet gif"));
        assert!(used(1, "a", "To-dos").has("localhost"));
        assert!(drawing(1, "untitled").has("drawing"));
        assert!(!drawing(1, "untitled").has("untitled"));
    }

    #[test]
    fn a_place_reads_back_as_it_was_written() {
        let place = ShownItemRef { seq: 12, index: 3 };
        let json = serde_json::to_string(&place).unwrap();
        assert_eq!(json, "\"12.3\"");
        assert_eq!(serde_json::from_str::<ShownItemRef>(&json).unwrap(), place);
        for odd in ["12", "a.b", "", "1.2.3"] {
            assert!(odd.parse::<ShownItemRef>().is_err(), "{odd}");
        }
    }

    #[test]
    fn a_kind_from_a_newer_mehd_is_a_file() {
        assert_eq!(
            serde_json::from_str::<Kind>("\"video\"").unwrap(),
            Kind::File
        );
    }

    #[test]
    fn a_titled_or_non_image_delivery_groups_into_one_thing() {
        let report = Block::Resource {
            uri: "meh://shown/report.md".into(),
            mime: "text/markdown".into(),
            data: Data::Text("# Report".into()),
            looks: Looks::default(),
            card: None,
        };
        let sheet = Block::Image {
            mime: "image/jpeg".into(),
            data: Data::Base64(String::new()),
            name: Some("21.jpg".into()),
            looks: Looks::default(),
        };
        let event = |content, title: Option<&str>| Event {
            seq: 5,
            at_ms: 1,
            kind: EventKind::Shown {
                content,
                by: "show".into(),
                title: title.map(str::to_owned),
            },
        };
        let titled = ShownItem::all_in(&event(
            vec![report.clone(), sheet.clone()],
            Some("  Critic report  "),
        ));
        assert_eq!(titled.len(), 1);
        assert_eq!(titled[0].at, ShownItemRef { seq: 5, index: 0 });
        assert_eq!(titled[0].title.as_deref(), Some("Critic report"));
        assert_eq!(titled[0].kind, Kind::Text);

        let untitled_report = ShownItem::all_in(&event(vec![report.clone(), sheet.clone()], None));
        assert_eq!(untitled_report.len(), 1);
        assert_eq!(untitled_report[0].at, ShownItemRef { seq: 5, index: 0 });
        assert_eq!(untitled_report[0].title.as_deref(), Some("report.md"));

        let reversed = ShownItem::all_in(&event(vec![sheet.clone(), report.clone()], None));
        assert_eq!(reversed.len(), 1);
        assert_eq!(reversed[0].at, ShownItemRef { seq: 5, index: 1 });
        assert_eq!(reversed[0].title.as_deref(), Some("report.md"));
        assert_eq!(reversed[0].kind, Kind::Text);

        let reversed_titled =
            ShownItem::all_in(&event(vec![sheet.clone(), report], Some("Critic report")));
        assert_eq!(reversed_titled.len(), 1);
        assert_eq!(reversed_titled[0].at, ShownItemRef { seq: 5, index: 1 });
        assert_eq!(reversed_titled[0].title.as_deref(), Some("Critic report"));
        assert_eq!(reversed_titled[0].kind, Kind::Text);

        let untitled_images =
            ShownItem::all_in(&event(vec![sheet.clone(), sheet.clone()], Some("  ")));
        assert_eq!(untitled_images.len(), 2);

        let model = |name: &str| Block::Resource {
            uri: format!("meh://shown/{name}"),
            mime: crate::content::MODEL.into(),
            data: Data::Base64(String::new()),
            looks: Looks::default(),
            card: None,
        };
        let models = ShownItem::all_in(&event(vec![model("a.glb"), model("b.glb")], None));
        assert_eq!(models.len(), 2);

        let link = |n: usize| Block::ResourceLink {
            uri: format!("https://acme.dev/{n}"),
            name: String::new(),
            mime: None,
            bytes: None,
            resource: None,
        };
        let pages = ShownItem::all_in(&event(vec![link(1), link(2), link(3)], None));
        assert_eq!(pages.len(), 3);

        let titled_images = ShownItem::all_in(&event(vec![sheet.clone(), sheet], Some("Sheets")));
        assert_eq!(titled_images.len(), 1);
        assert_eq!(titled_images[0].title.as_deref(), Some("Sheets"));
        assert_eq!(titled_images[0].kind, Kind::Picture);
    }

    #[test]
    fn artifact_shown_cards_are_skipped_by_overview_list() {
        let shown = Event {
            seq: 9,
            at_ms: 90,
            kind: EventKind::Shown {
                content: vec![Block::ResourceLink {
                    uri: "meh://artifact/01MB2JSEXVF7Z8682NCB0CWE3V".into(),
                    name: "Megacity Map".into(),
                    mime: Some("Created · Space · v1".into()),
                    bytes: None,
                    resource: None,
                }],
                by: "artifact".into(),
                title: None,
            },
        };
        assert!(ShownItem::all_in(&shown).is_empty());
    }
}
