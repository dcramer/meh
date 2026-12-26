use crate::Output;
use meh_proto::event::Live;

const MAX_BUFFER_BYTES: usize = 16 * 1024;
const MAX_SUMMARY_CHARS: usize = 240;
const FALLBACK_CHARS: usize = 120;

#[derive(Default)]
pub struct ThoughtLine {
    buffer: String,
    first_sentence: Option<String>,
    emitted: Option<String>,
    started: bool,
}

impl ThoughtLine {
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.first_sentence = None;
        self.emitted = None;
        self.started = false;
    }

    pub fn start(&mut self) -> Output {
        self.clear();
        self.started = true;
        Output::Live(Live::Thinking { summary: None })
    }

    pub fn push(&mut self, chunk: &str) -> Option<Output> {
        if !chunk.is_empty() {
            self.buffer.push_str(chunk);
            if self.first_sentence.is_none() {
                self.first_sentence = extract_first_sentence(&self.buffer);
            }
            trim_buffer(&mut self.buffer);
        }
        let summary = self.summary();
        if !self.started {
            self.started = true;
            self.emitted = summary.clone();
            return Some(Output::Live(Live::Thinking { summary }));
        }
        if summary.is_some() && summary != self.emitted {
            self.emitted = summary.clone();
            return Some(Output::Live(Live::Thinking { summary }));
        }
        None
    }

    fn summary(&self) -> Option<String> {
        if let Some(heading) = latest_heading(&self.buffer) {
            return clean_summary(&plain_text(&heading));
        }
        if let Some(sentence) = &self.first_sentence {
            return Some(sentence.clone());
        }
        fallback_prefix(&self.buffer)
    }
}

fn trim_buffer(buffer: &mut String) {
    if buffer.len() <= MAX_BUFFER_BYTES * 2 {
        return;
    }
    let mut cut = buffer.len() - MAX_BUFFER_BYTES;
    while cut < buffer.len() && !buffer.is_char_boundary(cut) {
        cut += 1;
    }
    if let Some(offset) = buffer[cut..].find('\n') {
        buffer.drain(..cut + offset + 1);
    } else {
        buffer.drain(..cut);
    }
}

fn latest_heading(markdown: &str) -> Option<String> {
    let mut heading = None;
    let mut fence: Option<(char, usize)> = None;
    let mut rest = markdown;
    while let Some((line, after)) = rest.split_once('\n') {
        rest = after;
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if let Some((marker, count)) = fence {
            if is_closing_fence(trimmed, marker, count) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(trimmed) {
            fence = Some(opened);
            continue;
        }
        if let Some(found) = heading_line(line) {
            heading = Some(found.to_owned());
        }
    }
    heading
}

fn opening_fence(trimmed: &str) -> Option<(char, usize)> {
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == marker).count();
    if count < 3 {
        return None;
    }
    if marker == '`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((marker, count))
}

fn is_closing_fence(trimmed: &str, marker: char, min_count: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == marker).count();
    count >= min_count && trimmed[count..].trim().is_empty()
}

fn heading_line(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let trimmed = line[indent..].trim_end();
    let inner = trimmed.strip_prefix("**")?.strip_suffix("**")?;
    let inner = inner.trim();
    (!inner.is_empty() && !inner.contains('*')).then_some(inner)
}

fn extract_first_sentence(text: &str) -> Option<String> {
    let cleaned = plain_text(text);
    let trimmed = cleaned.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(end) = sentence_end(trimmed) {
        return clean_summary(&trimmed[..end]);
    }
    if let Some((before, _)) = text.trim_start().split_once("\n\n") {
        let plain = plain_text(before);
        if !plain.trim().is_empty() {
            return clean_summary(&plain);
        }
    }
    None
}

fn fallback_prefix(text: &str) -> Option<String> {
    let cleaned = plain_text(text);
    let trimmed = cleaned.trim();
    if trimmed.chars().count() < FALLBACK_CHARS {
        return None;
    }
    clean_summary(trimmed)
}

fn sentence_end(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if matches!(ch, '。' | '！' | '？') {
            let mut end = idx + ch.len_utf8();
            while let Some(&(_, next)) = chars.peek() {
                if matches!(next, '"' | '\'' | '”' | '’' | ')' | '」' | '』') {
                    end += next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            return Some(end);
        }
        if matches!(ch, '.' | '?' | '!') {
            let mut end = idx + ch.len_utf8();
            while let Some(&(_, next)) = chars.peek() {
                if matches!(next, '"' | '\'' | '”' | '’' | ')') {
                    end += next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            if chars.peek().is_some_and(|&(_, next)| next.is_whitespace()) {
                return Some(end);
            }
        }
    }
    None
}

fn plain_text(input: &str) -> String {
    let unlinked = strip_links(input);
    let mut out = String::with_capacity(unlinked.len());
    let mut lines = unlinked.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = strip_leading_markers(line.trim());
        out.push_str(&strip_emphasis(trimmed));
        if lines.peek().is_some() {
            out.push(' ');
        }
    }
    out
}

fn strip_leading_markers(mut line: &str) -> &str {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes > 0 && line.as_bytes().get(hashes) == Some(&b' ') {
        line = line[hashes + 1..].trim_start();
    }
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        line = rest.trim_start();
    }
    line
}

fn strip_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(mid) = after.find("](") else {
            out.push('[');
            rest = after;
            continue;
        };
        let label = &after[..mid];
        let url_part = &after[mid + 2..];
        let Some(end) = url_part.find(')') else {
            out.push('[');
            rest = after;
            continue;
        };
        if label.contains('\n') || url_part[..end].contains('\n') {
            out.push('[');
            rest = after;
            continue;
        }
        out.push_str(label);
        rest = &url_part[end + 1..];
    }
    out.push_str(rest);
    out
}

fn strip_emphasis(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                out.push_str(&after[..end]);
                rest = &after[end + 1..];
                continue;
            }
            out.push('`');
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("**") {
            let can_open = after.chars().next().is_some_and(|c| !c.is_whitespace());
            if can_open && let Some(end) = after.find("**") {
                let inner = &after[..end];
                if !inner.is_empty()
                    && inner.chars().last().is_some_and(|c| !c.is_whitespace())
                    && !inner.contains('`')
                {
                    out.push_str(inner);
                    rest = &after[end + 2..];
                    continue;
                }
            }
            out.push_str("**");
            rest = after;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn clean_summary(input: &str) -> Option<String> {
    let collapsed: String = input.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= MAX_SUMMARY_CHARS {
        return Some(collapsed);
    }
    let mut cut = collapsed
        .char_indices()
        .nth(MAX_SUMMARY_CHARS - 1)
        .map_or(collapsed.len(), |(idx, _)| idx);
    if let Some(space) = collapsed[..cut].rfind(' ')
        && space > cut / 2
    {
        cut = space;
    }
    Some(format!("{}…", collapsed[..cut].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary_of(output: Option<Output>) -> Option<Option<String>> {
        match output {
            Some(Output::Live(Live::Thinking { summary })) => Some(summary),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn latest_completed_heading_wins_and_updates_in_place() {
        let mut thought = ThoughtLine::default();
        assert_eq!(summary_of(thought.push("**Checking")), Some(None));
        assert_eq!(
            summary_of(thought.push(" delivery**\n")),
            Some(Some("Checking delivery".into()))
        );
        assert_eq!(summary_of(thought.push("Looking at session.rs.\n\n")), None);
        assert_eq!(summary_of(thought.push("**Updating")), None);
        assert_eq!(
            summary_of(thought.push(" read point**\nMore detail.")),
            Some(Some("Updating read point".into()))
        );
    }

    #[test]
    fn heading_inside_code_fence_is_ignored() {
        let mut thought = ThoughtLine::default();
        assert_eq!(
            summary_of(thought.push("**Real heading**\n```\n**Not a heading**\n```\n")),
            Some(Some("Real heading".into()))
        );
    }

    #[test]
    fn plain_prose_emits_first_sentence_once() {
        let mut thought = ThoughtLine::default();
        assert_eq!(
            summary_of(thought.push("Initial layout reveals ")),
            Some(None)
        );
        assert_eq!(
            summary_of(thought.push("generic clutter. Rebuilding from real span aggregates.")),
            Some(Some("Initial layout reveals generic clutter.".into()))
        );
        assert_eq!(summary_of(thought.push(" More details follow.")), None);
    }

    #[test]
    fn keeps_literal_double_asterisks_in_globs_and_strips_links_and_backticks() {
        let mut thought = ThoughtLine::default();
        assert_eq!(
            summary_of(
                thought.push("Compare **/*.ts and [notes](file:///a) in `session.rs`. More")
            ),
            Some(Some("Compare **/*.ts and notes in session.rs.".into()))
        );
        assert_eq!(
            summary_of(thought.push("\n**Updating [the tests](file:///a.rs) in `session.rs`**\n")),
            Some(Some("Updating the tests in session.rs".into()))
        );
    }

    #[test]
    fn clear_resets_for_the_next_block() {
        let mut thought = ThoughtLine::default();
        thought.push("**First**\n");
        thought.clear();
        assert_eq!(
            summary_of(thought.push("**First**\n")),
            Some(Some("First".into()))
        );
    }
}
