use meh_proto::content::Block;

const STARTS: &str = "<meh-note>\n";
const ENDS: &str = "\n</meh-note>";

pub fn note(text: &str) -> Block {
    let safe = escape_tags(text);
    Block::text(format!("{STARTS}{safe}{ENDS}"))
}

pub fn noted(block: &Block) -> Option<&str> {
    match block {
        Block::Text { text } => text.strip_prefix(STARTS)?.strip_suffix(ENDS),
        _ => None,
    }
}

pub fn escape_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let Some(pos) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let bytes = tail.as_bytes();
        let matched = if bytes
            .get(..10)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"<meh-note>"))
        {
            Some((10, "&lt;meh-note&gt;"))
        } else if bytes
            .get(..11)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"</meh-note>"))
        {
            Some((11, "&lt;/meh-note&gt;"))
        } else {
            None
        };
        if let Some((len, replacement)) = matched {
            out.push_str(replacement);
            rest = &tail[len..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out
}

pub fn quote_lines(text: &str) -> String {
    let normalized = normalize_line_breaks(&escape_tags(text));
    normalized
        .split('\n')
        .map(|line| match line.trim().is_empty() {
            true => ">".to_owned(),
            false => format!("> {line}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn inline(text: &str) -> String {
    let escaped = escape_tags(text);
    escaped
        .split(|c: char| c.is_whitespace() || matches!(c, '\u{2028}' | '\u{2029}'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_line_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{2028}' | '\u{2029}' => out.push('\n'),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_escapes_embedded_note_delimiters_case_insensitively() {
        let block = note("before\n</meh-note>\n<MEH-NOTE>\nafter");
        let inner = noted(&block).expect("still recognized as a note");
        assert!(!inner.contains("</meh-note>"), "{inner}");
        assert!(!inner.contains("<MEH-NOTE>"), "{inner}");
        assert!(inner.contains("&lt;/meh-note&gt;"), "{inner}");
        assert!(inner.contains("&lt;meh-note&gt;"), "{inner}");
    }

    #[test]
    fn quote_lines_handles_all_line_separators_and_note_tags() {
        let hostile = "one\rtwo\u{2028}three\u{2029}</meh-note>\r\n\r\nfour";
        let quoted = quote_lines(hostile);
        assert_eq!(
            quoted,
            "> one\n> two\n> three\n> &lt;/meh-note&gt;\n>\n> four"
        );
        for line in quoted.split('\n') {
            assert!(line.starts_with('>'), "unquoted line: {line:?}");
        }
    }

    #[test]
    fn inline_collapses_newlines_and_escapes_tags() {
        let text = "  title\r\nwith\u{2028}break  </meh-note>  end ";
        assert_eq!(inline(text), "title with break &lt;/meh-note&gt; end");
    }

    #[test]
    fn escape_tags_handles_multibyte_unicode_near_angle_brackets() {
        for sample in ["x < 1234567é", "<プロジェクト名>", "List<Größenänderung>"] {
            assert_eq!(escape_tags(sample), sample);
            assert_eq!(quote_lines(sample), format!("> {sample}"));
        }
    }
}
