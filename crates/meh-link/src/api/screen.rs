use super::endpoint::{Live, endpoint};
use crate::pairing::Bytes;
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnScreen {
    pub by: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub about: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looks: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub points: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hovers: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub touch: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scrolls: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub takes_turns: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ScreenRef {
    pub by: String,
    pub id: String,
}

impl OnScreen {
    pub fn which(&self) -> ScreenRef {
        ScreenRef {
            by: self.by.clone(),
            id: self.id.clone(),
        }
    }
}

pub const ICON_OF_SCREENS: &str = "app-window";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentIsAt {
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub clicks: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pointed {
    pub said: String,
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<Vec<f32>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Said {
    Words(String),
    Pointed(Pointed),
}

impl Said {
    pub fn pointed(self) -> Pointed {
        match self {
            Self::Words(said) => Pointed {
                said,
                ..Pointed::default()
            },
            Self::Pointed(pointed) => pointed,
        }
    }

    pub fn words(self) -> String {
        self.pointed().said
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    pub at: u64,
    pub all: Vec<OnScreen>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FollowScreen {
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    #[serde(default)]
    pub takes_video: bool,
    #[serde(default)]
    pub takes_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Takes {
    pub video: bool,
    pub agent: bool,
    pub watch: Option<u64>,
}

impl FollowScreen {
    pub fn takes(&self) -> Takes {
        Takes {
            video: self.takes_video,
            agent: self.takes_agent,
            watch: self.watch,
        }
    }
}

endpoint!(FollowScreen: GET "/v2/threads/{thread}/screens/{by}/{id}" (thread, by, id), Read => Live<Shows>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drew {
    pub watch: u64,
    pub number: u64,
    pub ago_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Picture {
    #[default]
    #[serde(alias = "jpeg")]
    Still,
    H264,
}

impl Picture {
    fn is_still(&self) -> bool {
        *self == Self::Still
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    #[serde(default, skip_serializing_if = "Picture::is_still")]
    pub picture: Picture,
    #[serde(default)]
    pub is_whole: bool,
    pub bytes: Bytes,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, try_from = "Line")]
pub enum Shows {
    Frame(Frame),
    Agent { agent: AgentIsAt },
    Paced { paced: bool },
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    picture: Picture,
    #[serde(default)]
    is_whole: bool,
    bytes: Option<Bytes>,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    number: Option<u64>,
    agent: Option<AgentIsAt>,
    paced: Option<bool>,
}

impl TryFrom<Line> for Shows {
    type Error = &'static str;

    fn try_from(line: Line) -> Result<Self, Self::Error> {
        match line {
            Line {
                agent: Some(agent), ..
            } => Ok(Self::Agent { agent }),
            Line {
                paced: Some(paced), ..
            } => Ok(Self::Paced { paced }),
            Line {
                bytes: Some(bytes),
                picture,
                is_whole,
                width,
                height,
                number,
                ..
            } => Ok(Self::Frame(Frame {
                picture,
                is_whole,
                bytes,
                width,
                height,
                number,
            })),
            _ => Err("neither a picture nor where the agent is"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ctrl: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub meta: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseIs {
    Down,
    Up,
    Moved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InTurn {
    pub viewer: u64,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Input {
    Mouse {
        is: MouseIs,
        x: f32,
        y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<MouseButton>,
        #[serde(default)]
        clicks: usize,
        #[serde(default)]
        held: Held,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<(u32, u32)>,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        #[serde(default)]
        held: Held,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<(u32, u32)>,
    },
    Point {
        x: f32,
        y: f32,
        #[serde(default)]
        clicks: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        over: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        boxed: bool,
    },
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        held: Held,
    },
    Text {
        text: String,
    },
    Copy {
        #[serde(default)]
        cut: bool,
    },
    Go {
        to: String,
    },
    Press {
        button: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_picture_or_where_the_agent_is() {
        let read = |line| serde_json::from_value::<Shows>(line);
        let agent = AgentIsAt {
            x: 1.,
            y: 2.,
            clicks: 3,
        };
        let at = Shows::Agent { agent };
        assert_eq!(read(serde_json::to_value(&at).unwrap()).unwrap(), at);
        let picture = Shows::Frame(Frame {
            picture: Picture::H264,
            is_whole: false,
            bytes: Bytes(b"hi".to_vec()),
            width: 1280,
            height: 800,
            number: Some(7),
        });
        let said = serde_json::to_value(&picture).unwrap();
        assert_eq!(read(said).unwrap(), picture);
        let paced = Shows::Paced { paced: true };
        assert_eq!(read(serde_json::to_value(&paced).unwrap()).unwrap(), paced);
        assert!(read(serde_json::json!({})).is_err());
    }

    #[test]
    fn an_answer_in_words_is_what_older_devices_give() {
        let read = |said| serde_json::from_value::<Said>(said).unwrap().pointed();
        let words = read(serde_json::json!("Nose"));
        assert_eq!((&*words.said, words.area), ("Nose", None));
        let area = Area {
            width: 3.,
            ..Area::default()
        };
        let there = Pointed {
            said: "Nose".into(),
            area: Some(area),
            shape: vec![vec![1., 2., 3., 4., 5., 6.]],
        };
        assert_eq!(read(serde_json::to_value(&there).unwrap()), there);
    }

    #[test]
    fn a_still_is_what_older_apps_and_devices_take_for_one() {
        let still = Frame {
            picture: Picture::Still,
            is_whole: true,
            bytes: Bytes(b"hi".to_vec()),
            width: 1280,
            height: 800,
            number: None,
        };
        let said = serde_json::to_value(&still).unwrap();
        assert!(said.get("picture").is_none(), "{said}");
        let mut old = said;
        old["picture"] = "jpeg".into();
        assert_eq!(serde_json::from_value::<Frame>(old).unwrap(), still);
    }
}
