use crate::files::safe;
use meh_proto::{
    content::{Block, Data, MODEL, frame::is_domain},
    event::{Event, EventKind},
    id::ThreadId,
};

#[derive(Debug, PartialEq)]
pub struct Frame<'a> {
    pub data: &'a Data,
    pub domains: &'a [String],
    pub holds: Holds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    App,
    ShownPage,
    Model,
}

pub fn at<'a>(path: &str, open: ThreadId, events: &'a [Event]) -> Option<Frame<'a>> {
    let mut parts = path.trim_start_matches('/').split('/');
    let thread: ThreadId = parts.next()?.parse().ok()?;
    let (seq, index) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    if thread != open || parts.next().is_some() {
        return None;
    }
    let block = block(events, seq, index)?;
    frame(block)
}

pub fn reaches(domain: &str, host: &str, port: u16) -> bool {
    if !is_domain(domain) {
        return false;
    }
    let (domain, host) = (domain.to_ascii_lowercase(), host.to_ascii_lowercase());
    let at = domain.split_once("://").map_or("", |(_, at)| at);
    let (at, its_port) = at.split_once(':').unwrap_or((at, "443"));
    let is_it = match at.strip_prefix("*.") {
        Some(parent) => host
            .strip_suffix(parent)
            .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
        None => host == at,
    };
    is_it && its_port.parse() == Ok(port)
}

pub fn blocks(event: &Event) -> &[Block] {
    match &event.kind {
        EventKind::UserMessage { content, .. }
        | EventKind::MessageEdited { content, .. }
        | EventKind::AgentMessage { content, .. }
        | EventKind::Replied { content, .. }
        | EventKind::Shown { content, .. }
        | EventKind::ScreenUsed { content, .. } => content,
        EventKind::Step(step) => &step.result,
        _ => &[],
    }
}

pub fn block(events: &[Event], seq: u64, index: usize) -> Option<&Block> {
    let at = events.binary_search_by_key(&seq, |event| event.seq).ok()?;
    blocks(&events[at]).get(index)
}

fn frame(block: &Block) -> Option<Frame<'_>> {
    let (data, domains, holds) = match block {
        Block::App { html, domains, .. } => (html, &domains[..], Holds::App),
        Block::Resource { mime, data, .. } => match mime.split(';').next()? {
            "text/html" => (data, &[][..], Holds::ShownPage),
            MODEL => (data, &[][..], Holds::Model),
            _ => return None,
        },
        _ => return None,
    };
    Some(Frame {
        data,
        domains,
        holds,
    })
}

pub fn name(block: &Block) -> String {
    let last = |uri: &str| {
        let path = uri
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/');
        decode(path.rsplit('/').next().unwrap_or(path))
    };
    match block {
        Block::Image { name, .. } => name.clone().unwrap_or_else(|| "Image".into()),
        Block::Audio { .. } => "Audio".into(),
        Block::Resource { uri, .. } => last(uri),
        Block::ResourceLink { name, uri, .. } => {
            if name.is_empty() {
                last(uri)
            } else {
                name.clone()
            }
        }
        Block::App { uri, .. } => {
            let name = last(uri).trim_end_matches(".html").replace(['-', '_'], " ");
            let mut letters = name.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
        Block::Structured { .. } => "Data".into(),
        Block::Text { .. } => "Text".into(),
    }
}

fn decode(text: &str) -> String {
    let mut bytes = vec![];
    let mut rest = text.as_bytes();
    while let [first, more @ ..] = rest {
        let hex = more.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
        match hex
            .filter(|_| *first == b'%')
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            Some(byte) => {
                bytes.push(byte);
                rest = &more[2..];
            }
            None => {
                bytes.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

pub fn file_name(block: &Block) -> String {
    let ending = |mime: &str| match mime.split(';').next().unwrap_or_default() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "text/html" => "html",
        "text/markdown" => "md",
        "text/csv" => "csv",
        "application/json" => "json",
        "application/pdf" => "pdf",
        "audio/wav" => "wav",
        MODEL => "glb",
        "audio/mpeg" => "mp3",
        _ => "txt",
    };
    let last = |uri: &str| {
        uri.rsplit('/')
            .next()
            .filter(|name| name.contains('.'))
            .map(str::to_owned)
    };
    let safe = |name: String| safe(&name);
    match block {
        Block::Image {
            name: Some(name), ..
        } if name.contains('.') => safe(name.clone()),
        Block::Image { mime, name, .. } => safe(format!(
            "{}.{}",
            name.as_deref().unwrap_or("image"),
            ending(mime)
        )),
        Block::Audio { mime, .. } => format!("audio.{}", ending(mime)),
        Block::Resource { uri, mime, .. } => {
            safe(last(uri).unwrap_or_else(|| format!("{}.{}", name(block), ending(mime))))
        }
        Block::App { server, .. } => safe(format!("{server}.html")),
        Block::Structured { .. } => "data.json".into(),
        Block::Text { .. } | Block::ResourceLink { .. } => "text.txt".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::MessageId;

    #[test]
    fn a_domain_covers_only_itself() {
        for (domain, host, port) in [
            ("https://api.acme.dev", "API.acme.dev", 443),
            ("wss://a.b:8443", "a.b", 8443),
            ("https://*.acme.dev", "x.y.acme.dev", 443),
        ] {
            assert!(reaches(domain, host, port), "{domain} {host}");
        }
        for (domain, host, port) in [
            ("https://api.acme.dev", "acme.dev", 443),
            ("https://api.acme.dev", "api.acme.dev", 80),
            ("https://*.acme.dev", "acme.dev", 443),
            ("https://*.acme.dev", ".acme.dev", 443),
            ("https://*.acme.dev", "evilacme.dev", 443),
            ("https://acme.dev", "acme.dev.evil.dev", 443),
            ("*", "evil.dev", 443),
        ] {
            assert!(!reaches(domain, host, port), "{domain} {host}");
        }
    }

    #[test]
    fn a_frame_is_only_served_from_the_open_thread() {
        let html = || Data::Text("<p>hi".into());
        let content = vec![
            Block::Text {
                text: "Here".into(),
            },
            Block::Resource {
                uri: "meh://shown/a".into(),
                mime: "text/html".into(),
                data: html(),
            },
            Block::Resource {
                uri: "meh://shown/pawn.glb".into(),
                mime: MODEL.into(),
                data: Data::Base64(String::new()),
            },
            Block::App {
                server: "board".into(),
                leads: None,
                uri: "ui://board/a".into(),
                html: html(),
                domains: vec!["https://api.acme.dev".into()],
                input: serde_json::Value::Null,
                result: serde_json::Value::Null,
                given: None,
            },
        ];
        let events = [Event {
            seq: 4,
            at_ms: 0,
            kind: EventKind::AgentMessage {
                id: MessageId::made_at(1),
                content,
            },
        }];
        let (open, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let made = at(&format!("/{open}/4/1"), open, &events).unwrap();
        assert!(made.holds == Holds::ShownPage && made.domains.is_empty());
        let model = at(&format!("/{open}/4/2"), open, &events).unwrap();
        assert!(model.holds == Holds::Model && model.domains.is_empty());
        let app = at(&format!("/{open}/4/3"), open, &events).unwrap();
        assert_eq!(app.holds, Holds::App);
        assert_eq!(app.domains, ["https://api.acme.dev"]);
        for path in [
            format!("/{other}/4/1"),
            format!("/{open}/4/0"),
            format!("/{open}/4/9"),
            format!("/{open}/5/1"),
            format!("/{open}/4/1/x"),
            format!("/{open}"),
            "/".into(),
        ] {
            assert_eq!(at(&path, open, &events), None, "{path}");
        }
    }

    #[test]
    fn saved_files_get_sensible_names() {
        let image = |name: Option<&str>| Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: name.map(str::to_owned),
            size: None,
        };
        assert_eq!(file_name(&image(None)), "image.png");
        assert_eq!(file_name(&image(Some("shot"))), "shot.png");
        assert_eq!(file_name(&image(Some("../../.bashrc"))), "-..-.bashrc");
        let page = |uri: &str| Block::Resource {
            uri: uri.into(),
            mime: "text/html".into(),
            data: Data::Text(String::new()),
        };
        assert_eq!(
            file_name(&page("meh://shown/A wide table")),
            "A wide table.html"
        );
        assert_eq!(file_name(&page("file:///work/plan.html")), "plan.html");
    }

    #[test]
    fn a_block_is_found_in_whatever_kind_of_message_has_it() {
        let content = vec![Block::Text {
            text: "Here".into(),
        }];
        let id = MessageId::made_at(1);
        for kind in [
            EventKind::MessageEdited {
                id,
                content: content.clone(),
            },
            EventKind::Replied {
                id,
                content: content.clone(),
            },
        ] {
            let event = Event {
                seq: 1,
                at_ms: 0,
                kind,
            };
            assert_eq!(block(&[event], 1, 0), Some(&content[0]));
        }
    }

    #[test]
    fn blocks_are_called_what_their_cards_call_them() {
        let resource = |uri: &str| Block::Resource {
            uri: uri.into(),
            mime: "text/plain".into(),
            data: Data::Text(String::new()),
        };
        assert_eq!(name(&resource("file:///work/sales.csv")), "sales.csv");
        assert_eq!(
            name(&resource("chart:///Loaves%20sold%20(made-up)")),
            "Loaves sold (made-up)"
        );
        assert_eq!(name(&resource("file:///100%")), "100%");
        assert_eq!(name(&resource("file:///%ff")), "%ff");
        let app = Block::App {
            server: "board".into(),
            leads: None,
            uri: "ui://board/task-list.html".into(),
            html: Data::Text(String::new()),
            domains: vec![],
            input: serde_json::Value::Null,
            result: serde_json::Value::Null,
            given: None,
        };
        assert_eq!(name(&app), "Task list");
    }
}
