use axum::body::{Body, BodyDataStream, Bytes};
use futures_core::Stream;
use std::{
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};

const MAX_COMMAND_BYTES: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
enum Parsed {
    Incomplete,
    Invalid,
    Refs(Vec<String>),
}

fn parse_commands(sent: &[u8]) -> Parsed {
    let (mut rest, mut refs) = (sent, vec![]);
    loop {
        let Some((size, after)) = rest.split_at_checked(4) else {
            return Parsed::Incomplete;
        };
        let size = str::from_utf8(size).ok().filter(|size| is_hex(size));
        let size = size.and_then(|size| usize::from_str_radix(size, 16).ok());
        let size = match size {
            Some(0) => return Parsed::Refs(refs),
            Some(size) if size > 4 => size - 4,
            _ => return Parsed::Invalid,
        };
        let Some((line, after)) = after.split_at_checked(size) else {
            return Parsed::Incomplete;
        };
        rest = after;
        let line = line.split(|byte| *byte == 0).next().unwrap_or_default();
        let Ok(line) = str::from_utf8(line) else {
            return Parsed::Invalid;
        };
        let line = line.strip_suffix('\n').unwrap_or(line);
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["shallow", _] => {}
            [old, new, name] if is_commit_id(old) && is_commit_id(new) => {
                refs.push(name.to_owned());
            }
            _ => return Parsed::Invalid,
        }
    }
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && is_hex(text)
}

struct ReplayedBody {
    first: Option<Bytes>,
    rest: BodyDataStream,
}

impl Stream for ReplayedBody {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.first.take() {
            Some(first) => Poll::Ready(Some(Ok(first))),
            None => Pin::new(&mut self.rest).poll_next(cx),
        }
    }
}

pub async fn read_refs(body: Body) -> Option<(Vec<String>, Body)> {
    let (mut sent, mut rest) = (vec![], body.into_data_stream());
    loop {
        match parse_commands(&sent) {
            Parsed::Refs(refs) => {
                let first = Some(sent.into());
                return Some((refs, Body::from_stream(ReplayedBody { first, rest })));
            }
            Parsed::Incomplete if sent.len() < MAX_COMMAND_BYTES => {}
            Parsed::Incomplete | Parsed::Invalid => return None,
        }
        let next = poll_fn(|cx| Pin::new(&mut rest).poll_next(cx)).await;
        sent.extend_from_slice(&next?.ok()?);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> String {
        format!("{:04x}{text}", text.len() + 4)
    }

    #[test]
    fn what_a_push_would_change_is_read_before_its_sent() {
        let (old, new) = ("0".repeat(40), "a".repeat(40));
        let one = line(&format!(
            "{old} {new} refs/heads/meh/fix\0 report-status agent=git"
        ));
        let two = line(&format!("{old} {new} refs/heads/main\n"));
        let both = format!("{one}{two}0000PACK…");
        let names = |names: &[&str]| Parsed::Refs(names.iter().map(ToString::to_string).collect());
        assert_eq!(
            parse_commands(both.as_bytes()),
            names(&["refs/heads/meh/fix", "refs/heads/main"])
        );
        assert_eq!(parse_commands(b"0000"), names(&[]));
        let shallow = format!("{}{one}0000", line(&format!("shallow {new}")));
        assert_eq!(
            parse_commands(shallow.as_bytes()),
            names(&["refs/heads/meh/fix"])
        );
        for end in 0..one.len() + two.len() {
            assert_eq!(
                parse_commands(&both.as_bytes()[..end]),
                Parsed::Incomplete,
                "{end}"
            );
        }
        for odd in ["zzzz", "0004", "0001", &line("push-cert\0 agent=git")] {
            assert_eq!(parse_commands(odd.as_bytes()), Parsed::Invalid, "{odd}");
        }
    }

    #[test]
    fn a_name_is_read_the_way_git_reads_it() {
        let (old, new) = ("0".repeat(40), "a".repeat(40));
        let named = |name: &str| {
            let sent = format!("{}0000", line(&format!("{old} {new} {name}")));
            parse_commands(sent.as_bytes())
        };
        for name in [
            "refs/heads/meh/fix\u{a0}",
            "refs/heads/meh/fix\t",
            "refs/heads/meh/fix\r",
        ] {
            assert_eq!(named(name), Parsed::Refs(vec![name.to_owned()]), "{name:?}");
        }
        assert_eq!(named("refs/heads/meh/fix "), Parsed::Invalid);
        let own = format!("{old} {new} refs/heads/meh/fix");
        let signed = format!("+{:03x}{own}0000", own.len() + 4);
        assert_eq!(parse_commands(signed.as_bytes()), Parsed::Invalid);
    }
}
