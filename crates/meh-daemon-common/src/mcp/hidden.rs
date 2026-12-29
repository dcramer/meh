use super::Token;
use meh_link::text_sanitize;
use regex::Regex;
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::VecDeque,
    fmt::Write,
    sync::{Arc, Mutex},
};

pub const HIDDEN: &str = "•••";
const LONG_ENOUGH_ALONE: usize = 8;
const MOST_TOKENS: usize = 4;
const LONGEST_WAY_TO_WRITE_ONE: usize = 12;

#[derive(Clone, Default)]
pub struct Hidden(Arc<Mutex<Known>>);

pub struct Start {
    pub text: String,
    pub read: usize,
    pub is_cut: bool,
}

#[derive(Default)]
struct Known {
    secrets: Vec<String>,
    tokens: VecDeque<String>,
    written: Option<Regex>,
    longest: usize,
}

impl Hidden {
    pub fn new<'a>(secrets: impl IntoIterator<Item = &'a String>, token: Option<&Token>) -> Self {
        let mut known = Known {
            secrets: secrets.into_iter().cloned().collect(),
            tokens: token.into_iter().flat_map(Token::as_its_sent).collect(),
            ..Known::default()
        };
        known.learn_how_theyre_written();
        Self(Arc::new(Mutex::new(known)))
    }

    pub fn also(&self, token: &str) {
        let mut known = self.0.lock().unwrap();
        if known.tokens.iter().any(|its| its == token) {
            return;
        }
        known.tokens.push_back(token.to_owned());
        while known.tokens.len() > MOST_TOKENS {
            known.tokens.pop_front();
        }
        known.learn_how_theyre_written();
    }

    pub fn out_of(&self, text: &str) -> String {
        self.0.lock().unwrap().out_of(&text_sanitize::lines(text))
    }

    pub fn leave(&self, answer: &mut Value) {
        self.0.lock().unwrap().leave(answer);
    }

    pub fn out_of_at_most(&self, text: &str, most: usize) -> Start {
        let known = self.0.lock().unwrap();
        let reaches = text.char_indices().nth(most + known.longest);
        let read = reaches.map_or(text.len(), |(end, _)| end);
        let said = known.out_of(&text_sanitize::lines(&text[..read]));
        let length = said.chars().count();
        let is_cut = reaches.is_some() || length > most;
        let may_be_half_of_one = reaches.map_or(0, |_| known.longest);
        let kept = most.min(length.saturating_sub(may_be_half_of_one));
        let text = match is_cut {
            true => format!("{}…", said.chars().take(kept).collect::<String>()),
            false => said,
        };
        Start { text, read, is_cut }
    }

    pub fn out_of_the_start_of(&self, longer: &str) -> String {
        let known = self.0.lock().unwrap();
        let text = known.out_of(&text_sanitize::lines(longer));
        let may_be_half_of_one = known.longest;
        let kept = text.chars().count().saturating_sub(may_be_half_of_one);
        let kept: String = text.chars().take(kept).collect();
        format!("{kept}…")
    }
}

impl Known {
    fn learn_how_theyre_written(&mut self) {
        let mut all = vec![];
        for secret in self.secrets.iter().chain(&self.tokens) {
            let seen = text_sanitize::lines(secret);
            for whole in [secret.trim(), seen.trim()] {
                let parts: Vec<_> = whole.split_whitespace().collect();
                let after_a_word_like_bearer = match parts[..] {
                    [_, key] => Some(key),
                    _ => None,
                };
                let parts = parts.into_iter();
                let parts = parts.filter(|part| part.len() >= LONG_ENOUGH_ALONE);
                let all_parts = parts.chain(after_a_word_like_bearer).chain([whole]);
                all.extend(all_parts.map(str::to_owned));
            }
        }
        all.retain(|it| !it.is_empty());
        all.sort_by(|one, other| other.len().cmp(&one.len()).then(one.cmp(other)));
        all.dedup();
        self.longest = all
            .iter()
            .map(|it| longest_way_to_write(it))
            .max()
            .unwrap_or(0);
        let ways: Vec<_> = all.iter().map(|it| every_way_to_write(it)).collect();
        self.written = (!ways.is_empty()).then(|| {
            let any = regex::RegexBuilder::new(&ways.join("|"))
                .size_limit(usize::MAX)
                .build();
            any.expect("everything in it is escaped")
        });
    }

    fn out_of(&self, text: &str) -> String {
        let without = self.without(text);
        without.unwrap_or_else(|| text.to_owned())
    }

    fn without(&self, text: &str) -> Option<String> {
        match self.written.as_ref()?.replace_all(text, HIDDEN) {
            Cow::Borrowed(_) => None,
            Cow::Owned(without) => Some(without),
        }
    }

    fn leave(&self, answer: &mut Value) {
        match answer {
            Value::String(text) => {
                if let Some(without) = self.without(text) {
                    *text = without;
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|it| self.leave(it)),
            Value::Object(all) => {
                all.values_mut().for_each(|it| self.leave(it));
                let named = all
                    .keys()
                    .filter_map(|name| Some((name.clone(), self.without(name)?)));
                for (name, without) in named.collect::<Vec<_>>() {
                    if let Some(it) = all.remove(&name) {
                        all.insert(without, it);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

fn is_never_escaped(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
}

fn longest_way_to_write(secret: &str) -> usize {
    let each = secret.chars().map(|c| match is_never_escaped(c) {
        true => 1,
        false => LONGEST_WAY_TO_WRITE_ONE,
    });
    each.sum()
}

fn every_way_to_write(secret: &str) -> String {
    let all: String = secret.chars().map(ways_to_write_one).collect();
    match secret.len() < LONG_ENOUGH_ALONE {
        true => format!(r"\b{{start-half}}{all}\b{{end-half}}"),
        false => all,
    }
}

fn ways_to_write_one(c: char) -> String {
    let itself = regex::escape(c.encode_utf8(&mut [0; 4]));
    if is_never_escaped(c) {
        return itself;
    }
    let (mut in_an_address, mut in_json) = (String::new(), String::new());
    for byte in c.encode_utf8(&mut [0; 4]).bytes() {
        let _ = write!(in_an_address, "%{byte:02x}");
    }
    for unit in c.encode_utf16(&mut [0; 2]) {
        let _ = write!(in_json, r"\\u{unit:04x}");
    }
    let shorter = match c {
        ' ' => r"\+|",
        '"' => r#"\\"|"#,
        '\\' => r"\\\\|",
        '/' => r"\\/|",
        _ => "",
    };
    format!("(?:{shorter}{itself}|(?i:{in_an_address}|{in_json}))")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(secrets: &[&str]) -> Hidden {
        let secrets: Vec<_> = secrets.iter().map(ToString::to_string).collect();
        Hidden::new(&secrets, None)
    }

    fn without(secrets: &[&str], text: &str) -> String {
        hidden(secrets).out_of(text)
    }

    #[test]
    fn every_secret_is_taken_out_however_its_written() {
        assert_eq!(
            without(&["ntn-12"], "bad token ntn-12, ntn-12"),
            "bad token •••, •••"
        );
        assert_eq!(without(&["Bearer sk-live-123"], "no sk-live-123"), "no •••");
        assert_eq!(
            without(&["Bearer sk-live-123"], "Authorization: Bearer sk-live-123"),
            "Authorization: •••"
        );
        for written in [
            "a+b/c d=é",
            "a%2Bb%2Fc+d%3D%C3%A9",
            "a%2bb%2fc%20d%3d%c3%a9",
            "a%2bb/c%20d=é",
            r"a+b\/c d=\u00e9",
        ] {
            let text = format!("GET /?key={written}&page=2");
            let hidden = without(&["a+b/c d=é"], &text);
            assert_eq!(hidden, "GET /?key=•••&page=2", "{written}");
        }
        assert_eq!(
            without(&[r#"two"quotes\"#], r#"{"k":"two\"quotes\\"}"#),
            r#"{"k":"•••"}"#
        );
    }

    #[test]
    fn one_with_a_character_nobody_sees_is_taken_out_too() {
        for (secret, said) in [
            ("ntn-\u{200b}secret-1", "bad key ntn-secret-1"),
            ("ntn-\u{200b}secret-1", "bad key ntn-\u{200b}secret-1"),
            ("ntn-\u{200b}secret-1", "bad key ntn-%E2%80%8Bsecret-1"),
            ("ntn-secret-1", "bad key ntn-\u{feff}secret-1"),
        ] {
            assert_eq!(without(&[secret], said), "bad key •••", "{said:?}");
        }
    }

    #[test]
    fn one_that_holds_another_goes_whole() {
        assert_eq!(without(&["abc", "abcdef"], "it's abcdef"), "it's •••");
        let both = ["abcdefgh", "abcdefghij"];
        assert_eq!(without(&both, "it's abcdefghij"), "it's •••");
    }

    #[test]
    fn a_short_one_is_only_taken_out_as_a_whole_word() {
        let said = "cannot read a database, is_a=true, untrue";
        assert_eq!(
            without(&["a", "true"], said),
            "cannot read ••• database, is_a=•••, untrue"
        );
        assert_eq!(without(&["abcdefgh"], "xabcdefghx"), "x•••x");
        assert_eq!(
            without(
                &["Bearer abc1234"],
                "Bearer: bad token abc1234, not abc12345"
            ),
            "Bearer: bad token •••, not abc12345"
        );
    }

    #[test]
    fn nothing_is_hidden_without_a_secret() {
        assert_eq!(without(&["", " "], "a b"), "a b");
        assert_eq!(without(&["Bearer x"], "Bearer of news"), "Bearer of news");
        let phrase = ["open the door"];
        assert_eq!(without(&phrase, "the door"), "the door");
    }

    #[test]
    fn a_token_is_still_taken_out_after_its_renewed() {
        let hidden = hidden(&["first-secret"]);
        for number in 1..=20 {
            hidden.also(&format!("token-number-{number}"));
        }
        assert_eq!(
            hidden.out_of("first-secret token-number-19 token-number-20"),
            "••• ••• •••"
        );
        assert_eq!(hidden.0.lock().unwrap().tokens.len(), MOST_TOKENS);
    }

    #[test]
    fn half_of_one_at_the_end_of_what_was_cut_is_gone() {
        let secret = "ntn-secret/one";
        for half in 0..=secret.len() {
            let start = format!("{} {}", "x".repeat(100), &secret[..half]);
            let said = hidden(&[secret]).out_of_the_start_of(&start);
            assert!(!said.contains('n') && said.ends_with('…'), "{said}");
            assert!(said.starts_with("xxxx"));
        }
        assert_eq!(hidden(&[]).out_of_the_start_of("abc"), "abc…");
    }
    #[test]
    fn one_across_the_end_of_whats_kept_is_gone() {
        let secret = "ntn-secret/one";
        for before in 0..=60 {
            let text = format!("{}{secret} {}", "x".repeat(before), "y".repeat(before));
            let its = hidden(&[secret]).out_of_at_most(&text, 40);
            assert!(!its.text.contains('n'), "{before}: {}", its.text);
            assert!(its.text.chars().count() <= 41);
            assert_eq!(its.is_cut, its.text.ends_with('…'));
        }
        let short = hidden(&[secret]).out_of_at_most(&format!("no {secret}"), 40);
        assert_eq!((&*short.text, short.is_cut), ("no •••", false));
        let long = hidden(&[secret]).out_of_at_most(&"x".repeat(1_000_000), 40);
        assert!(long.read < 300);
        assert_eq!(hidden(&[]).out_of_at_most("abcd", 3).text, "abc…");
    }
}
