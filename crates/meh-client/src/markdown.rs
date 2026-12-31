use markdown::{
    ParseOptions,
    mdast::{AlignKind, Node},
    to_mdast,
};
use serde::Serialize;
use std::collections::HashMap;

const MAX_NESTING: usize = 8;
pub const PREVIEW_SNIPPET_BYTES: usize = 2048;
pub const PREVIEW_SNIPPET_LINES: usize = 24;

pub fn is_markdown_path(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && (ext.eq_ignore_ascii_case("md")
            || ext.eq_ignore_ascii_case("markdown")
            || ext.eq_ignore_ascii_case("mdx"))
}

pub fn preview_snippet(raw: &str) -> (&str, bool) {
    let mut end = 0usize;
    for (lines, line) in raw.split_inclusive('\n').enumerate() {
        let next = end + line.len();
        if next > PREVIEW_SNIPPET_BYTES || lines >= PREVIEW_SNIPPET_LINES {
            if end == 0 {
                let mut cap = PREVIEW_SNIPPET_BYTES.min(raw.len());
                while cap > 0 && !raw.is_char_boundary(cap) {
                    cap -= 1;
                }
                return (&raw[..cap], cap < raw.len());
            }
            return (&raw[..end], true);
        }
        end = next;
    }
    (raw, false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Heading {
        level: u8,
        runs: Vec<Inline>,
    },
    Paragraph {
        runs: Vec<Inline>,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItem>,
    },
    Code {
        #[serde(skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        text: String,
    },
    Quote {
        blocks: Vec<Block>,
    },
    Table {
        align: Vec<Alignment>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ListItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Inline {
    pub text: String,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: Option<String>,
}

pub fn parse(source: &str) -> Vec<Block> {
    if source.trim().is_empty() {
        return Vec::new();
    }
    let Ok(Node::Root(root)) = to_mdast(source, &ParseOptions::gfm()) else {
        return vec![Block::Paragraph {
            runs: vec![Inline {
                text: source.to_owned(),
                ..Inline::default()
            }],
        }];
    };
    let mut defs = HashMap::new();
    collect_definitions(&root.children, &mut defs);
    collect_blocks(&root.children, &defs, 0)
}

fn collect_definitions(nodes: &[Node], defs: &mut HashMap<String, String>) {
    for node in nodes {
        match node {
            Node::Definition(def) => {
                defs.entry(normalize_id(&def.identifier))
                    .or_insert_with(|| def.url.clone());
            }
            _ => {
                if let Some(children) = node.children() {
                    collect_definitions(children, defs);
                }
            }
        }
    }
}

fn normalize_id(id: &str) -> String {
    id.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn allowed_link(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let allowed =
        crate::read_link(trimmed).is_some() || crate::webview_inbound::opens_outside(trimmed);
    allowed.then(|| trimmed.to_owned())
}

fn collect_blocks(nodes: &[Node], defs: &HashMap<String, String>, depth: usize) -> Vec<Block> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Heading(heading) => {
                let runs = collect_inlines(&heading.children, defs);
                if !runs.is_empty() {
                    out.push(Block::Heading {
                        level: heading.depth.clamp(1, 6),
                        runs,
                    });
                }
            }
            Node::Paragraph(paragraph) => {
                let runs = collect_inlines(&paragraph.children, defs);
                if !runs.is_empty() {
                    out.push(Block::Paragraph { runs });
                }
            }
            Node::List(list) => {
                let items = list
                    .children
                    .iter()
                    .filter_map(|child| match child {
                        Node::ListItem(item) => {
                            let blocks = if depth >= MAX_NESTING {
                                flatten_to_paragraphs(&item.children, defs)
                            } else {
                                collect_blocks(&item.children, defs, depth + 1)
                            };
                            Some(ListItem {
                                checked: item.checked,
                                blocks,
                            })
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if !items.is_empty() {
                    out.push(Block::List {
                        ordered: list.ordered,
                        start: list.start.unwrap_or(1),
                        items,
                    });
                }
            }
            Node::Code(code) => {
                let lang = code
                    .lang
                    .as_deref()
                    .map(str::trim)
                    .filter(|lang| !lang.is_empty())
                    .map(str::to_owned);
                out.push(Block::Code {
                    lang,
                    text: code.value.clone(),
                });
            }
            Node::Blockquote(quote) => {
                let blocks = if depth >= MAX_NESTING {
                    flatten_to_paragraphs(&quote.children, defs)
                } else {
                    collect_blocks(&quote.children, defs, depth + 1)
                };
                if !blocks.is_empty() {
                    out.push(Block::Quote { blocks });
                }
            }
            Node::Table(table) => {
                let align: Vec<Alignment> = table
                    .align
                    .iter()
                    .map(|kind| match kind {
                        AlignKind::Center => Alignment::Center,
                        AlignKind::Right => Alignment::Right,
                        AlignKind::Left | AlignKind::None => Alignment::Left,
                    })
                    .collect();
                let mut rows_iter = table.children.iter().filter_map(|child| match child {
                    Node::TableRow(row) => Some(
                        row.children
                            .iter()
                            .filter_map(|cell| match cell {
                                Node::TableCell(cell) => {
                                    Some(collect_inlines(&cell.children, defs))
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                });
                if let Some(head) = rows_iter.next() {
                    let cols = head.len().max(align.len());
                    let mut align = align;
                    align.resize(cols, Alignment::Left);
                    let mut head = head;
                    head.resize_with(cols, Vec::new);
                    let rows = rows_iter
                        .map(|mut row| {
                            row.resize_with(cols, Vec::new);
                            row
                        })
                        .collect();
                    out.push(Block::Table { align, head, rows });
                }
            }
            Node::ThematicBreak(_) => out.push(Block::Rule),
            Node::Html(html) => {
                let trimmed = html.value.trim();
                if !trimmed.is_empty() && !is_html_comment(trimmed) {
                    out.push(Block::Paragraph {
                        runs: vec![Inline {
                            text: trimmed.to_owned(),
                            ..Inline::default()
                        }],
                    });
                }
            }
            Node::FootnoteDefinition(footnote) => {
                let blocks = if depth >= MAX_NESTING {
                    flatten_to_paragraphs(&footnote.children, defs)
                } else {
                    collect_blocks(&footnote.children, defs, depth + 1)
                };
                if !blocks.is_empty() {
                    let label = format!("[^{}]: ", footnote.identifier);
                    let mut blocks = blocks;
                    if let Some(Block::Paragraph { runs }) = blocks.first_mut() {
                        runs.insert(
                            0,
                            Inline {
                                text: label,
                                bold: true,
                                ..Inline::default()
                            },
                        );
                    }
                    out.extend(blocks);
                }
            }
            Node::Definition(_) => {}
            other => {
                if let Some(children) = other.children() {
                    out.extend(collect_blocks(children, defs, depth));
                }
            }
        }
    }
    out
}

fn flatten_to_paragraphs(nodes: &[Node], defs: &HashMap<String, String>) -> Vec<Block> {
    let mut runs = Vec::new();
    collect_flattened(nodes, defs, &mut runs);
    if runs.is_empty() {
        Vec::new()
    } else {
        vec![Block::Paragraph { runs }]
    }
}

fn collect_flattened(nodes: &[Node], defs: &HashMap<String, String>, runs: &mut Vec<Inline>) {
    let style = Style::default();
    for node in nodes {
        match node {
            Node::Paragraph(p) => {
                if !runs.is_empty() {
                    push_run(runs, "\n", &style);
                }
                push_inlines(&p.children, &style, defs, runs);
            }
            Node::Heading(h) => {
                if !runs.is_empty() {
                    push_run(runs, "\n", &style);
                }
                let heading_style = Style {
                    bold: true,
                    ..Style::default()
                };
                push_inlines(&h.children, &heading_style, defs, runs);
            }
            Node::Code(code) => {
                if !runs.is_empty() {
                    push_run(runs, "\n", &style);
                }
                let code_style = Style {
                    code: true,
                    ..Style::default()
                };
                push_run(runs, &code.value, &code_style);
            }
            Node::Html(html) => {
                let trimmed = html.value.trim();
                if !trimmed.is_empty() && !is_html_comment(trimmed) {
                    if !runs.is_empty() {
                        push_run(runs, "\n", &style);
                    }
                    push_run(runs, trimmed, &style);
                }
            }
            Node::Blockquote(q) => collect_flattened(&q.children, defs, runs),
            Node::List(list) => collect_flattened(&list.children, defs, runs),
            Node::ListItem(item) => collect_flattened(&item.children, defs, runs),
            Node::FootnoteDefinition(f) => collect_flattened(&f.children, defs, runs),
            Node::Definition(_) | Node::ThematicBreak(_) => {}
            other => {
                if let Some(children) = other.children() {
                    collect_flattened(children, defs, runs);
                }
            }
        }
    }
}

fn collect_inlines(nodes: &[Node], defs: &HashMap<String, String>) -> Vec<Inline> {
    let mut runs = Vec::new();
    push_inlines(nodes, &Style::default(), defs, &mut runs);
    runs
}

fn push_inlines(
    nodes: &[Node],
    style: &Style,
    defs: &HashMap<String, String>,
    out: &mut Vec<Inline>,
) {
    for node in nodes {
        match node {
            Node::Text(text) => {
                let normalized = collapse_soft_breaks(&text.value);
                push_run(out, &normalized, style);
            }
            Node::Break(_) => push_run(out, "\n", style),
            Node::Strong(strong) => {
                let mut next = style.clone();
                next.bold = true;
                push_inlines(&strong.children, &next, defs, out);
            }
            Node::Emphasis(emphasis) => {
                let mut next = style.clone();
                next.italic = true;
                push_inlines(&emphasis.children, &next, defs, out);
            }
            Node::Delete(delete) => {
                let mut next = style.clone();
                next.strike = true;
                push_inlines(&delete.children, &next, defs, out);
            }
            Node::InlineCode(code) => {
                let mut next = style.clone();
                next.code = true;
                push_run(out, &code.value, &next);
            }
            Node::Link(link) => {
                let mut next = style.clone();
                if let Some(url) = allowed_link(&link.url) {
                    next.link = Some(url);
                }
                if link.children.is_empty() {
                    push_run(out, &link.url, &next);
                } else {
                    push_inlines(&link.children, &next, defs, out);
                }
            }
            Node::LinkReference(link_ref) => {
                let mut next = style.clone();
                if let Some(url) = defs
                    .get(&normalize_id(&link_ref.identifier))
                    .and_then(|url| allowed_link(url))
                {
                    next.link = Some(url);
                }
                push_inlines(&link_ref.children, &next, defs, out);
            }
            Node::Image(image) => {
                if !image.alt.is_empty() {
                    push_run(out, &image.alt, style);
                }
            }
            Node::ImageReference(image) => {
                if !image.alt.is_empty() {
                    push_run(out, &image.alt, style);
                }
            }
            Node::FootnoteReference(footnote) => {
                push_run(out, &format!("[^{}]", footnote.identifier), style);
            }
            Node::Html(html) => {
                let trimmed = html.value.trim();
                if is_br_tag(trimmed) {
                    push_run(out, "\n", style);
                } else if !is_html_comment(trimmed) {
                    push_run(out, &html.value, style);
                }
            }
            other => {
                if let Some(children) = other.children() {
                    push_inlines(children, style, defs, out);
                }
            }
        }
    }
}

fn push_run(out: &mut Vec<Inline>, text: &str, style: &Style) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.bold == style.bold
        && last.italic == style.italic
        && last.strike == style.strike
        && last.code == style.code
        && last.link == style.link
    {
        last.text.push_str(text);
        return;
    }
    out.push(Inline {
        text: text.to_owned(),
        bold: style.bold,
        italic: style.italic,
        strike: style.strike,
        code: style.code,
        link: style.link.clone(),
    });
}

fn collapse_soft_breaks(text: &str) -> String {
    if !text.contains('\n') && !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if ch == '\n' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_br_tag(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    matches!(lower.as_str(), "<br>" | "<br/>" | "<br />")
}

fn is_html_comment(trimmed: &str) -> bool {
    trimmed.starts_with("<!--") && trimmed.ends_with("-->")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Inline {
        Inline {
            text: text.to_owned(),
            ..Inline::default()
        }
    }

    #[test]
    fn parses_headings_lists_and_inline_styles() {
        let blocks = parse(
            "# House\n\n\
            **Two** things, in `cart.ts`:\n\n\
            - Boiler serviced in *October*.\n\
            - See [docs](https://acme.dev/docs) and ~~old~~ notes.\n",
        );
        assert_eq!(
            blocks,
            vec![
                Block::Heading {
                    level: 1,
                    runs: vec![plain("House")],
                },
                Block::Paragraph {
                    runs: vec![
                        Inline {
                            text: "Two".into(),
                            bold: true,
                            ..Inline::default()
                        },
                        plain(" things, in "),
                        Inline {
                            text: "cart.ts".into(),
                            code: true,
                            ..Inline::default()
                        },
                        plain(":"),
                    ],
                },
                Block::List {
                    ordered: false,
                    start: 1,
                    items: vec![
                        ListItem {
                            checked: None,
                            blocks: vec![Block::Paragraph {
                                runs: vec![
                                    plain("Boiler serviced in "),
                                    Inline {
                                        text: "October".into(),
                                        italic: true,
                                        ..Inline::default()
                                    },
                                    plain("."),
                                ],
                            }],
                        },
                        ListItem {
                            checked: None,
                            blocks: vec![Block::Paragraph {
                                runs: vec![
                                    plain("See "),
                                    Inline {
                                        text: "docs".into(),
                                        link: Some("https://acme.dev/docs".into()),
                                        ..Inline::default()
                                    },
                                    plain(" and "),
                                    Inline {
                                        text: "old".into(),
                                        strike: true,
                                        ..Inline::default()
                                    },
                                    plain(" notes."),
                                ],
                            }],
                        },
                    ],
                },
            ]
        );
    }

    #[test]
    fn parses_ordered_lists_task_lists_code_quotes_tables_and_rules() {
        let blocks = parse(
            "3. First\n4. Second\n\n\
            - [x] Done\n- [ ] Todo\n\n\
            ```ts\nconst cart = 1;\n```\n\n\
            > Remember this\n\n\
            ---\n\n\
            | Page | Time |\n| :--- | ---: |\n| / | `1.2 s` |\n",
        );
        assert_eq!(blocks.len(), 6);
        assert!(matches!(
            &blocks[0],
            Block::List {
                ordered: true,
                start: 3,
                items
            } if items.len() == 2
        ));
        assert!(matches!(
            &blocks[1],
            Block::List {
                ordered: false,
                items,
                ..
            } if items[0].checked == Some(true) && items[1].checked == Some(false)
        ));
        assert_eq!(
            blocks[2],
            Block::Code {
                lang: Some("ts".into()),
                text: "const cart = 1;".into(),
            }
        );
        assert_eq!(
            blocks[3],
            Block::Quote {
                blocks: vec![Block::Paragraph {
                    runs: vec![plain("Remember this")],
                }],
            }
        );
        assert_eq!(blocks[4], Block::Rule);
        assert_eq!(
            blocks[5],
            Block::Table {
                align: vec![Alignment::Left, Alignment::Right],
                head: vec![vec![plain("Page")], vec![plain("Time")]],
                rows: vec![vec![
                    vec![plain("/")],
                    vec![Inline {
                        text: "1.2 s".into(),
                        code: true,
                        ..Inline::default()
                    }],
                ]],
            }
        );
    }

    #[test]
    fn filters_unsafe_links_and_resolves_references_and_thread_links() {
        let thread_url = format!("meh://thread/{}", meh_proto::id::ThreadId::made_at(1));
        let source = format!(
            "[bad](javascript:alert(1)) [ref][doc] [thread]({thread_url})\n\n\
            [doc]: https://meh.tools/docs\n"
        );
        let blocks = parse(&source);
        assert_eq!(
            blocks,
            vec![Block::Paragraph {
                runs: vec![
                    plain("bad "),
                    Inline {
                        text: "ref".into(),
                        link: Some("https://meh.tools/docs".into()),
                        ..Inline::default()
                    },
                    plain(" "),
                    Inline {
                        text: "thread".into(),
                        link: Some(thread_url),
                        ..Inline::default()
                    },
                ],
            }]
        );
    }

    #[test]
    fn preserves_generic_angle_brackets_and_strips_html_comments() {
        let blocks = parse("<!-- hidden -->\n\nUse Vec<String> here.<br>Next line.");
        assert_eq!(
            blocks,
            vec![Block::Paragraph {
                runs: vec![plain("Use Vec<String> here.\nNext line.")],
            }]
        );
    }

    #[test]
    fn handles_empty_and_deeply_nested_markdown_without_overflow() {
        assert!(parse("   \n\t ").is_empty());
        let prefix = "> ".repeat(12);
        let nested = format!(
            "{prefix}first\n{prefix}\n{prefix}second\n{prefix}\n{prefix}```\n{prefix}let x = 1;\n{prefix}```"
        );
        let blocks = parse(&nested);
        let serialized = serde_json::to_string(&blocks).unwrap();
        assert!(serialized.contains("first"));
        assert!(serialized.contains("second"));
        assert!(serialized.contains("let x = 1;"));
        assert!(serialized.contains(r"\n"));
    }

    #[test]
    fn preview_snippet_keeps_short_docs_and_bounds_large_ones() {
        let short = "# House\n\n- Boiler serviced.\n";
        assert_eq!(preview_snippet(short), (short, false));

        let many_lines = (0..40).map(|i| format!("- line {i}\n")).collect::<String>();
        let (snippet, truncated) = preview_snippet(&many_lines);
        assert!(truncated);
        assert_eq!(snippet.lines().count(), PREVIEW_SNIPPET_LINES);

        let one_huge_line = "é".repeat(PREVIEW_SNIPPET_BYTES);
        let (snippet, truncated) = preview_snippet(&one_huge_line);
        assert!(truncated);
        assert!(snippet.len() <= PREVIEW_SNIPPET_BYTES);
    }

    #[test]
    fn recognizes_markdown_file_paths() {
        for path in ["notes.md", "docs/README.MD", "a/b.markdown", "page.mdx"] {
            assert!(is_markdown_path(path), "{path}");
        }
        for path in [
            "notes.txt",
            "main.rs",
            "md",
            ".md",
            "dir.md/plain",
            "foo.md.bak",
        ] {
            assert!(!is_markdown_path(path), "{path}");
        }
    }
}
