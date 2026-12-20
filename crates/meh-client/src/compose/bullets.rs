use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub replace: Range<usize>,
    pub insert: String,
}

struct Bullet {
    prefix_len: usize,
    continuation: String,
}

pub fn newline(text: &str, selected: Range<usize>) -> Option<Edit> {
    let (start, end) = (selected.start, selected.end);
    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return None;
    }
    let line_start = line_start_of(text, start);
    let line_end = line_end_of(text, start);
    if end > line_end || in_code_fence(&text[..line_start]) {
        return None;
    }
    let line = &text[line_start..line_end];
    let bullet = parse_bullet(line)?;
    let prefix_end = line_start + bullet.prefix_len;
    if start < prefix_end {
        return None;
    }
    let is_empty = start == end
        && text[prefix_end..start].trim().is_empty()
        && text[end..line_end].trim().is_empty();
    if is_empty {
        return Some(Edit {
            replace: line_start..line_end,
            insert: String::new(),
        });
    }
    Some(Edit {
        replace: start..end,
        insert: format!("\n{}", bullet.continuation),
    })
}

pub fn after_newline(text: &str, cursor: usize) -> Option<Edit> {
    if cursor == 0 || cursor > text.len() || !text.is_char_boundary(cursor) {
        return None;
    }
    if text.as_bytes()[cursor - 1] != b'\n' {
        return None;
    }
    let prev_end = cursor - 1;
    let prev_content_end = match prev_end > 0 && text.as_bytes()[prev_end - 1] == b'\r' {
        true => prev_end - 1,
        false => prev_end,
    };
    let line_start = line_start_of(text, prev_content_end);
    if in_code_fence(&text[..line_start]) {
        return None;
    }
    let prev_line = &text[line_start..prev_content_end];
    let next_end = line_end_of(text, cursor);
    let after_cursor = &text[cursor..next_end];
    let whole = format!("{prev_line}{after_cursor}");
    let bullet = parse_bullet(&whole)?;
    if prev_line.len() < bullet.prefix_len {
        return None;
    }
    let is_empty =
        prev_line[bullet.prefix_len..].trim().is_empty() && after_cursor.trim().is_empty();
    if is_empty {
        return Some(Edit {
            replace: line_start..next_end,
            insert: String::new(),
        });
    }
    Some(Edit {
        replace: cursor..cursor,
        insert: bullet.continuation,
    })
}

fn line_start_of(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |nl| nl + 1)
}

fn line_end_of(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |nl| at + nl);
    match end > at && text.as_bytes()[end - 1] == b'\r' {
        true => end - 1,
        false => end,
    }
}

fn parse_bullet(line: &str) -> Option<Bullet> {
    let indent_len = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];
    let bytes = rest.as_bytes();
    let marker = *bytes.first()?;
    if !matches!(marker, b'-' | b'*') {
        return None;
    }
    let space = *bytes.get(1)?;
    if !matches!(space, b' ' | b'\t') {
        return None;
    }
    if is_rule(rest, marker) {
        return None;
    }
    let marker = marker as char;
    let after_marker = &rest[2..];
    let checkbox = ["[ ] ", "[x] ", "[X] "]
        .into_iter()
        .find(|box_| after_marker.starts_with(box_));
    match checkbox {
        Some(_) => Some(Bullet {
            prefix_len: indent_len + 6,
            continuation: format!("{indent}{marker} [ ] "),
        }),
        None => Some(Bullet {
            prefix_len: indent_len + 2,
            continuation: format!("{indent}{marker} "),
        }),
    }
}

fn is_rule(rest: &str, marker: u8) -> bool {
    let mut count = 0usize;
    for byte in rest.bytes() {
        if byte == marker {
            count += 1;
        } else if !matches!(byte, b' ' | b'\t') {
            return false;
        }
    }
    count >= 3
}

fn in_code_fence(before: &str) -> bool {
    let mut open: Option<(u8, usize)> = None;
    for line in before.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let leading = line.bytes().take_while(|byte| *byte == b' ').count();
        if leading > 3 {
            continue;
        }
        let rest = &line[leading..];
        let Some(&fence) = rest.as_bytes().first().filter(|b| matches!(b, b'`' | b'~')) else {
            continue;
        };
        let len = rest.bytes().take_while(|byte| *byte == fence).count();
        if len < 3 {
            continue;
        }
        let trailing = &rest[len..];
        match open {
            None => {
                if fence == b'`' && trailing.contains('`') {
                    continue;
                }
                open = Some((fence, len));
            }
            Some((kind, min)) => {
                if kind == fence && len >= min && trailing.trim().is_empty() {
                    open = None;
                }
            }
        }
    }
    open.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, edit: Edit) -> (String, usize) {
        let mut out = text.to_owned();
        let cursor = edit.replace.start + edit.insert.len();
        out.replace_range(edit.replace, &edit.insert);
        (out, cursor)
    }

    fn press_before(marked: &str) -> String {
        let cursor = marked.find('|').expect("cursor");
        let text = marked.replacen('|', "", 1);
        let (mut out, at) = match newline(&text, cursor..cursor) {
            Some(edit) => apply(&text, edit),
            None => {
                let mut out = text;
                out.insert(cursor, '\n');
                (out, cursor + 1)
            }
        };
        out.insert(at, '|');
        out
    }

    fn press_after(marked: &str) -> String {
        let cursor = marked.find('|').expect("cursor");
        let mut text = marked.replacen('|', "", 1);
        text.insert(cursor, '\n');
        let cursor = cursor + 1;
        let (mut out, at) = match after_newline(&text, cursor) {
            Some(edit) => apply(&text, edit),
            None => (text, cursor),
        };
        out.insert(at, '|');
        out
    }

    fn assert_both(before: &str, expected: &str) {
        assert_eq!(press_before(before), expected, "newline: {before:?}");
        assert_eq!(press_after(before), expected, "after_newline: {before:?}");
    }

    #[test]
    fn continues_dash_and_star_bullets_preserving_indent() {
        assert_both("- first|", "- first\n- |");
        assert_both("* first|", "* first\n* |");
        assert_both("  - nested|", "  - nested\n  - |");
        assert_both("  * nested|", "  * nested\n  * |");
        assert_both("\t* tabbed|", "\t* tabbed\n\t* |");
        assert_both("intro\n- one\n- two|", "intro\n- one\n- two\n- |");
        assert_both("- café 🚀|", "- café 🚀\n- |");
    }

    #[test]
    fn splits_a_bullet_in_the_middle_and_keeps_prefix_when_cursor_is_before_it() {
        assert_both("- first |second", "- first \n- |second");
        assert_both("* |second", "* \n* |second");
        assert_both("|- first", "\n|- first");
        assert_both("-| first", "-\n| first");
        assert_both("  |* first", "  \n|* first");
    }

    #[test]
    fn exits_the_list_on_an_empty_bullet() {
        assert_both("- |", "|");
        assert_both("* |", "|");
        assert_both("  - |", "|");
        assert_both("  *   |", "|");
        assert_both("- one\n- |", "- one\n|");
        assert_both("* one\n  * |\nnext", "* one\n|\nnext");
    }

    #[test]
    fn continues_and_exits_task_lists() {
        assert_both("- [ ] todo|", "- [ ] todo\n- [ ] |");
        assert_both("- [x] done|", "- [x] done\n- [ ] |");
        assert_both("  * [X] done|", "  * [X] done\n  * [ ] |");
        assert_both("- [ ] |", "|");
        assert_both("* [x] |", "|");
    }

    #[test]
    fn leaves_plain_text_emphasis_rules_and_code_fences_alone() {
        assert_both("hello|", "hello\n|");
        assert_both("-flag|", "-flag\n|");
        assert_both("*bold*|", "*bold*\n|");
        assert_both("**bold**|", "**bold**\n|");
        assert_both("--- |", "--- \n|");
        assert_both("- - -|", "- - -\n|");
        assert_both("* * *|", "* * *\n|");
        assert_both("```\n- in code|", "```\n- in code\n|");
        assert_both("~~~\n* in tilde|", "~~~\n* in tilde\n|");
        assert_both("```\ncode\n```\n- after|", "```\ncode\n```\n- after\n- |");
    }

    #[test]
    fn handles_selections_on_a_bullet_line() {
        let edit = newline("- first old", 8..11).unwrap();
        assert_eq!(apply("- first old", edit), ("- first \n- ".into(), 11));
        let edit = newline("- only", 2..6).unwrap();
        assert_eq!(apply("- only", edit), ("- \n- ".into(), 5));
        assert_eq!(newline("- a\n- b", 2..6), None);
        assert_eq!(newline("- first", 0..4), None);
        assert_eq!(newline("- café", 6..7), None);
    }
}
