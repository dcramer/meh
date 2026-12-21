use axum::{
    body::{Body, BodyDataStream, Bytes},
    http::Method,
};
use futures_core::Stream;
use serde::Deserialize;
use std::{
    collections::HashSet,
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};
use url::Url;

const LARGEST_READ: usize = 1024 * 1024;
const GRAPHQL: &str = "/graphql";
const GITS_FETCH: &str = "/git-upload-pack";

#[derive(Debug, PartialEq, Eq)]
enum Does {
    Asks,
    Changes(Vec<String>),
    CantTell,
}

#[derive(Clone, Copy, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Mark(u8),
    Spread,
}

struct Tokens<'a> {
    text: &'a str,
}

impl<'a> Tokens<'a> {
    fn skips_to(&mut self, end: &str, escaped: impl Fn(&[u8]) -> usize) {
        let bytes = self.text.as_bytes();
        let mut at = 0;
        while at < bytes.len() && !bytes[at..].starts_with(end.as_bytes()) {
            at += escaped(&bytes[at..]).max(1);
        }
        self.text = self.text.get(at + end.len()..).unwrap_or_default();
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        const QUOTES: &str = "\"\"\"";
        const DOTS: &str = "...";
        loop {
            let is_nothing = |c: char| c.is_whitespace() || matches!(c, ',' | '\u{feff}');
            self.text = self.text.trim_start_matches(is_nothing);
            let first = self.text.chars().next()?;
            if first == '#' {
                let ends = self.text.find(['\n', '\r']);
                self.text = &self.text[ends.unwrap_or(self.text.len())..];
            } else if let Some(rest) = self.text.strip_prefix(QUOTES) {
                self.text = rest;
                let escaped = |rest: &[u8]| usize::from(rest.starts_with(b"\\\"\"\"")) * 4;
                self.skips_to(QUOTES, escaped);
            } else if let Some(rest) = self.text.strip_prefix('"') {
                self.text = rest;
                self.skips_to("\"", |rest| usize::from(rest[0] == b'\\') * 2);
            } else if let Some(rest) = self.text.strip_prefix(DOTS) {
                self.text = rest;
                return Some(Token::Spread);
            } else {
                let is_a_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
                let ends = self.text.find(|c| !is_a_name(c));
                let (name, rest) = self.text.split_at(ends.unwrap_or(self.text.len()));
                if name.is_empty() {
                    self.text = &self.text[first.len_utf8()..];
                    let mark = u8::try_from(first).unwrap_or_default();
                    return Some(Token::Mark(mark));
                }
                self.text = rest;
                return Some(Token::Name(name));
            }
        }
    }
}

struct Operation<'a> {
    name: Option<&'a str>,
    is_a_change: bool,
    is_clear: bool,
    known: HashSet<&'a str>,
    names: Vec<String>,
}

impl<'a> Operation<'a> {
    fn begins(kind: Token<'a>, next: Option<&Token<'a>>) -> Option<Self> {
        let is_a_change = match kind {
            Token::Name("mutation") => true,
            Token::Name("query" | "subscription") | Token::Mark(b'{') => false,
            _ => return None,
        };
        let name = match (kind, next) {
            (Token::Name(_), Some(Token::Name(name))) => Some(*name),
            _ => None,
        };
        Some(Self {
            name,
            is_a_change,
            is_clear: true,
            known: HashSet::new(),
            names: vec![],
        })
    }

    fn changes(&mut self, name: &'a str) {
        if self.known.insert(name) {
            self.names.push(name.to_owned());
        }
    }

    fn does(self) -> Does {
        match (self.is_a_change, self.is_clear && !self.names.is_empty()) {
            (false, _) => Does::Asks,
            (true, true) => Does::Changes(self.names),
            (true, false) => Does::CantTell,
        }
    }
}

fn what_it_does(query: &str, runs: Option<&str>) -> Does {
    let Some(all) = operations(query) else {
        return Does::CantTell;
    };
    let mut its = all
        .into_iter()
        .filter(|its| runs.is_none() || its.name == runs);
    match (its.next(), its.next()) {
        (Some(only), None) => only.does(),
        _ => Does::CantTell,
    }
}

fn operations(query: &str) -> Option<Vec<Operation<'_>>> {
    let all: Vec<_> = Tokens { text: query }.collect();
    let (mut parentheses, mut braces) = (0_usize, 0_usize);
    let mut begins = true;
    let mut found = vec![];
    let mut now: Option<Operation> = None;
    for (at, token) in all.iter().enumerate() {
        if begins {
            now = Operation::begins(*token, all.get(at + 1));
            begins = false;
        }
        let changes = now.as_mut().filter(|its| its.is_a_change && braces == 1);
        match token {
            Token::Mark(b'(') => parentheses += 1,
            Token::Mark(b')') => parentheses = parentheses.checked_sub(1)?,
            _ if parentheses > 0 => {}
            Token::Mark(b'{') => braces += 1,
            Token::Mark(b'}') => {
                braces = braces.checked_sub(1)?;
                if braces == 0 {
                    found.extend(now.take());
                    begins = true;
                }
            }
            Token::Spread => {
                if let Some(its) = changes {
                    its.is_clear = false;
                }
            }
            Token::Name(name) => {
                let before = at.checked_sub(1).map(|at| all[at]);
                let is_an_alias = all.get(at + 1) == Some(&Token::Mark(b':'));
                let is_its = before != Some(Token::Mark(b'@')) && !is_an_alias;
                if let Some(its) = changes.filter(|_| is_its) {
                    its.changes(name);
                }
            }
            Token::Mark(_) => {}
        }
    }
    begins.then_some(found)
}

struct Again {
    first: Option<Bytes>,
    rest: BodyDataStream,
}

impl Stream for Again {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.first.take() {
            Some(first) => Poll::Ready(Some(Ok(first))),
            None => Pin::new(&mut self.rest).poll_next(cx),
        }
    }
}

async fn reads(body: Body) -> Result<(Bytes, Body), axum::Error> {
    let (mut read, mut rest) = (vec![], body.into_data_stream());
    while read.len() <= LARGEST_READ {
        match poll_fn(|cx| Pin::new(&mut rest).poll_next(cx)).await {
            Some(more) => read.extend_from_slice(&more?),
            None => {
                let read = Bytes::from(read);
                return Ok((read.clone(), Body::from(read)));
            }
        }
    }
    let first = Some(read.into());
    Ok((Bytes::new(), Body::from_stream(Again { first, rest })))
}

pub async fn what_changes(
    method: &Method,
    at: &Url,
    body: Body,
) -> Result<(Option<String>, Body), axum::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Asked {
        query: String,
        operation_name: Option<String>,
    }
    let only_asks = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if only_asks || at.path().ends_with(GITS_FETCH) {
        return Ok((None, body));
    }
    let host = at.host_str().unwrap_or_default();
    let address = format!("{method} {host}{}", at.path());
    if !at.path().ends_with(GRAPHQL) {
        return Ok((Some(address), body));
    }
    let (read, body) = reads(body).await?;
    let asked = serde_json::from_slice::<Asked>(&read);
    let does = asked.map_or(Does::CantTell, |asked| {
        what_it_does(&asked.query, asked.operation_name.as_deref())
    });
    let changes = match does {
        Does::Asks => None,
        Does::Changes(names) => Some(names.join(", ")),
        Does::CantTell => Some(address),
    };
    Ok((changes, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_question_is_told_from_a_change_wherever_it_hides() {
        for asks in [
            "{ viewer { login } }",
            "query mutation { viewer { login } }",
            "query A($a: In = {mutation: \"{\"}) { addComment(input: {a: $a}) { id } }",
            "# mutation { addComment }\nquery { a(b: \"mutation { c }\") }",
            "query { a(b: \"\"\"\n } mutation { c \\\"\"\" \"\"\") }",
            "query { a(b: \"\"\"\\\\\"\"\" } mutation { c } # \"\"\") }",
            "fragment mutation on A { b } query { ...mutation }",
        ] {
            assert_eq!(what_it_does(asks, None), Does::Asks, "{asks}");
        }
        for (changes, names) in [
            ("mutation{addComment(input:{}){id}}", "addComment"),
            (
                "mutation A($b: C = {d: 1}) @e(f: 1) { g: addComment(input: $b) @h { i } closeIssue }",
                "addComment, closeIssue",
            ),
            ("mutation { d: addStar { e } f: addStar { e } }", "addStar"),
            (
                "fragment A on B { c } mutation { mergeIt { ...A } }",
                "mergeIt",
            ),
        ] {
            let does = what_it_does(changes, None);
            let Does::Changes(its) = does else {
                panic!("{changes}: {does:?}");
            };
            assert_eq!(its.join(", "), names);
        }
        for unclear in [
            "",
            "mutation { ...A } fragment A on Mutation { addComment }",
            "mutation { addComment",
            "query { a } } mutation { b }",
            "mutation",
            "mutation {}",
            "query A { b } mutation C { addStar }",
            "fragment A on B { c }",
        ] {
            assert_eq!(what_it_does(unclear, None), Does::CantTell, "{unclear}");
        }
    }

    #[test]
    fn only_the_one_that_was_chosen_counts() {
        let all = "query A { b } mutation C { addStar { e } } mutation D($f: G) { closeIssue } \
                   mutation H { ...I } fragment I on Mutation { addComment } { j } \
                   mutation K { l } mutation K { m }";
        for (runs, does) in [
            (Some("A"), Does::Asks),
            (Some("C"), Does::Changes(vec!["addStar".to_owned()])),
            (Some("D"), Does::Changes(vec!["closeIssue".to_owned()])),
            (Some("H"), Does::CantTell),
            (Some("I"), Does::CantTell),
            (Some("K"), Does::CantTell),
            (Some("N"), Does::CantTell),
            (Some(""), Does::CantTell),
            (None, Does::CantTell),
        ] {
            assert_eq!(what_it_does(all, runs), does, "{runs:?}");
        }
        let one = "mutation C { addStar }";
        assert_eq!(what_it_does(one, Some("D")), Does::CantTell);
    }

    #[tokio::test]
    async fn what_was_read_is_still_sent_whole() {
        let at: Url = "https://acme.dev/graphql".parse().unwrap();
        let long = "a".repeat(2 * LARGEST_READ);
        let address = "POST acme.dev/graphql";
        for (sent, named) in [
            (json!({"query": "{ a }"}).to_string(), None),
            (
                json!({"query": "mutation { b }", "variables": {}}).to_string(),
                Some("b"),
            ),
            (
                json!({"query": "mutation B { b } query C { c }", "operationName": "C"})
                    .to_string(),
                None,
            ),
            (
                json!({"query": "mutation B { b } query C { c }", "operationName": "B"})
                    .to_string(),
                Some("b"),
            ),
            (
                json!({"query": "mutation B { b } query C { c }", "operationName": null})
                    .to_string(),
                Some(address),
            ),
            (
                json!({"query": "mutation { b }", "operationName": 1}).to_string(),
                Some(address),
            ),
            (
                json!({"query": "mutation { b }", "c": long}).to_string(),
                Some(address),
            ),
            (
                "{\"query\": \"{ a }\", \"query\": \"mutation { b }\"}".to_owned(),
                Some(address),
            ),
            (json!([{"query": "{ a }"}]).to_string(), Some(address)),
        ] {
            let whole = Bytes::from(sent.clone());
            let chunks = whole.chunks(100_000).map(Bytes::copy_from_slice);
            let chunks: Vec<_> = chunks.collect();
            let mut chunks = chunks.into_iter();
            let body = Body::from_stream(Chunks(move || chunks.next()));
            let (what, body) = what_changes(&Method::POST, &at, body).await.unwrap();
            assert_eq!(what.as_deref(), named);
            let left = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            assert!(left == sent, "it was changed on the way");
        }
    }

    struct Chunks<F>(F);

    impl<F: FnMut() -> Option<Bytes> + Unpin> Stream for Chunks<F> {
        type Item = Result<Bytes, axum::Error>;

        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Poll::Ready((self.0)().map(Ok))
        }
    }

    #[tokio::test]
    async fn a_fetch_by_git_changes_nothing_and_a_push_does() {
        let named = async |method: Method, url: &str| {
            let at = url.parse().unwrap();
            let what = what_changes(&method, &at, Body::empty()).await;
            what.unwrap().0
        };
        let git = "https://acme.dev/a/b.git/git-upload-pack";
        assert_eq!(named(Method::POST, git).await, None);
        let push = named(
            Method::POST,
            "https://acme.dev/a/b.git/git-receive-pack?c=d",
        )
        .await;
        assert_eq!(
            push.as_deref(),
            Some("POST acme.dev/a/b.git/git-receive-pack")
        );
        assert_eq!(named(Method::GET, "https://acme.dev/graphql").await, None);
    }
}
