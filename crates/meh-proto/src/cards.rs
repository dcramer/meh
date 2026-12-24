use crate::{
    content::{Block, Data},
    thing,
};
use serde::Deserialize;
use std::sync::LazyLock;

static LIST: LazyLock<Vec<Listed>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("cards.json")).expect("cards.json lists every kind of card")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Picture,
    Model,
    Html,
    App,
    Sound,
    Prose,
    Table,
    Chart,
    Diff,
    Data,
    Code,
    Link,
    File,
}

#[derive(Deserialize)]
struct Listed {
    kind: Kind,
    thing: thing::Kind,
    types: Vec<String>,
    endings: Vec<String>,
    has_preview: bool,
}

pub fn plain(mime: &str) -> String {
    let mime = mime.split(';').next().unwrap_or_default();
    mime.trim().to_ascii_lowercase()
}

fn fits(mime: &str, its: &str) -> bool {
    match (its.ends_with('/'), its.starts_with('+')) {
        (true, _) => mime.starts_with(its),
        (_, true) => mime.ends_with(its),
        _ => mime == its,
    }
}

fn by(is: impl Fn(&Listed) -> bool) -> Option<Kind> {
    LIST.iter().find(|its| is(its)).map(|its| its.kind)
}

impl Kind {
    pub fn of(block: &Block) -> Self {
        match block {
            Block::Image { .. } => Self::Picture,
            Block::Audio { .. } => Self::Sound,
            Block::ResourceLink { .. } => Self::Link,
            Block::App { .. } => Self::App,
            Block::Structured { .. } => Self::Data,
            Block::Text { .. } => Self::Prose,
            Block::Resource {
                uri, mime, data, ..
            } => {
                let is_words = matches!(data, Data::Text(_) | Data::Blob { text: true, .. });
                Self::of_file(mime, uri, is_words)
            }
        }
    }

    pub fn of_type(mime: &str) -> Self {
        Self::of_file(mime, "", false)
    }

    fn of_file(mime: &str, uri: &str, is_words: bool) -> Self {
        let mime = plain(mime);
        match by(|its| its.types.iter().any(|its| fits(&mime, its))) {
            None if !is_words => Self::File,
            Some(kind) if kind != Self::Code => kind,
            _ => {
                let name = uri.split(['?', '#']).next().unwrap_or_default();
                let ending = name.rsplit_once('.').map(|(_, ending)| ending);
                let ending = ending.unwrap_or_default().to_ascii_lowercase();
                by(|its| its.endings.contains(&ending)).unwrap_or(Self::Code)
            }
        }
    }

    fn listed(self) -> &'static Listed {
        let its = LIST.iter().find(|its| its.kind == self);
        its.expect("cards.json lists every kind of card")
    }

    pub fn thing(self) -> thing::Kind {
        self.listed().thing
    }

    pub fn has_preview(self) -> bool {
        self.listed().has_preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Example {
        r#type: String,
        uri: String,
        is_words: bool,
        kind: Kind,
    }

    #[test]
    fn each_file_is_the_kind_that_the_page_says_too() {
        let examples = include_str!("../tests/cards.json");
        let examples: Vec<Example> = serde_json::from_str(examples).unwrap();
        for its in examples {
            let kind = Kind::of_file(&its.r#type, &its.uri, its.is_words);
            assert_eq!(kind, its.kind, "{} {}", its.r#type, its.uri);
            assert!(thing::Kind::File != kind.thing() || matches!(kind, Kind::Sound | Kind::File));
        }
        assert!(Kind::Picture.has_preview() && Kind::Model.has_preview());
        assert!(!Kind::Html.has_preview());
    }
}
