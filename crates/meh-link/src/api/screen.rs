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
    pub takes_turns: bool,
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
}

endpoint!(FollowScreen: GET "/v2/threads/{thread}/screens/{by}/{id}" (thread, by, id), Read => Live<Frame>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Picture {
    #[default]
    Jpeg,
    H264,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    #[serde(default)]
    pub picture: Picture,
    #[serde(default)]
    pub is_whole: bool,
    pub bytes: Bytes,
    pub width: u32,
    pub height: u32,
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
