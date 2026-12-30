use meh_link::{
    api::{AgentIsAt, Area, Button, Choice, Input, OnScreen},
    pairing::Bytes,
};
use meh_proto::extension::Answer;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const LONGEST_WORDS: usize = 200;
const MOST_BUTTONS: usize = 8;
const MOST_CHOICES: usize = 100;
const LONGEST_ADDRESS: usize = 4000;
const LONGEST_SAID: usize = 4000;
const LONGEST_COPIED: usize = 256 * 1024;
const MOST_CORNERS: usize = 4000;
const MAX_DIMENSION: u32 = 16_384;
const MAX_COORD: f32 = 1_000_000.0;

#[derive(Deserialize)]
#[serde(untagged)]
pub enum FromProgram {
    Open {
        open: Vec<About>,
    },
    Picture {
        screen: String,
        picture: Bytes,
        width: u32,
        height: u32,
    },
    Video {
        screen: String,
        video: Bytes,
        #[serde(default)]
        whole: bool,
        width: u32,
        height: u32,
    },
    Copied {
        screen: String,
        copied: String,
        #[serde(default)]
        ask: Option<u64>,
    },
    Pointed {
        screen: String,
        pointed: String,
        #[serde(default, rename = "box")]
        area: Option<Area>,
        #[serde(default)]
        shape: Vec<Vec<f32>>,
        #[serde(default)]
        ask: Option<u64>,
    },
    Works(Answer),
}

#[derive(Clone, Deserialize)]
pub struct About {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub buttons: Vec<Button>,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub looks: bool,
    #[serde(default)]
    pub points: bool,
    #[serde(default)]
    pub hovers: bool,
    #[serde(default)]
    pub touch: bool,
    #[serde(default)]
    pub follow: Option<String>,
    #[serde(default)]
    pub whole: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentIsAt>,
    #[serde(default)]
    pub used: u64,
}

fn up_to(most: usize, words: &str) -> String {
    words.chars().take(most).collect()
}

pub fn as_said(words: &str) -> String {
    up_to(LONGEST_SAID, words)
}

pub fn as_copied(words: &str) -> String {
    up_to(LONGEST_COPIED, words)
}

pub fn valid_dimensions(width: u32, height: u32) -> bool {
    (1..=MAX_DIMENSION).contains(&width) && (1..=MAX_DIMENSION).contains(&height)
}

pub fn valid_area(area: &Area) -> bool {
    let ok_coord = |v: f32| v.is_finite() && v.abs() <= MAX_COORD;
    let ok_size = |v: f32| v.is_finite() && (0.0..=MAX_COORD).contains(&v);
    ok_coord(area.x) && ok_coord(area.y) && ok_size(area.width) && ok_size(area.height)
}

pub fn as_drawn(shape: Vec<Vec<f32>>) -> Vec<Vec<f32>> {
    let corners: usize = shape.iter().map(Vec::len).sum();
    let finite = shape
        .iter()
        .flatten()
        .all(|v| v.is_finite() && v.abs() <= MAX_COORD);
    match corners <= MOST_CORNERS * 2 && finite {
        true => shape,
        false => vec![],
    }
}

impl About {
    pub fn on_screen(self, by: &str) -> OnScreen {
        let short = |words: String| up_to(LONGEST_WORDS, &words);
        let said = |say: Option<String>| say.as_deref().map(as_said);
        let choices = |all: Vec<Choice>| {
            let all = all.into_iter().take(MOST_CHOICES);
            let all = all.map(|choice| Choice {
                id: short(choice.id),
                name: short(choice.name),
                say: said(choice.say),
            });
            all.collect()
        };
        let has = |id: &String| self.buttons.iter().any(|button| button.id == *id);
        let (follow, whole) = (self.follow.filter(has), self.whole.filter(has));
        let buttons = self.buttons.into_iter().take(MOST_BUTTONS);
        let buttons = buttons.map(|button| Button {
            id: short(button.id),
            name: short(button.name),
            icon: short(button.icon),
            choices: choices(button.choices),
            say: said(button.say),
            ..button
        });
        OnScreen {
            by: by.to_owned(),
            id: self.id,
            title: short(self.title),
            icon: short(self.icon),
            about: short(self.about),
            address: self.address.filter(|at| at.len() <= LONGEST_ADDRESS),
            buttons: buttons.collect(),
            looks: self.looks,
            points: self.points,
            hovers: self.hovers,
            touch: self.touch,
            follow,
            whole,
            takes_turns: true,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ToProgram {
    pub screen: Arc<str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<u64>,
    #[serde(flatten)]
    pub does: Does,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Does {
    Input(Input),
    Ours(Ours),
}

#[derive(Debug, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Ours {
    Watch {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        video: bool,
    },
    Unwatch {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        video: bool,
    },
    Next,
    Whole,
    Fits {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        video: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        bits: Option<u64>,
    },
}
