use crate::{
    content::{Block, MODEL},
    event::{Event, EventKind},
};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

const UNTITLED: &str = "untitled";
const LONGEST_WORDS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct At {
    pub seq: u64,
    pub index: usize,
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.seq, self.index)
    }
}

impl FromStr for At {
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

impl TryFrom<String> for At {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<At> for String {
    fn from(at: At) -> Self {
        at.to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Page,
    Drawing,
    Table,
    Chart,
    Text,
    Picture,
    #[serde(other)]
    File,
}

impl Kind {
    pub fn of(block: &Block) -> Self {
        let mime = match block {
            Block::ResourceLink { .. } => return Self::Page,
            Block::Image { .. } => return Self::Picture,
            Block::App { .. } => return Self::Drawing,
            Block::Structured { .. } => return Self::Table,
            Block::Text { .. } => return Self::Text,
            Block::Audio { .. } => return Self::File,
            Block::Resource { mime, .. } => mime.split(';').next().unwrap_or_default(),
        };
        match mime {
            "text/html" | MODEL => Self::Drawing,
            "text/csv" => Self::Table,
            "application/vnd.meh.chart+json" => Self::Chart,
            mime if mime.starts_with("image/") => Self::Picture,
            mime if mime.starts_with("text/") => Self::Text,
            _ => Self::File,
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
pub struct Used {
    pub by: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thing {
    pub at: At,
    pub at_ms: u64,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<Used>,
}

impl Thing {
    pub fn all_in(event: &Event) -> Vec<Self> {
        let at = |index| At {
            seq: event.seq,
            index,
        };
        match &event.kind {
            EventKind::Shown { content, .. } => {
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
                    used: Some(Used {
                        icon: String::new(),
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

    pub fn shown(at: At, at_ms: u64, block: &Block) -> Self {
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

    fn at(seq: u64) -> At {
        At { seq, index: 0 }
    }

    fn picture(seq: u64, name: &str) -> Thing {
        let block = Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: Some(name.into()),
            looks: Looks::default(),
        };
        Thing::shown(at(seq), 0, &block)
    }

    fn drawing(seq: u64, title: &str) -> Thing {
        let block = Block::Resource {
            uri: format!("meh://shown/{title}"),
            mime: "text/html".into(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
        };
        Thing::shown(at(seq), 0, &block)
    }

    fn page(seq: u64, uri: &str, name: &str) -> Thing {
        let block = Block::ResourceLink {
            uri: uri.into(),
            name: name.into(),
            mime: None,
            bytes: None,
        };
        Thing::shown(at(seq), 0, &block)
    }

    fn used(seq: u64, id: &str, title: &str) -> Thing {
        let kind = EventKind::ScreenUsed {
            by: "browser".into(),
            id: id.into(),
            title: title.into(),
            about: "localhost:3000".into(),
            content: vec![Block::text("")],
        };
        let at_ms = 0;
        Thing::all_in(&Event { seq, at_ms, kind }).remove(0)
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
        let place = At { seq: 12, index: 3 };
        let json = serde_json::to_string(&place).unwrap();
        assert_eq!(json, "\"12.3\"");
        assert_eq!(serde_json::from_str::<At>(&json).unwrap(), place);
        for odd in ["12", "a.b", "", "1.2.3"] {
            assert!(odd.parse::<At>().is_err(), "{odd}");
        }
    }

    #[test]
    fn a_kind_from_a_newer_mehd_is_a_file() {
        assert_eq!(
            serde_json::from_str::<Kind>("\"video\"").unwrap(),
            Kind::File
        );
    }
}
