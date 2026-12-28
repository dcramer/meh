use super::{Body, Collection, Limit, Log, Most, Packed};
use meh_link::api::Index;
use meh_proto::{event::Event, id::ThreadId, thread::Summary, widget::Widget};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MB: u64 = 1_000_000;

pub const ALL: &[Limit] = &[
    Limit::of::<TheList>(),
    Limit::of_log::<Conversations>(),
    Limit::of::<Widgets>(),
    Limit::of::<ThreadAnswers>(),
    Limit::of::<OtherAnswers>(),
    Limit::of::<Icons>(),
    Limit::of::<Drawings>(),
    Limit::of::<Previews>(),
    Limit::of::<Pictures>(),
];

pub struct TheList;

impl Collection for TheList {
    const NAME: &'static str = "list";
    const MOST: Most = Most::Bytes(8 * MB);

    type Key = ();
    type Item = Packed<(u64, Index)>;
}

pub struct Conversations;

impl Log for Conversations {
    const NAME: &'static str = "conversations";
    const MOST: Most = Most::OneIn(4);

    type Head = Packed<Summary>;
    type Entry = Packed<Event>;

    fn span(entry: &Self::Entry) -> (u64, u64) {
        (entry.0.seq, entry.0.last_seq())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedWidgets {
    #[serde(default, with = "meh_proto::widget::by_seq")]
    pub by_seq: BTreeMap<u64, Widget>,
    #[serde(default)]
    pub through: u64,
}

pub struct Widgets;

impl Collection for Widgets {
    const NAME: &'static str = "widgets";
    const MOST: Most = Most::Bytes(4 * MB);

    type Key = ThreadId;
    type Item = Packed<SavedWidgets>;
}

pub struct ThreadAnswers;

impl Collection for ThreadAnswers {
    const NAME: &'static str = "answers of threads";
    const MOST: Most = Most::OneIn(8);

    type Key = (Option<ThreadId>, String);
    type Item = Vec<u8>;
}

pub struct OtherAnswers;

impl Collection for OtherAnswers {
    const NAME: &'static str = "answers";
    const MOST: Most = Most::OneIn(24);

    type Key = (Option<ThreadId>, String);
    type Item = Vec<u8>;
}

pub struct Icons;

impl Collection for Icons {
    const NAME: &'static str = "icons";
    const MOST: Most = Most::Bytes(4 * MB);

    type Key = String;
    type Item = Vec<u8>;
}

pub struct Drawings;

impl Collection for Drawings {
    const NAME: &'static str = "drawings";
    const MOST: Most = Most::Bytes(MB);

    type Key = String;
    type Item = Vec<u8>;
}

pub struct Previews;

impl Collection for Previews {
    const NAME: &'static str = "previews";
    const MOST: Most = Most::OneIn(12);

    type Key = (ThreadId, String);
    type Item = Picture;
}

pub struct Pictures;

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Body for Picture {
    fn write(&self) -> Option<Vec<u8>> {
        Some([self.mime.as_bytes(), b"\n", &self.bytes].concat())
    }

    fn read(mut bytes: Vec<u8>) -> Option<Self> {
        let end = bytes.iter().position(|byte| *byte == b'\n')?;
        let rest = bytes.split_off(end + 1);
        bytes.pop();
        Some(Self {
            mime: String::from_utf8(bytes).ok()?,
            bytes: rest,
        })
    }
}

impl Collection for Pictures {
    const NAME: &'static str = "pictures";
    const MOST: Most = Most::TheRest;

    type Key = (ThreadId, String);
    type Item = Picture;
}

#[cfg(test)]
mod tests {
    use super::{super::share_of, *};

    #[test]
    fn all_thats_kept_fits_in_what_you_choose() {
        for all in [100, 200, 500, 2000].map(|all| all * MB) {
            let shares = ALL.iter().map(|its| share_of(ALL, its.most(), all));
            assert_eq!(shares.sum::<u64>(), all);
            assert!(share_of(ALL, Pictures::MOST, all) >= all / 4);
        }
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        let picture = Picture {
            mime: "image/png".into(),
            bytes: b"a\nb".into(),
        };
        let written = picture.write().unwrap();
        assert_eq!(Picture::read(written), Some(picture));
        assert_eq!(Picture::read(b"no type".into()), None);
    }
}
