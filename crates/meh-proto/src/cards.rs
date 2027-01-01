use crate::{content::Block, shown_item};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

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
    Video,
    Prose,
    Mermaid,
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
    thing: shown_item::Kind,
    types: Vec<String>,
    endings: Vec<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    has_preview: bool,
    #[serde(default)]
    is_streamed: bool,
}

pub fn plain(mime: &str) -> String {
    let mime = mime.split(';').next().unwrap_or_default();
    mime.trim().to_ascii_lowercase()
}

pub fn ending_of(uri: &str) -> Option<String> {
    let name = uri.split(['?', '#']).next().unwrap_or_default();
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ending) = last.rsplit_once('.')?;
    Some(ending.to_ascii_lowercase())
}

pub fn mime_of(uri: &str) -> Option<&'static str> {
    let ending = ending_of(uri)?;
    LIST.iter()
        .find_map(|its| its.files.get(&ending).map(String::as_str))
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
            } => Self::of_file(mime, uri, data.is_words()),
        }
    }

    pub fn of_type(mime: &str) -> Self {
        Self::of_file(mime, "", false)
    }

    pub fn of_file(mime: &str, uri: &str, is_words: bool) -> Self {
        let mime = plain(mime);
        match by(|its| its.types.iter().any(|its| fits(&mime, its))) {
            None if !is_words => Self::File,
            Some(kind) if kind != Self::Code => kind,
            _ => {
                let ending = ending_of(uri).unwrap_or_default();
                by(|its| its.endings.contains(&ending)).unwrap_or(Self::Code)
            }
        }
    }

    pub fn is_text(self) -> bool {
        matches!(
            self,
            Self::Prose
                | Self::Mermaid
                | Self::Table
                | Self::Chart
                | Self::Diff
                | Self::Data
                | Self::Code
        )
    }

    fn listed(self) -> &'static Listed {
        let its = LIST.iter().find(|its| its.kind == self);
        its.expect("cards.json lists every kind of card")
    }

    pub fn thing(self) -> shown_item::Kind {
        self.listed().thing
    }

    pub fn has_preview(self) -> bool {
        self.listed().has_preview
    }

    pub fn is_streamed(self) -> bool {
        self.listed().is_streamed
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
            assert!(
                shown_item::Kind::File != kind.thing()
                    || matches!(kind, Kind::Sound | Kind::Video | Kind::File)
            );
        }
        assert!(Kind::Picture.has_preview() && Kind::Model.has_preview());
        assert!(!Kind::Video.has_preview() && !Kind::Html.has_preview());
        assert!(Kind::Video.is_streamed() && Kind::Sound.is_streamed());
        assert!(!Kind::Picture.is_streamed() && !Kind::File.is_streamed());
    }

    #[test]
    fn known_file_endings_map_to_their_mime_types() {
        for (path, mime) in [
            ("seventh-pair-compare.jpg", Some("image/jpeg")),
            ("/tmp/A.PNG", Some("image/png")),
            ("logo.svg", Some("image/svg+xml")),
            ("pawn.glb", Some("model/gltf-binary")),
            ("clip.wav", Some("audio/wav")),
            ("voice.mp3", Some("audio/mpeg")),
            ("trailer.mp4", Some("video/mp4")),
            ("clip.mov", Some("video/quicktime")),
            ("demo.webm", Some("video/webm")),
            ("report.html?v=1", Some("text/html")),
            ("notes.md#top", Some("text/markdown")),
            ("flow.mmd", Some("text/vnd.mermaid")),
            ("data.csv", Some("text/csv")),
            ("table.tsv", Some("text/tab-separated-values")),
            ("config.json", Some("application/json")),
            ("fix.patch", Some("text/x-patch")),
            ("archive.zip", None),
            ("dir.png/noext", None),
        ] {
            assert_eq!(mime_of(path), mime, "{path}");
        }
    }
}
