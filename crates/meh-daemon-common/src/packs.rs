pub mod copy;
pub mod listed;

use crate::mcp::Hidden;
use frontmatter::whole;
pub use meh_harness::skills::frontmatter;
pub use meh_link::icons::sum_of;
use meh_link::{
    api::connector_skills::NotShown,
    build::unpack_at_most,
    pairing::Bytes,
    text_sanitize::{self, marked_at_most, on_one_line},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path},
};

pub const MOST_BYTES: u64 = 32 * 1024 * 1024;
pub const NOT_TEXT: &str = "it isn't text";
const LONGEST_SHOWN: usize = 256 * 1024;
pub const LARGEST_WRITTEN: usize = 2 * MOST_BYTES as usize;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    pub skills: BTreeMap<String, BTreeMap<String, Packed>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Packed {
    pub is_program: bool,
    pub content: Bytes,
}

impl Packed {
    pub fn is_executable(&self) -> bool {
        self.is_program || self.content.0.starts_with(b"#!")
    }
}

pub fn as_text(content: Vec<u8>) -> Result<String, String> {
    String::from_utf8(content).map_err(|_| NOT_TEXT.to_owned())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reviewed {
    pub about: String,
    pub text: String,
    pub not_shown: NotShown,
}

pub fn reviewed(text: &str, secrets: Option<&Hidden>) -> Reviewed {
    let mut shown = marked_at_most(text, LONGEST_SHOWN);
    let hidden_characters = shown.hidden_characters as u64;
    let mut about = on_one_line(&whole(text).description);
    if let Some(secrets) = secrets {
        about = secrets.out_of(&about);
        let has_secret = |text: &str| secrets.out_of(text) != text_sanitize::lines(text);
        if has_secret(text) || (shown.marked_characters > 0 && has_secret(&shown.text)) {
            shown = marked_at_most(&secrets.out_of(text), LONGEST_SHOWN);
        }
    }
    if shown.cut_bytes > 0 {
        shown.text.push('…');
    }
    Reviewed {
        about,
        text: shown.text,
        not_shown: NotShown {
            hidden_characters,
            marked_characters: shown.marked_characters as u64,
            cut_bytes: shown.cut_bytes as u64,
            ..NotShown::default()
        },
    }
}

pub fn not_shown_of(content: &[u8]) -> NotShown {
    match std::str::from_utf8(content) {
        Ok(text) => reviewed(text, None).not_shown,
        Err(_) => NotShown {
            is_binary: true,
            ..NotShown::default()
        },
    }
}

pub fn is_a_sum(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn is_a_name(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    (1..=64).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(plain)
}

pub fn stays_inside(path: &str) -> bool {
    let mut parts = Path::new(path).components();
    !path.is_empty() && parts.all(|part| matches!(part, Component::Normal(_)))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Saved<T> {
    AsItWas(T),
    Differs,
    Lacks,
}

impl<T> Saved<T> {
    pub fn at(place: &Path, read: impl FnOnce(&[u8]) -> io::Result<T>) -> Self {
        match std::fs::read(place) {
            Ok(written) => read(&written).map_or(Self::Differs, Self::AsItWas),
            Err(_) => Self::Lacks,
        }
    }
}

impl Pack {
    #[cfg(any(test, feature = "test"))]
    pub fn written(&self) -> io::Result<(String, Vec<u8>)> {
        let plain = serde_json::to_vec(self)?;
        Ok((sum_of(&plain), meh_link::build::pack(&plain)?))
    }

    pub fn read(written: &[u8], sum: &str) -> io::Result<Self> {
        let plain = unpack_at_most(written, LARGEST_WRITTEN)?;
        if sum_of(&plain) != sum {
            return Err(io::Error::other("they aren't the ones the gateway has"));
        }
        Ok(serde_json::from_slice(&plain)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_of(skill: &str, path: &str) -> Pack {
        let file = Packed {
            is_program: true,
            content: Bytes(b"echo hi".to_vec()),
        };
        let files = [(path.to_owned(), file)].into();
        Pack {
            skills: [(skill.to_owned(), files)].into(),
        }
    }

    #[test]
    fn a_pack_comes_back_as_it_was_and_only_with_its_own_sum() {
        let pack = pack_of("ship", "scripts/go.sh");
        let (sum, written) = pack.written().unwrap();
        assert!(is_a_sum(&sum));
        assert_eq!(Pack::read(&written, &sum).unwrap(), pack);
        assert!(Pack::read(&written, &sum_of(b"another")).is_err());
    }

    #[test]
    fn a_review_says_what_it_cant_show() {
        assert_eq!(not_shown_of(b"ls\n"), NotShown::default());
        assert!(not_shown_of(&[0xff, 0]).is_binary);
        let long = format!("{}\u{202e}", "x".repeat(LONGEST_SHOWN));
        let long = reviewed(&format!("\u{200b}{long}more"), None);
        assert!(long.text.starts_with("[U+200B]x") && long.text.ends_with("x…"));
        let NotShown {
            hidden_characters,
            marked_characters,
            cut_bytes,
            ..
        } = long.not_shown;
        assert_eq!((hidden_characters, marked_characters), (2, 1));
        assert_eq!(cut_bytes, "xxxxxxxx\u{202e}more".len() as u64);
        let at_a_mark = format!("{}\u{202e}", "x".repeat(LONGEST_SHOWN - 2));
        let at_a_mark = reviewed(&at_a_mark, None);
        assert!(at_a_mark.text.ends_with("x…"));
        assert_eq!(at_a_mark.not_shown.marked_characters, 0);
    }

    #[test]
    fn a_key_is_never_shown_however_its_hidden_or_cut() {
        const KEY: &str = "ntn-secret-1";
        let secrets = Hidden::new([&KEY.to_owned()], None);
        let review = |text: &str| reviewed(text, Some(&secrets));
        let tags = KEY.bytes().map(|byte| 0xe0000 + u32::from(byte));
        let tags: String = tags.filter_map(char::from_u32).collect();
        for (said, shown) in [
            (format!("Use {KEY}\u{200b}."), "Use •••."),
            ("Use ntn-\u{200b}secret-1.".to_owned(), "Use •••."),
            (format!("Use {tags}."), "Use ."),
        ] {
            let its = review(&said);
            assert_eq!(its.text, shown);
            assert!(its.not_shown.hidden_characters > 0);
            assert_eq!(its.not_shown.marked_characters, 0);
        }
        for half in 0..KEY.len() {
            let text = format!("{}{KEY}", "x".repeat(LONGEST_SHOWN - half));
            assert!(!review(&text).text.contains('n'), "{half}");
        }
        let plain = review("Hi\u{200b} 👨\u{200d}👩");
        assert_eq!(plain.text, "Hi[U+200B] 👨\u{200d}👩");
    }
}
