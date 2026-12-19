use std::{cmp::Reverse, collections::BTreeSet};
use url::form_urlencoded;

pub const HIDDEN: &str = "•••";
const LONG_ENOUGH_ALONE: usize = 8;

#[derive(Clone, Default)]
pub struct Hidden(Vec<String>);

impl Hidden {
    pub fn new<'a>(secrets: impl IntoIterator<Item = &'a String>) -> Self {
        let mut all = BTreeSet::new();
        for secret in secrets {
            let whole = secret.trim();
            let parts = whole.split_whitespace();
            let parts = parts.filter(|part| part.len() >= LONG_ENOUGH_ALONE);
            for it in std::iter::once(whole).chain(parts) {
                all.extend(ways_to_write(it));
            }
        }
        all.remove("");
        let mut all: Vec<_> = all.into_iter().collect();
        all.sort_by_key(|it| Reverse(it.len()));
        Self(all)
    }

    pub fn out_of(&self, text: &str) -> String {
        let hide = |text: String, secret: &String| text.replace(secret, HIDDEN);
        self.0.iter().fold(text.to_owned(), hide)
    }
}

fn ways_to_write(secret: &str) -> [String; 3] {
    let in_an_address = form_urlencoded::byte_serialize(secret.as_bytes());
    let in_quotes = serde_json::Value::from(secret).to_string();
    let in_json = in_quotes[1..in_quotes.len() - 1].to_owned();
    [secret.to_owned(), in_an_address.collect(), in_json]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn without(secrets: &[&str], text: &str) -> String {
        let secrets: Vec<_> = secrets.iter().map(ToString::to_string).collect();
        Hidden::new(&secrets).out_of(text)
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
        assert_eq!(
            without(&["a+b/c d"], r#"GET /?key=a%2Bb%2Fc+d {"key":"a+b/c d"}"#),
            r#"GET /?key=••• {"key":"•••"}"#
        );
        assert_eq!(
            without(&["two\"quotes\""], r#"{"k":"two\"quotes\""}"#),
            r#"{"k":"•••"}"#
        );
    }

    #[test]
    fn one_that_holds_another_goes_whole() {
        assert_eq!(without(&["abc", "abcdef"], "it's abcdef"), "it's •••");
    }

    #[test]
    fn nothing_is_hidden_without_a_secret() {
        assert_eq!(without(&["", " "], "a b"), "a b");
        assert_eq!(without(&["Bearer x"], "Bearer of news"), "Bearer of news");
    }
}
