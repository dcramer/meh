use crate::cards::CardMenuLine;
use gpui_kit::{base::TextSelection, *};
use meh_client::files;
use meh_proto::{
    content::Block,
    event::{ReplyPart, ReplyTo},
    excerpt,
};
use std::{ops::Range, rc::Rc};

#[derive(Default)]
struct ActiveCodeSelection(Option<(EntityId, String)>);

impl Global for ActiveCodeSelection {}

pub(crate) fn clear_active_code_selection(cx: &mut App) {
    cx.set_global(ActiveCodeSelection(None));
}

pub(crate) fn set_active_code_selection(owner: EntityId, path: &str, cx: &mut App) {
    cx.set_global(ActiveCodeSelection(Some((owner, path.to_owned()))));
}

pub(crate) fn is_active_code_selection(owner: EntityId, path: &str, cx: &App) -> bool {
    cx.try_global::<ActiveCodeSelection>()
        .and_then(|active| active.0.as_ref())
        .is_some_and(|(active_owner, active_path)| *active_owner == owner && active_path == path)
}

pub(crate) fn is_markdown_path(path: &str) -> bool {
    let ext = path.rsplit('.').next().filter(|ext| ext.len() < path.len());
    ext.is_some_and(|ext| {
        ext.eq_ignore_ascii_case("md")
            || ext.eq_ignore_ascii_case("markdown")
            || ext.eq_ignore_ascii_case("mdx")
    })
}

pub(crate) fn byte_range_to_lines(source: &str, range: Range<usize>) -> Option<(u32, u32)> {
    if source.is_empty() || range.start >= source.len() {
        return None;
    }
    let start = floor_char_boundary(source, range.start);
    let end = floor_char_boundary(source, range.end.min(source.len()));
    let from = source[..start].bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    let last = end.saturating_sub(1).max(start);
    let last = floor_char_boundary(source, last);
    let to = source[..last].bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    Some((from, to.max(from)))
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

pub(crate) fn markdown_section_before(lines: &[&str], line_1based: u32) -> Option<String> {
    let limit = (line_1based as usize).min(lines.len());
    let mut in_fence: Option<(char, usize)> = None;
    let mut latest: Option<String> = None;
    for line in &lines[..limit] {
        let trimmed = line.trim_start();
        if let Some((fence_char, fence_len)) = in_fence {
            let count = trimmed.chars().take_while(|&c| c == fence_char).count();
            if count >= fence_len && trimmed[count..].trim().is_empty() {
                in_fence = None;
            }
            continue;
        }
        if let Some(first) = trimmed.chars().next()
            && (first == '`' || first == '~')
        {
            let count = trimmed.chars().take_while(|&c| c == first).count();
            if count >= 3 {
                in_fence = Some((first, count));
                continue;
            }
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && trimmed
                .as_bytes()
                .get(hashes)
                .is_some_and(|&b| b == b' ' || b == b'\t')
        {
            let heading = trimmed[hashes..].trim().trim_end_matches('#').trim();
            if !heading.is_empty() {
                latest = Some(heading.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
    }
    latest
}

pub(crate) fn selection_line_range(
    lines: &[&str],
    selected: &str,
    clicked_line: Option<u32>,
) -> Option<(u32, u32)> {
    let normalized = selected.replace("\r\n", "\n");
    let mut sel_lines: Vec<&str> = normalized.split('\n').collect();
    while sel_lines.first().is_some_and(|l| l.trim().is_empty()) {
        sel_lines.remove(0);
    }
    while sel_lines.last().is_some_and(|l| l.trim().is_empty()) {
        sel_lines.pop();
    }
    if sel_lines.is_empty() || lines.is_empty() {
        return None;
    }

    let n = sel_lines.len();
    let expanded_lines: Vec<String> = lines
        .iter()
        .map(|line| line.replace('\t', "    "))
        .collect();
    let mut candidates: Vec<(u32, u32)> = Vec::new();
    if n == 1 {
        let needle = sel_lines[0].trim();
        for (i, line) in expanded_lines.iter().enumerate() {
            if line.contains(sel_lines[0]) || (!needle.is_empty() && line.contains(needle)) {
                let num = i as u32 + 1;
                candidates.push((num, num));
            }
        }
    } else if expanded_lines.len() >= n {
        for start in 0..=expanded_lines.len() - n {
            let first_ok = expanded_lines[start].ends_with(sel_lines[0])
                || expanded_lines[start].contains(sel_lines[0].trim());
            if !first_ok {
                continue;
            }
            let middle_ok = (1..n - 1).all(|k| {
                expanded_lines[start + k] == sel_lines[k]
                    || expanded_lines[start + k].trim() == sel_lines[k].trim()
            });
            if !middle_ok {
                continue;
            }
            let last_sel = sel_lines[n - 1];
            let last_ok = expanded_lines[start + n - 1].starts_with(last_sel)
                || expanded_lines[start + n - 1].contains(last_sel.trim());
            if last_ok {
                candidates.push((start as u32 + 1, (start + n) as u32));
            }
        }
    }

    pick_candidate(&candidates, clicked_line)
}

pub(crate) fn pick_candidate(
    candidates: &[(u32, u32)],
    clicked_line: Option<u32>,
) -> Option<(u32, u32)> {
    if candidates.is_empty() {
        return None;
    }
    let Some(clicked) = clicked_line else {
        return Some(candidates[0]);
    };
    if let Some(&containing) = candidates
        .iter()
        .find(|&&(from, to)| clicked >= from && clicked <= to)
    {
        return Some(containing);
    }
    candidates.iter().copied().min_by_key(|&(from, to)| {
        if clicked < from {
            from - clicked
        } else {
            clicked - to
        }
    })
}

pub(crate) fn build_code_reply(
    path: &str,
    lines: &[&str],
    selected: &str,
    clicked_line: Option<(u32, &str)>,
) -> Option<(ReplyTo, Option<(String, String)>)> {
    if path.is_empty() {
        return None;
    }
    let name = files::name_of(path);
    let trimmed_sel = selected.trim();
    if !trimmed_sel.is_empty()
        && let Some((from, to)) =
            selection_line_range(lines, selected, clicked_line.map(|(n, _)| n))
        && clicked_line.is_none_or(|(clicked, _)| clicked >= from && clicked <= to)
    {
        let section = is_markdown_path(path)
            .then(|| markdown_section_before(lines, from))
            .flatten();
        let reply_excerpt =
            excerpt::reply_selection(trimmed_sel).unwrap_or_else(|| trimmed_sel.to_owned());
        let reply = ReplyTo::file(
            path.to_owned(),
            name,
            Some(ReplyPart::Selection {
                section,
                from: Some(from),
                to: Some(to),
            }),
            reply_excerpt,
        );
        return Some((reply, Some(("Copy".to_owned(), selected.to_owned()))));
    }

    if let Some((line_num, line_text)) = clicked_line {
        let trimmed_line = line_text.trim();
        let reply_excerpt = excerpt::reply_selection(trimmed_line).unwrap_or_default();
        let part = if is_markdown_path(path) {
            ReplyPart::Prose {
                section: markdown_section_before(lines, line_num),
                line: Some(line_num),
            }
        } else {
            ReplyPart::Lines {
                from: line_num,
                to: line_num,
            }
        };
        let copy =
            (!trimmed_line.is_empty()).then(|| ("Copy line".to_owned(), line_text.to_owned()));
        let reply = ReplyTo::file(path.to_owned(), name, Some(part), reply_excerpt);
        return Some((reply, copy));
    }

    let reply = ReplyTo::file(path.to_owned(), name, None, String::new());
    Some((reply, None))
}

pub(crate) fn build_markdown_reply(
    path: &str,
    source: &str,
    selected: &str,
    source_range: Option<Range<usize>>,
) -> Option<(ReplyTo, Option<(String, String)>)> {
    if path.is_empty() {
        return None;
    }
    let name = files::name_of(path);
    let lines: Vec<&str> = source.lines().collect();
    let trimmed_sel = selected.trim();
    if !trimmed_sel.is_empty() {
        let range = source_range
            .and_then(|range| byte_range_to_lines(source, range))
            .or_else(|| selection_line_range(&lines, selected, None));
        let (from, to) = match range {
            Some((from, to)) => (Some(from), Some(to)),
            None => (None, None),
        };
        let section = from.and_then(|f| markdown_section_before(&lines, f));
        let reply_excerpt =
            excerpt::reply_selection(trimmed_sel).unwrap_or_else(|| trimmed_sel.to_owned());
        let reply = ReplyTo::file(
            path.to_owned(),
            name,
            Some(ReplyPart::Selection { section, from, to }),
            reply_excerpt,
        );
        return Some((reply, Some(("Copy".to_owned(), selected.to_owned()))));
    }

    let opening = excerpt::reply_opening(&[Block::text(source)])
        .map(|(text, _)| text)
        .unwrap_or_default();
    let reply = ReplyTo::file(path.to_owned(), name, None, opening);
    Some((reply, None))
}

pub(crate) fn menu_lines(
    reply_to: ReplyTo,
    copy: Option<(String, String)>,
    on_reply: impl Fn(ReplyTo, &mut Window, &mut App) + 'static,
    on_copy: impl Fn(String, &mut Window, &mut App) + 'static,
) -> Vec<CardMenuLine> {
    let mut lines = vec![CardMenuLine {
        label: "Reply".to_owned(),
        icon: Some("reply"),
        project_icon: None,
        on: false,
        danger: false,
        run: Rc::new(move |window, cx| {
            TextSelection::clear(window, cx);
            on_reply(reply_to.clone(), window, cx);
        }),
    }];
    if let Some((label, text)) = copy {
        lines.push(CardMenuLine {
            label,
            icon: Some("copy"),
            project_icon: None,
            on: false,
            danger: false,
            run: Rc::new(move |window, cx| on_copy(text.clone(), window, cx)),
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn selection_line_range_disambiguates_by_clicked_line() {
        let lines = [
            "fn a() {",
            "    return;",
            "}",
            "fn b() {",
            "    return;",
            "}",
        ];
        assert_eq!(
            selection_line_range(&lines, "return;", Some(5)),
            Some((5, 5))
        );
        assert_eq!(
            selection_line_range(&lines, "return;", Some(2)),
            Some((2, 2))
        );
        assert_eq!(
            selection_line_range(&lines, "fn b() {\n    return;\n}", Some(4)),
            Some((4, 6))
        );
    }

    #[test]
    fn markdown_section_ignores_headings_inside_fenced_code() {
        let lines = [
            "# Overview",
            "",
            "```sh",
            "# not a heading",
            "echo hi",
            "```",
            "Body text.",
            "## Trade-offs ##",
            "Option B.",
        ];
        assert_eq!(
            markdown_section_before(&lines, 7).as_deref(),
            Some("Overview")
        );
        assert_eq!(
            markdown_section_before(&lines, 9).as_deref(),
            Some("Trade-offs")
        );
    }

    #[test]
    fn build_code_reply_populates_markdown_section_and_lines() {
        let source = "# Plan\n\n## Details\n\nKeep the menu simple.\n";
        let lines: Vec<&str> = source.lines().collect();
        let (reply, copy) = build_code_reply(
            "docs/plan.md",
            &lines,
            "menu simple",
            Some((5, "Keep the menu simple.")),
        )
        .unwrap();
        assert_eq!(
            reply.part.as_deref(),
            Some(&ReplyPart::Selection {
                section: Some("Details".into()),
                from: Some(5),
                to: Some(5),
            })
        );
        assert_eq!(reply.excerpt, "menu simple");
        assert_eq!(copy, Some(("Copy".into(), "menu simple".into())));
    }

    #[test]
    fn build_code_reply_ignores_unrelated_selection_from_another_file_or_line() {
        let lines = ["fn one() {}", "fn two() {}"];
        let (reply, _) = build_code_reply(
            "src/b.rs",
            &lines,
            "from another file",
            Some((2, "fn two() {}")),
        )
        .unwrap();
        assert_eq!(
            reply.part.as_deref(),
            Some(&ReplyPart::Lines { from: 2, to: 2 })
        );
        assert_eq!(reply.excerpt, "fn two() {}");

        let (reply_other_line, _) =
            build_code_reply("src/b.rs", &lines, "fn one()", Some((2, "fn two() {}"))).unwrap();
        assert_eq!(
            reply_other_line.part.as_deref(),
            Some(&ReplyPart::Lines { from: 2, to: 2 })
        );
    }

    #[test]
    fn build_markdown_reply_uses_source_byte_range() {
        let source = "# Intro\n\nFirst.\n\n## Notes\n\nSecond line.\n";
        let start = source.find("Second").unwrap();
        let end = start + "Second line.".len();
        let (reply, _) =
            build_markdown_reply("BRIEF.md", source, "Second line.", Some(start..end)).unwrap();
        assert_eq!(
            reply.part.as_deref(),
            Some(&ReplyPart::Selection {
                section: Some("Notes".into()),
                from: Some(7),
                to: Some(7),
            })
        );
    }
}
