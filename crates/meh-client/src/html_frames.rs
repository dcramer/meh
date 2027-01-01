use crate::{files::safe, webview_inbound::BlockRef};
use meh_proto::{
    cards::{Kind, plain},
    content::{
        Block, Card, Data, Drawn, MODEL,
        frame::{Hosts, is_domain},
    },
    event::Event,
};

#[derive(Debug, PartialEq)]
pub struct Frame<'a> {
    pub data: &'a Data,
    pub hosts: Hosts,
    pub mark: Option<&'a str>,
    pub is_shown: bool,
}

pub fn at(at: BlockRef, events: &[Event]) -> Option<Frame<'_>> {
    frame(block(events, at.seq, at.index)?)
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

pub fn block(events: &[Event], seq: u64, index: usize) -> Option<&Block> {
    let at = events.binary_search_by_key(&seq, |event| event.seq).ok()?;
    events[at].kind.content().get(index)
}

fn frame(block: &Block) -> Option<Frame<'_>> {
    match block {
        Block::App {
            html,
            domains,
            hosts,
            ..
        } => Some(Frame {
            data: html,
            hosts: hosts.clone().unwrap_or_else(|| Hosts {
                asks: domains.clone(),
                loads: domains.clone(),
            }),
            mark: None,
            is_shown: false,
        }),
        Block::Resource { data, looks, .. } if Kind::of(block) == Kind::Html => Some(Frame {
            data,
            hosts: Hosts::default(),
            mark: looks.mark.as_deref(),
            is_shown: true,
        }),
        _ => None,
    }
}

fn usual_ending(mime: &str) -> Option<&'static str> {
    Some(match plain(mime).as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "text/html" => "html",
        "text/markdown" => "md",
        "text/vnd.mermaid" | "application/vnd.mermaid" | "text/x-mermaid" => "mmd",
        "text/csv" => "csv",
        "application/json" => "json",
        "application/pdf" => "pdf",
        "audio/wav" => "wav",
        MODEL => "glb",
        "audio/mpeg" => "mp3",
        _ => return None,
    })
}

fn ending(mime: &str) -> &'static str {
    usual_ending(mime).unwrap_or("txt")
}

fn decode_percent(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

fn last(uri: &str) -> Option<String> {
    let path = uri.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?;
    let decoded = decode_percent(name);
    decoded.contains('.').then_some(decoded)
}

fn without_its_ending(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('.').filter(|(stem, end)| {
        let can_be_one = end.starts_with(|c: char| c.is_ascii_alphabetic());
        !stem.is_empty() && can_be_one && !end.contains(char::is_whitespace)
    })
}

fn name_of_card(card: &Card, uri: &str, mime: &str) -> String {
    let name = &card.name;
    if card.original.is_some() {
        return name.clone();
    }
    let last_name = last(uri);
    let in_its_address = || Some(last_name.as_deref().and_then(without_its_ending)?.1);
    let its = usual_ending(mime).or_else(in_its_address);
    let its = its.or_else(|| mime.starts_with("text/").then_some("txt"));
    let Some(its) = its else {
        return name.clone();
    };
    let stem = without_its_ending(name).map_or(&**name, |(stem, _)| stem);
    format!("{stem}.{its}")
}

pub fn file_name(block: &Block) -> String {
    let card = block.card();
    let name = match block {
        Block::Resource {
            uri,
            mime,
            card: Some(card),
            ..
        } => name_of_card(card, uri, mime),
        Block::App { server, .. } => match card.map(|card| (card, card.drawn.as_ref())) {
            Some((card, Some(Drawn { uri, file }))) => name_of_card(card, uri, &file.mime),
            Some((card, None)) => card.name.clone(),
            None => format!("{server}.html"),
        },
        Block::Image {
            name: Some(name), ..
        } if name.contains('.') => name.clone(),
        Block::Image { mime, name, .. } => {
            format!("{}.{}", name.as_deref().unwrap_or("image"), ending(mime))
        }
        Block::Audio { mime, .. } => format!("audio.{}", ending(mime)),
        Block::Resource { uri, mime, .. } => {
            last(uri).unwrap_or_else(|| format!("{}.{}", block.name(), ending(mime)))
        }
        Block::Structured { .. } => "data.json".into(),
        Block::Text { .. } | Block::ResourceLink { .. } => "text.txt".into(),
    };
    safe(&name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::content::{File, Looks};
    use meh_proto::event::EventKind;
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
    fn only_a_page_has_a_frame() {
        let html = || Data::Text("<p>hi".into());
        let content = vec![
            Block::Text {
                text: "Here".into(),
            },
            Block::Resource {
                uri: "meh://shown/a".into(),
                mime: "text/html".into(),
                data: html(),
                looks: Looks::default(),
                card: None,
            },
            Block::App {
                server: "board".into(),
                leads: None,
                uri: "ui://board/a".into(),
                html: html(),
                domains: vec!["https://api.acme.dev".into()],
                hosts: None,
                input: serde_json::Value::Null,
                result: serde_json::Value::Null,
                given: None,
                card: None,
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
        let at = |seq, index| at(BlockRef { seq, index }, &events);
        let made = at(4, 1).unwrap();
        assert!(made.is_shown && made.hosts == Hosts::default());
        let app = at(4, 2).unwrap();
        assert!(!app.is_shown);
        let before = ["https://api.acme.dev"];
        assert_eq!(
            (&*app.hosts.asks, &*app.hosts.loads),
            (&before.map(String::from)[..], &before.map(String::from)[..])
        );
        for (seq, index) in [(4, 0), (4, 9), (5, 1)] {
            assert_eq!(at(seq, index), None, "{seq} {index}");
        }
    }

    #[test]
    fn saved_files_get_sensible_names() {
        let image = |name: Option<&str>| Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: name.map(str::to_owned),
            looks: Looks::default(),
        };
        assert_eq!(file_name(&image(None)), "image.png");
        assert_eq!(file_name(&image(Some("shot"))), "shot.png");
        assert_eq!(file_name(&image(Some("../../.bashrc"))), "-..-.bashrc");
        let page = |uri: &str| Block::Resource {
            uri: uri.into(),
            mime: "text/html".into(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
            card: None,
        };
        assert_eq!(
            file_name(&page("meh://shown/A wide table")),
            "A wide table.html"
        );
        assert_eq!(file_name(&page("file:///work/plan.html")), "plan.html");
    }

    #[test]
    fn a_cards_name_goes_with_what_is_saved() {
        let saves = |name: &str, uri: &str, mime: &str, has_original: bool| {
            let file = || File {
                mime: mime.into(),
                data: Data::Text(String::new()),
                looks: Looks::default(),
            };
            let block = Block::Resource {
                uri: uri.into(),
                mime: mime.into(),
                data: Data::Text(String::new()),
                looks: Looks::default(),
                card: Some(Box::new(Card {
                    name: name.into(),
                    preview: None,
                    drawn: None,
                    original: has_original.then(file),
                })),
            };
            file_name(&block)
        };
        assert_eq!(
            saves("fox.blend", "blender://1/a.glb", MODEL, true),
            "fox.blend"
        );
        assert_eq!(
            saves("fox.blend", "blender://1/a.glb", MODEL, false),
            "fox.glb"
        );
        assert_eq!(saves("fox.blend", "blender://1/a", MODEL, false), "fox.glb");
        assert_eq!(
            saves("Sales v1.2", "a://1", "text/csv", false),
            "Sales v1.2.csv"
        );
        assert_eq!(
            saves("Sales", "a://1/x.tsv", "text/plain", false),
            "Sales.tsv"
        );
        assert_eq!(saves("../.bashrc", "a://1/x", MODEL, true), "-.bashrc");
        for (name, uri, mime, expected) in [
            ("fox.blend", "a://1/fox.blend", MODEL, "fox.glb"),
            ("Layers", "a://1/x.svgz?v=2.exe", "a/b", "Layers.svgz"),
            ("Notes", "a://1/x", "text/plain", "Notes.txt"),
            ("hub.kicad_pcb", "a://1/x.", "a/b", "hub.kicad_pcb"),
        ] {
            assert_eq!(saves(name, uri, mime, false), expected);
        }
        let shown = |uri: &str, mime: &str| {
            file_name(&Block::Resource {
                uri: uri.into(),
                mime: mime.into(),
                data: Data::Text(String::new()),
                looks: Looks::default(),
                card: None,
            })
        };
        assert_eq!(
            shown("meh://shown/Critic%20report.md", "text/markdown"),
            "Critic report.md"
        );
        assert_eq!(
            shown("meh://shown/sheets/my%20cube.glb", MODEL),
            "my cube.glb"
        );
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
}
