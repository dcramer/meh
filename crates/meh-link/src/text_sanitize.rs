use regex::Regex;
use std::{fmt::Write as _, ops::Range, sync::LazyLock};

const A_TAB: &str = "    ";
const BYTE_ORDER_MARK: char = '\u{feff}';
const TAGS: Range<u32> = 0xe0020..0xe007f;
const MOST_IN_A_MARK: usize = 8;
const EMOJI: &str = r"\p{Extended_Pictographic}[\x{FE0E}\x{FE0F}\p{Emoji_Modifier}]?";
const KEYCAP: &str = r"[0-9#*]\x{FE0F}\x{20E3}";
const JOINS_LETTERS: &str = r"[[\p{L}\p{M}]&&[^\p{Default_Ignorable_Code_Point}]&&[\x{600}-\x{DFF}\x{F00}-\x{109F}\x{1780}-\x{18AF}\x{FB50}-\x{FDFF}\x{FE70}-\x{FEFC}]][\x{200C}\x{200D}]";

static ODD_SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\r\p{Zs}\u{2800}]").expect("it's written right"));
static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}]").expect("it's written right")
});

static PARTS: LazyLock<Regex> = LazyLock::new(|| {
    let unseen = format!(r"[{}&&[^\t\r\n]]", UNSEEN.as_str());
    let harmless = format!(r"{EMOJI}(?:\x{{200D}}{EMOJI})*|{KEYCAP}|{JOINS_LETTERS}");
    let parts = format!("(?P<harmless>{harmless})|(?P<unseen>{unseen}+)");
    Regex::new(&parts).expect("it's written right")
});

#[derive(Debug, Default, PartialEq)]
pub struct Marked {
    pub text: String,
    pub hidden_characters: usize,
    pub marked_characters: usize,
    pub cut_bytes: usize,
}

pub fn has_unseen(text: &str) -> bool {
    UNSEEN.is_match(text)
}

pub fn has_unseen_multiline(text: &str) -> bool {
    marked(text).hidden_characters > 0
}

fn with_plain_spaces(line: &str) -> String {
    let line = line.replace('\t', A_TAB);
    ODD_SPACES.replace_all(&line, " ").into_owned()
}

pub fn line(text: &str) -> String {
    let text = with_plain_spaces(text);
    let text = UNSEEN.replace_all(&text, "");
    text.trim_end().to_owned()
}

pub fn lines(text: &str) -> String {
    let lines: Vec<_> = text.split('\n').map(line).collect();
    lines.join("\n")
}

pub fn on_one_line(text: &str) -> String {
    let text = lines(text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Marking {
    marked: Marked,
    most_bytes: usize,
    ends_at: Option<usize>,
}

impl Marking {
    fn has_room_for(&self, bytes: usize) -> bool {
        self.marked.text.len().saturating_add(bytes) <= self.most_bytes
    }

    fn push_seen(&mut self, seen: &str, at: usize) {
        if self.ends_at.is_some() {
            return;
        }
        if self.has_room_for(seen.len().saturating_mul(A_TAB.len())) {
            self.marked.text.push_str(&with_plain_spaces(seen));
            return;
        }
        for (start, letter) in seen.char_indices() {
            let shown = with_plain_spaces(&seen[start..start + letter.len_utf8()]);
            if !self.has_room_for(shown.len()) {
                self.ends_at = Some(at + start);
                return;
            }
            self.marked.text.push_str(&shown);
        }
    }

    fn push_unseen(&mut self, unseen: &str, at: usize) {
        let characters = unseen.chars().count();
        self.marked.hidden_characters += characters;
        if self.ends_at.is_some() {
            return;
        }
        let mark = mark_of(unseen);
        if self.has_room_for(mark.len()) {
            self.marked.text.push_str(&mark);
            self.marked.marked_characters += characters;
        } else {
            self.ends_at = Some(at);
        }
    }

    fn push_line(&mut self, line: &str, at: usize) {
        let start = self.marked.text.len();
        let mut end = 0;
        for part in PARTS.captures_iter(line) {
            let Some(unseen) = part.name("unseen") else {
                continue;
            };
            self.push_seen(&line[end..unseen.start()], at + end);
            self.push_unseen(unseen.as_str(), at + unseen.start());
            end = unseen.end();
        }
        self.push_seen(&line[end..], at + end);
        let text = &mut self.marked.text;
        text.truncate(start + text[start..].trim_end_matches(' ').len());
    }
}

pub fn marked(text: &str) -> Marked {
    marked_at_most(text, usize::MAX)
}

pub fn marked_at_most(text: &str, most_bytes: usize) -> Marked {
    let mut marking = Marking {
        marked: Marked::default(),
        most_bytes,
        ends_at: None,
    };
    let lines = text.strip_prefix(BYTE_ORDER_MARK).unwrap_or(text);
    let mut at = text.len() - lines.len();
    for (number, line) in lines.split('\n').enumerate() {
        if number > 0 {
            marking.push_seen("\n", at);
            at += 1;
        }
        marking.push_line(line, at);
        at += line.len();
    }
    let cut_bytes = marking.ends_at.map_or(0, |end| text.len() - end);
    Marked {
        cut_bytes,
        ..marking.marked
    }
}

fn mark_of(unseen: &str) -> String {
    let mut text = String::new();
    let all: Vec<char> = unseen.chars().collect();
    let is_tag = |letter: &char| TAGS.contains(&u32::from(*letter));
    let runs = all.chunk_by(|one, next| one == next || (is_tag(one) && is_tag(next)));
    let (mut left, mut separator) = (all.len(), "[");
    for run in runs.take(MOST_IN_A_MARK) {
        text.push_str(separator);
        separator = " ";
        left -= run.len();
        let first = u32::from(run[0]);
        let _ = if is_tag(&run[0]) {
            let tags = run.iter();
            let said = tags.filter_map(|tag| char::from_u32(u32::from(*tag) - 0xe0000));
            write!(text, "hidden: {:?}", said.collect::<String>())
        } else if run.len() > 1 {
            write!(text, "U+{first:04X} ×{}", run.len())
        } else {
            write!(text, "U+{first:04X}")
        };
    }
    let _ = match left {
        0 => write!(text, "]"),
        left => write!(text, " and {left} more]"),
    };
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_be_seen_is_left_and_the_lines_keep_their_shape() {
        let said =
            "\u{7}Error:\u{202e} no\u{200b}pe\r\n\tat main\u{a0}(a.js:1) \n\nn\u{fe0f}o\u{2028}de";
        assert_eq!(lines(said), "Error: nope\n    at main (a.js:1)\n\nnode");
        assert_eq!(on_one_line(said), "Error: nope at main (a.js:1) node");
        assert_eq!(line("één ツール ✓"), "één ツール ✓");
    }
    #[test]
    fn what_cant_be_seen_is_marked_where_it_is() {
        for (said, shown, characters) in [
            ("a\u{202e}b", "a[U+202E]b", 1),
            ("a\u{200b}\u{200b}\u{200c}b", "a[U+200B ×2 U+200C]b", 3),
            ("go\u{200d}od", "go[U+200D]od", 1),
            ("a\u{1b}[2Kb\u{2028}c", "a[U+001B][2Kb[U+2028]c", 2),
            ("Hi\u{feff}\n\u{ad}", "Hi[U+FEFF]\n[U+00AD]", 2),
            ("1\u{fe0f}", "1[U+FE0F]", 1),
            ("🙂\u{fe0f}\u{fe0f}", "🙂\u{fe0f}[U+FE0F]", 1),
            ("می\u{200c}\u{200c}خواهم", "می\u{200c}[U+200C]خواهم", 1),
            ("\u{e000}", "[U+E000]", 1),
        ] {
            let marked = marked(said);
            assert_eq!(marked.text, shown, "{said:?}");
            assert_eq!(marked.hidden_characters, characters, "{said:?}");
            assert_eq!(marked.marked_characters, characters, "{said:?}");
        }
    }

    #[test]
    fn words_written_in_tags_are_read_out_and_cant_end_their_mark() {
        let tags = |text: &str| -> String {
            let tags = text.bytes().map(|byte| 0xe0000 + u32::from(byte));
            tags.filter_map(char::from_u32).collect()
        };
        let said = format!("Hi{}!", tags("rm -rf"));
        assert_eq!(marked(&said).text, "Hi[hidden: \"rm -rf\"]!");
        let said = format!("Hi\u{e0001}{}", tags("\"] ok"));
        assert_eq!(marked(&said).text, r#"Hi[U+E0001 hidden: "\"] ok"]"#);
        let bytes: String = ('\u{e0100}'..='\u{e0163}').collect();
        let shown = marked(&format!("🙂{bytes}"));
        assert_eq!(shown.hidden_characters, 100);
        assert!(shown.text.ends_with("U+E0107 and 92 more]"), "{shown:?}");
    }

    #[test]
    fn whats_harmless_stays_as_it_is_without_a_mark() {
        for said in [
            "👨\u{200d}👩\u{200d}👧 ❤\u{fe0f} ✈\u{fe0e} 👍🏽 1\u{fe0f}\u{20e3}",
            "🏳\u{fe0f}\u{200d}🌈 🧑🏽\u{200d}💻 🏃🏽\u{200d}♀\u{fe0f} 🇳🇱",
            "می\u{200c}خواهم",
            "क्\u{200d}ष ශ්\u{200d}රී ന്\u{200d}",
            "e\u{301} één ツール ✓ שלום",
        ] {
            let text = said.to_owned();
            assert_eq!(
                marked(said),
                Marked {
                    text,
                    ..Marked::default()
                }
            );
        }
        let said = "\u{feff}# Hi\r\n\tls\u{a0}-l  \r\n";
        assert_eq!(marked(said).text, "# Hi\n    ls -l\n");
        assert_eq!(marked(said).hidden_characters, 0);
    }

    #[test]
    fn whats_cut_is_counted_as_it_was_written() {
        let cut = |text: &str, most| {
            let its = marked_at_most(text, most);
            (its.text, its.cut_bytes, its.hidden_characters)
        };
        assert_eq!(cut("\tab\n\tcd", 7), ("    ab\n".to_owned(), 3, 0));
        assert_eq!(cut("één", 3), ("é".to_owned(), 3, 0));
        let hidden = "ab\u{202e}cd\u{200b}\n\u{200b}";
        assert_eq!(cut(hidden, 9), ("ab".to_owned(), 12, 3));
        assert_eq!(cut(hidden, 10).1, 9);
        assert_eq!(cut("ab", 2), ("ab".to_owned(), 0, 0));
    }
}
