use similar::{Algorithm, DiffOp, capture_diff_slices};

const MAX_INTRALINE_BYTES: usize = 2000;
const MAX_INTRALINE_BLOCK: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_number: Option<u32>,
    pub new_number: Option<u32>,
    pub text: String,
    pub changed: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub context: String,
    pub lines: Vec<DiffLine>,
}

impl Hunk {
    pub fn range_label(&self) -> String {
        if self.new_count == 0 {
            return match self.old_count {
                0 | 1 => format!("Line {} removed", self.old_start),
                count => format!(
                    "Lines {}–{} removed",
                    self.old_start,
                    self.old_start.saturating_add(count - 1)
                ),
            };
        }
        match self.new_count {
            1 => format!("Line {}", self.new_start),
            count => format!(
                "Lines {}–{}",
                self.new_start,
                self.new_start.saturating_add(count - 1)
            ),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedDiff {
    pub hunks: Vec<Hunk>,
    pub added: u32,
    pub removed: u32,
    pub is_binary: bool,
}

impl ParsedDiff {
    pub fn is_empty(&self) -> bool {
        self.hunks.iter().all(|hunk| hunk.lines.is_empty())
    }

    pub fn max_line_number(&self) -> u32 {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .flat_map(|line| [line.old_number, line.new_number])
            .flatten()
            .max()
            .unwrap_or(0)
    }
}

pub fn parse(text: &str) -> ParsedDiff {
    let mut parsed = ParsedDiff::default();
    let mut current: Option<Hunk> = None;
    let mut old_line = 0_u32;
    let mut new_line = 0_u32;

    for raw in text.lines() {
        if current.is_none() && (raw.starts_with("Binary files ") || raw == "GIT binary patch") {
            parsed.is_binary = true;
            continue;
        }
        if let Some(hunk) = parse_hunk_header(raw) {
            if let Some(mut finished) = current.replace(hunk) {
                annotate_intraline(&mut finished.lines);
                parsed.hunks.push(finished);
            }
            if let Some(hunk) = &current {
                old_line = hunk.old_start;
                new_line = hunk.new_start;
            }
            continue;
        }
        let Some(hunk) = current.as_mut() else {
            continue;
        };
        if raw.starts_with('\\') {
            continue;
        }
        match raw.as_bytes().first().copied() {
            Some(b'+') => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Added,
                    old_number: None,
                    new_number: Some(new_line),
                    text: expand_tabs(&raw[1..]),
                    changed: Vec::new(),
                });
                new_line = new_line.saturating_add(1);
                parsed.added = parsed.added.saturating_add(1);
            }
            Some(b'-') => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Removed,
                    old_number: Some(old_line),
                    new_number: None,
                    text: expand_tabs(&raw[1..]),
                    changed: Vec::new(),
                });
                old_line = old_line.saturating_add(1);
                parsed.removed = parsed.removed.saturating_add(1);
            }
            Some(b' ') => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_number: Some(old_line),
                    new_number: Some(new_line),
                    text: expand_tabs(&raw[1..]),
                    changed: Vec::new(),
                });
                old_line = old_line.saturating_add(1);
                new_line = new_line.saturating_add(1);
            }
            None => {
                hunk.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_number: Some(old_line),
                    new_number: Some(new_line),
                    text: String::new(),
                    changed: Vec::new(),
                });
                old_line = old_line.saturating_add(1);
                new_line = new_line.saturating_add(1);
            }
            _ => {}
        }
    }

    if let Some(mut finished) = current {
        annotate_intraline(&mut finished.lines);
        parsed.hunks.push(finished);
    }

    parsed
}

fn expand_tabs(text: &str) -> String {
    if text.contains('\t') {
        text.replace('\t', "    ")
    } else {
        text.to_owned()
    }
}

fn parse_hunk_header(line: &str) -> Option<Hunk> {
    let rest = line.strip_prefix("@@ -")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let context = rest[end + 3..].trim().to_owned();
    let (old_part, new_part) = ranges.split_once(" +")?;
    let (old_start, old_count) = parse_range(old_part)?;
    let (new_start, new_count) = parse_range(new_part)?;
    Some(Hunk {
        old_start,
        old_count,
        new_start,
        new_count,
        context,
        lines: Vec::new(),
    })
}

fn parse_range(part: &str) -> Option<(u32, u32)> {
    match part.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((part.parse().ok()?, 1)),
    }
}

fn annotate_intraline(lines: &mut [DiffLine]) {
    let mut at = 0;
    while at < lines.len() {
        if lines[at].kind != LineKind::Removed {
            at += 1;
            continue;
        }
        let rem_start = at;
        while at < lines.len() && lines[at].kind == LineKind::Removed {
            at += 1;
        }
        let rem_end = at;
        let add_start = at;
        while at < lines.len() && lines[at].kind == LineKind::Added {
            at += 1;
        }
        let add_end = at;
        let rem_len = rem_end - rem_start;
        let add_len = add_end - add_start;
        if add_len == 0 || rem_len > MAX_INTRALINE_BLOCK || add_len > MAX_INTRALINE_BLOCK {
            continue;
        }
        for pair in 0..rem_len.min(add_len) {
            let (removed_spans, added_spans) =
                intraline_spans(&lines[rem_start + pair].text, &lines[add_start + pair].text);
            lines[rem_start + pair].changed = removed_spans;
            lines[add_start + pair].changed = added_spans;
        }
    }
}

fn intraline_spans(old: &str, new: &str) -> (Vec<Span>, Vec<Span>) {
    if old.is_empty()
        || new.is_empty()
        || old.len() > MAX_INTRALINE_BYTES
        || new.len() > MAX_INTRALINE_BYTES
        || old == new
    {
        return (Vec::new(), Vec::new());
    }
    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);
    let old_slices: Vec<&str> = old_tokens.iter().map(|token| token.text).collect();
    let new_slices: Vec<&str> = new_tokens.iter().map(|token| token.text).collect();
    let ops = capture_diff_slices(Algorithm::Patience, &old_slices, &new_slices);

    let mut equal_bytes = 0_usize;
    let mut old_spans = Vec::new();
    let mut new_spans = Vec::new();

    for op in ops {
        match op {
            DiffOp::Equal { old_index, len, .. } => {
                for token in &old_tokens[old_index..old_index + len] {
                    equal_bytes += token.text.len();
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => push_span(&mut old_spans, &old_tokens[old_index..old_index + old_len]),
            DiffOp::Insert {
                new_index, new_len, ..
            } => push_span(&mut new_spans, &new_tokens[new_index..new_index + new_len]),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                push_span(&mut old_spans, &old_tokens[old_index..old_index + old_len]);
                push_span(&mut new_spans, &new_tokens[new_index..new_index + new_len]);
            }
        }
    }

    if equal_bytes == 0 || equal_bytes * 20 < (old.len() + new.len()) * 3 {
        return (Vec::new(), Vec::new());
    }

    (old_spans, new_spans)
}

struct Piece<'a> {
    start: usize,
    text: &'a str,
}

fn push_span(spans: &mut Vec<Span>, tokens: &[Piece<'_>]) {
    let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
        return;
    };
    let span = Span {
        start: first.start,
        end: last.start + last.text.len(),
    };
    if let Some(previous) = spans.last_mut()
        && previous.end == span.start
    {
        previous.end = span.end;
    } else {
        spans.push(span);
    }
}

fn tokenize(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if is_word_char(ch) {
            chars.next();
            let mut end = start + ch.len_utf8();
            while let Some(&(at, next)) = chars.peek() {
                if !is_word_char(next) {
                    break;
                }
                chars.next();
                end = at + next.len_utf8();
            }
            out.push(Piece {
                start,
                text: &text[start..end],
            });
        } else if ch.is_whitespace() {
            chars.next();
            let mut end = start + ch.len_utf8();
            while let Some(&(at, next)) = chars.peek() {
                if !next.is_whitespace() {
                    break;
                }
                chars.next();
                end = at + next.len_utf8();
            }
            out.push(Piece {
                start,
                text: &text[start..end],
            });
        } else {
            chars.next();
            let end = start + ch.len_utf8();
            out.push(Piece {
                start,
                text: &text[start..end],
            });
        }
    }
    out
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hunks_line_numbers_and_intraline_changes() {
        let raw = "\
diff --git a/docs/adapters.md b/docs/adapters.md
index 111..222 100644
--- a/docs/adapters.md
+++ b/docs/adapters.md
@@ -384,4 +384,5 @@ Set `saved` to `true`
 context line
-Send `thinks` while reasoning.
+Send `thinks` while reasoning, or `thinking` with a summary
+when the agent provides one.
 tail
";
        let diff = parse(raw);
        assert!(!diff.is_binary);
        assert_eq!((diff.added, diff.removed), (2, 1));
        assert_eq!(diff.hunks.len(), 1);
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.range_label(), "Lines 384–388");
        assert_eq!(hunk.context, "Set `saved` to `true`");
        assert_eq!(hunk.lines.len(), 5);
        assert_eq!(
            (hunk.lines[0].old_number, hunk.lines[0].new_number),
            (Some(384), Some(384))
        );
        assert_eq!(
            (hunk.lines[1].old_number, hunk.lines[1].new_number),
            (Some(385), None)
        );
        assert_eq!(
            (hunk.lines[2].old_number, hunk.lines[2].new_number),
            (None, Some(385))
        );
        assert_eq!(
            (hunk.lines[3].old_number, hunk.lines[3].new_number),
            (None, Some(386))
        );
        assert_eq!(
            (hunk.lines[4].old_number, hunk.lines[4].new_number),
            (Some(386), Some(387))
        );

        let removed = &hunk.lines[1];
        assert_eq!(removed.changed.len(), 1);
        assert_eq!(
            &removed.text[removed.changed[0].start..removed.changed[0].end],
            "."
        );

        let added = &hunk.lines[2];
        assert_eq!(added.changed.len(), 1);
        assert_eq!(
            &added.text[added.changed[0].start..added.changed[0].end],
            ", or `thinking` with a summary"
        );
        assert!(hunk.lines[3].changed.is_empty());
    }

    #[test]
    fn skips_intraline_on_totally_different_lines_and_handles_binary() {
        let diff = parse("@@ -1 +1 @@\n-foo_bar()\n+completely unrelated sentence 12345\n");
        assert!(diff.hunks[0].lines[0].changed.is_empty());
        assert!(diff.hunks[0].lines[1].changed.is_empty());

        let binary = parse("diff --git a/a.png b/a.png\nBinary files a/a.png and b/a.png differ\n");
        assert!(binary.is_binary);
        assert!(binary.is_empty());
    }

    #[test]
    fn expands_tabs_before_intraline_offsets() {
        let diff = parse("@@ -1 +1 @@\n-\tlet a = 1;\n+\tlet b = 1;\n");
        let removed = &diff.hunks[0].lines[0];
        let added = &diff.hunks[0].lines[1];
        assert_eq!(removed.text, "    let a = 1;");
        assert_eq!(
            &removed.text[removed.changed[0].start..removed.changed[0].end],
            "a"
        );
        assert_eq!(
            &added.text[added.changed[0].start..added.changed[0].end],
            "b"
        );
    }

    #[test]
    fn handles_single_line_and_deleted_only_hunks() {
        let single = parse("@@ -5 +5 @@\n-old\n+new\n");
        assert_eq!(single.hunks[0].range_label(), "Line 5");

        let deleted = parse("@@ -10,3 +9,0 @@\n-a\n-b\n-c\n");
        assert_eq!(deleted.hunks[0].range_label(), "Lines 10–12 removed");
    }
}
