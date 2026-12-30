use meh_proto::{
    event::{ReplyPart, ReplyTarget, ReplyTo},
    id::ArtifactId,
    shown_item::ShownItemRef,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplyPresentation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub snippet: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_open_only: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_snapshot: bool,
    pub can_jump: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyDestination {
    Message {
        seq: u64,
        words: Vec<String>,
    },
    Block {
        at: ShownItemRef,
        name: Option<String>,
        icon: Option<String>,
        part: Option<ReplyPart>,
        words: Vec<String>,
    },
    File {
        path: String,
        part: Option<ReplyPart>,
        words: Vec<String>,
    },
    Artifact {
        id: ArtifactId,
        name: Option<String>,
    },
    None,
}

pub fn present(reply: &ReplyTo) -> ReplyPresentation {
    let icon = target_icon(reply).map(str::to_owned);
    let title = match &reply.to {
        ReplyTarget::Message { .. } | ReplyTarget::Unknown => "Replying to".to_owned(),
        ReplyTarget::Block { .. } | ReplyTarget::File { .. } => {
            reply.display_name().unwrap_or("File").to_owned()
        }
        ReplyTarget::Artifact { .. } => reply.display_name().unwrap_or("Artifact").to_owned(),
    };
    let detail = part_detail(reply.part.as_deref());
    let snippet = collapse_whitespace(&reply.excerpt);
    let can_jump = !reply.is_open_only && !matches!(destination(reply), ReplyDestination::None);
    ReplyPresentation {
        icon,
        title,
        detail,
        snippet,
        is_open_only: reply.is_open_only,
        has_snapshot: reply.has_snapshot,
        can_jump,
    }
}

pub fn destination(reply: &ReplyTo) -> ReplyDestination {
    let words = highlight_words(reply);
    match &reply.to {
        ReplyTarget::Message { seq, .. } if *seq > 0 => {
            ReplyDestination::Message { seq: *seq, words }
        }
        ReplyTarget::Block { at, .. } if at.seq > 0 => ReplyDestination::Block {
            at: *at,
            name: reply.display_name().map(str::to_owned),
            icon: target_icon(reply).map(str::to_owned),
            part: reply.part.as_deref().cloned(),
            words,
        },
        ReplyTarget::File { path, .. } if !path.is_empty() => ReplyDestination::File {
            path: path.clone(),
            part: reply.part.as_deref().cloned(),
            words,
        },
        ReplyTarget::Artifact { id, .. } => ReplyDestination::Artifact {
            id: *id,
            name: reply.display_name().map(str::to_owned),
        },
        _ => ReplyDestination::None,
    }
}

pub fn highlight_words(reply: &ReplyTo) -> Vec<String> {
    if !reply.is_selection() {
        return Vec::new();
    }
    let mut lines: Vec<String> = reply
        .excerpt
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if reply.excerpt.ends_with('…')
        && let Some(last) = lines.last_mut()
    {
        let trimmed = last.trim_end_matches('…').trim_end().to_owned();
        if trimmed.is_empty() {
            lines.pop();
        } else {
            *last = trimmed;
        }
    }
    lines
}

pub fn effective_reply(explicit: Option<&ReplyTo>, ambient: Option<&ReplyTo>) -> Option<ReplyTo> {
    explicit.or(ambient).cloned()
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn target_icon(reply: &ReplyTo) -> Option<&'static str> {
    match &reply.to {
        ReplyTarget::Message { .. } | ReplyTarget::Unknown => None,
        ReplyTarget::Block { name, .. } => Some(icon_for_part_or_name(reply.part.as_deref(), name)),
        ReplyTarget::File { path, name } => {
            let hint = if !name.is_empty() { name } else { path };
            Some(icon_for_part_or_name(reply.part.as_deref(), hint))
        }
        ReplyTarget::Artifact { .. } => Some("layout-grid"),
    }
}

fn icon_for_part_or_name(part: Option<&ReplyPart>, name: &str) -> &'static str {
    match part {
        Some(ReplyPart::Spot { .. } | ReplyPart::Area { .. }) => return "image",
        Some(ReplyPart::Mesh { .. }) => return "box",
        Some(ReplyPart::Element { .. }) => return "globe",
        Some(ReplyPart::Prose { .. }) => return "file-text",
        _ => {}
    }
    let ext = name
        .rsplit('.')
        .next()
        .filter(|ext| ext.len() < name.len())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico") => "image",
        Some("glb" | "gltf") => "box",
        Some("html" | "htm") => "globe",
        Some("md" | "markdown" | "txt") => "file-text",
        Some("csv" | "tsv") => "table",
        _ => "file",
    }
}

fn part_detail(part: Option<&ReplyPart>) -> Option<String> {
    match part? {
        ReplyPart::Selection {
            section: Some(section),
            ..
        } if !section.trim().is_empty() => Some(collapse_whitespace(section)),
        ReplyPart::Selection {
            from: Some(from),
            to,
            ..
        } => Some(format_lines(*from, to.unwrap_or(*from))),
        ReplyPart::Selection { .. } => None,
        ReplyPart::Prose {
            section: Some(section),
            ..
        } if !section.trim().is_empty() => Some(collapse_whitespace(section)),
        ReplyPart::Prose {
            line: Some(line), ..
        } => Some(format!("line {line}")),
        ReplyPart::Prose { .. } => None,
        ReplyPart::Lines { from, to } => Some(format_lines(*from, *to)),
        ReplyPart::Element { label, .. } if !label.trim().is_empty() => {
            Some(collapse_whitespace(label))
        }
        ReplyPart::Element { tag: Some(tag), .. } if !tag.trim().is_empty() => {
            Some(format!("<{}>", collapse_whitespace(tag)))
        }
        ReplyPart::Element { .. } => None,
        ReplyPart::Spot { .. } => Some("point".to_owned()),
        ReplyPart::Area { .. } => Some("area".to_owned()),
        ReplyPart::Mesh { name, .. } if !name.trim().is_empty() => Some(collapse_whitespace(name)),
        ReplyPart::Mesh {
            node: Some(node), ..
        } => Some(format!("part #{node}")),
        ReplyPart::Mesh { .. } => Some("3D model".to_owned()),
        ReplyPart::Unknown => None,
    }
}

fn format_lines(from: u32, to: u32) -> String {
    let (start, end) = if from <= to { (from, to) } else { (to, from) };
    if start == end {
        format!("line {start}")
    } else {
        format!("lines {start}–{end}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::MessageId;

    #[test]
    fn presents_message_reply_without_secondary_icon() {
        let reply = ReplyTo::message(
            MessageId::made_at(1),
            7,
            "first line\nsecond line…".into(),
            true,
        );
        let shown = present(&reply);
        assert_eq!(shown.icon, None);
        assert_eq!(shown.title, "Replying to");
        assert_eq!(shown.detail, None);
        assert_eq!(shown.snippet, "first line second line…");
        assert!(shown.can_jump);
        assert_eq!(
            highlight_words(&reply),
            vec!["first line".to_owned(), "second line".to_owned()]
        );
        assert_eq!(
            destination(&reply),
            ReplyDestination::Message {
                seq: 7,
                words: vec!["first line".to_owned(), "second line".to_owned()],
            }
        );
    }

    #[test]
    fn presents_block_and_file_replies_with_kind_icons_and_details() {
        let prose = ReplyTo::block(
            ShownItemRef { seq: 10, index: 1 },
            "report.md".into(),
            Some(ReplyPart::Prose {
                section: Some("Trade-offs".into()),
                line: Some(42),
            }),
            "Option B is simpler".into(),
        );
        let shown = present(&prose);
        assert_eq!(shown.icon.as_deref(), Some("file-text"));
        assert_eq!(shown.title, "report.md");
        assert_eq!(shown.detail.as_deref(), Some("Trade-offs"));
        assert_eq!(shown.snippet, "Option B is simpler");
        assert!(shown.can_jump);

        let lines = ReplyTo::file(
            "src/main.rs".into(),
            String::new(),
            Some(ReplyPart::Lines { from: 12, to: 18 }),
            "fn main() {}".into(),
        );
        let shown = present(&lines);
        assert_eq!(shown.icon.as_deref(), Some("file"));
        assert_eq!(shown.title, "main.rs");
        assert_eq!(shown.detail.as_deref(), Some("lines 12–18"));
        assert_eq!(
            destination(&lines),
            ReplyDestination::File {
                path: "src/main.rs".into(),
                part: Some(ReplyPart::Lines { from: 12, to: 18 }),
                words: vec![],
            }
        );

        let area = ReplyTo {
            has_snapshot: true,
            ..ReplyTo::block(
                ShownItemRef { seq: 14, index: 0 },
                "diagram.png".into(),
                Some(ReplyPart::Area {
                    x: 1000,
                    y: 2000,
                    width: 3000,
                    height: 1500,
                }),
                String::new(),
            )
        };
        let shown = present(&area);
        assert_eq!(shown.icon.as_deref(), Some("image"));
        assert_eq!(shown.detail.as_deref(), Some("area"));
        assert!(shown.has_snapshot);

        let mesh = ReplyTo::block(
            ShownItemRef { seq: 15, index: 0 },
            "rocket.glb".into(),
            Some(ReplyPart::Mesh {
                name: "Nose".into(),
                node: Some(2),
                point: None,
            }),
            String::new(),
        );
        let shown = present(&mesh);
        assert_eq!(shown.icon.as_deref(), Some("box"));
        assert_eq!(shown.detail.as_deref(), Some("Nose"));

        let element = ReplyTo::block(
            ShownItemRef { seq: 16, index: 0 },
            "arch.html".into(),
            Some(ReplyPart::Element {
                label: "Gateway box".into(),
                tag: Some("div".into()),
            }),
            "Gateway".into(),
        );
        let shown = present(&element);
        assert_eq!(shown.icon.as_deref(), Some("globe"));
        assert_eq!(shown.detail.as_deref(), Some("Gateway box"));
    }

    #[test]
    fn presents_explicit_and_open_artifact_replies() {
        let id = ArtifactId::made_at(7);
        let explicit = ReplyTo::artifact(id, "City Map".into());
        let shown = present(&explicit);
        assert_eq!(shown.icon.as_deref(), Some("layout-grid"));
        assert_eq!(shown.title, "City Map");
        assert_eq!(shown.detail, None);
        assert_eq!(shown.snippet, "");
        assert!(!shown.is_open_only);
        assert!(shown.can_jump);
        assert_eq!(
            destination(&explicit),
            ReplyDestination::Artifact {
                id,
                name: Some("City Map".into()),
            }
        );

        let ambient = ReplyTo::open_artifact(id, "City Map".into());
        let shown_ambient = present(&ambient);
        assert!(shown_ambient.is_open_only);
        assert!(!shown_ambient.can_jump);
    }

    #[test]
    fn explicit_reply_takes_precedence_over_ambient() {
        let ambient = ReplyTo::open_block(ShownItemRef { seq: 3, index: 0 }, "notes.md".into());
        let explicit = ReplyTo::message(MessageId::made_at(2), 4, "hello".into(), false);
        assert_eq!(
            effective_reply(Some(&explicit), Some(&ambient)),
            Some(explicit)
        );
        assert_eq!(effective_reply(None, Some(&ambient)), Some(ambient));
        assert_eq!(effective_reply(None, None), None);
    }
}
