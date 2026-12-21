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
    NemotronNeural,
}

impl Pick {
    pub const ALL: [Self; 4] = [Self::Off, Self::Apple, Self::Nemotron, Self::NemotronNeural];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Apple => "Apple",
            Self::Nemotron => "Nemotron",
            Self::NemotronNeural => Listener::NemotronNeural.name(),
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Off => "Takes the Talk button away.",
            Self::Apple => "Comes with iOS.",
            Self::Nemotron => "Gets more code words right.",
            Self::NemotronNeural => Listener::NemotronNeural.about(),
        }
    }

    pub fn listener(self) -> Option<Listener> {
        match self {
            Self::Off | Self::Apple => None,
            Self::Nemotron => Some(Listener::NemotronUnified),
            Self::NemotronNeural => Some(Listener::NemotronNeural),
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
    #[serde(default)]
    pub loads_neural: bool,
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
    Preparing,
    Failed(String),
}

impl Fetch {
    pub fn state(&self) -> &'static str {
        match self {
            Self::Waits => "waits",
            Self::Getting(_) => "getting",
            Self::Preparing => "preparing",
            Self::Failed(_) => "failed",
        }
    }

    pub fn percent(&self) -> Option<u8> {
        match self {
            Self::Getting(percent) => Some(*percent),
            Self::Waits | Self::Preparing | Self::Failed(_) => None,
        }
    }

    pub fn in_a_word(&self) -> String {
        match self {
            Self::Waits => "Waiting".into(),
            Self::Getting(percent) => format!("{percent}%"),
            Self::Preparing => "Getting ready".into(),
            Self::Failed(_) => "Failed".into(),
        }
    }

    fn line(&self) -> String {
        match self {
            Self::Waits => "Waits for Wi-Fi.".into(),
            Self::Getting(percent) => format!("Downloading, {percent}%"),
            Self::Preparing => "Getting ready".into(),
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

pub fn has_the_neural_engine_for_it(model: &str) -> bool {
    const A_MAC: &str = "arm64";
    const FIRST_WITH_AN_A17_PRO: u32 = 16;
    let phone = model.strip_prefix("iPhone");
    let made = phone.and_then(|it| it.split(',').next()?.parse().ok());
    model == A_MAC || made.is_some_and(|made: u32| made >= FIRST_WITH_AN_A17_PRO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iphone_needs_an_a17_pro_for_the_neural_engine() {
        for model in ["iPhone16,1", "iPhone17,1", "iPhone19,4", "arm64"] {
            assert!(has_the_neural_engine_for_it(model), "{model}");
        }
        for model in ["iPhone15,2", "iPhone15,4", "iPhone", "iPad16,2", ""] {
            assert!(!has_the_neural_engine_for_it(model), "{model}");
        }
    }
}
