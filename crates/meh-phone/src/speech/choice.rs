use meh_client::{speech::Listener, words};
use meh_link::keys::replace_private;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    Off,
    Apple,
    Nemotron,
}

impl Pick {
    pub const ALL: [Self; 3] = [Self::Off, Self::Apple, Self::Nemotron];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Apple => "Apple",
            Self::Nemotron => "Nemotron",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Off => "Takes the Talk button away.",
            Self::Apple => "Comes with iOS.",
            Self::Nemotron => "Gets more code words right.",
        }
    }

    pub fn listener(self) -> Option<Listener> {
        match self {
            Self::Off | Self::Apple => None,
            Self::Nemotron => Some(Listener::NemotronUnified),
        }
    }

    pub fn size(self) -> Option<String> {
        self.listener().map(|it| words::bytes(it.bytes()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub uses: Option<Pick>,
    pub wants: Option<Pick>,
}

impl Choice {
    pub fn file(home: &Path) -> PathBuf {
        home.join("speech.json")
    }

    pub fn load(file: &Path) -> Self {
        let kept = std::fs::read(file).ok();
        let kept = kept.and_then(|kept| serde_json::from_slice(&kept).ok());
        kept.unwrap_or_default()
    }

    pub fn save(self, file: &Path) -> io::Result<()> {
        replace_private(file, &serde_json::to_vec(&self)?)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fetch {
    Waits,
    Getting(u8),
    Failed(String),
}

impl Fetch {
    pub fn state(&self) -> &'static str {
        match self {
            Self::Waits => "waits",
            Self::Getting(_) => "getting",
            Self::Failed(_) => "failed",
        }
    }

    pub fn percent(&self) -> Option<u8> {
        match self {
            Self::Getting(percent) => Some(*percent),
            Self::Waits | Self::Failed(_) => None,
        }
    }

    pub fn in_a_word(&self) -> String {
        match self {
            Self::Waits => "Waiting".into(),
            Self::Getting(percent) => format!("{percent}%"),
            Self::Failed(_) => "Failed".into(),
        }
    }

    fn line(&self) -> String {
        match self {
            Self::Waits => "Waits for Wi-Fi.".into(),
            Self::Getting(percent) => format!("Downloading, {percent}%"),
            Self::Failed(why) => words::sentence(why),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Row {
    engine: Pick,
    name: &'static str,
    line: String,
    size: Option<String>,
    is_used: bool,
    state: Option<&'static str>,
    percent: Option<u8>,
}

impl Row {
    pub fn new(engine: Pick, is_used: bool, is_here: bool, fetch: Option<&Fetch>) -> Self {
        Self {
            engine,
            name: engine.name(),
            line: fetch.map_or_else(|| engine.about().to_owned(), Fetch::line),
            size: engine.size().filter(|_| !is_here),
            is_used,
            state: fetch.map(Fetch::state),
            percent: fetch.and_then(Fetch::percent),
        }
    }
}
