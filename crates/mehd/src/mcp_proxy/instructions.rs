use serde_json::{Map, Value, json};
use std::iter::once;

const LONGEST: usize = 16 * 1024;
const LONGEST_FIRST_LINE: usize = 120;
const LONGEST_SUMMARY: usize = 1024;
const CUT: &str = "…";
const TOOL: &str = "instructions";

fn is_heading(line: &str) -> bool {
    line.trim().is_empty() || line.trim_start().starts_with('#')
}

pub fn first_sentence(words: &str) -> &str {
    let line = words.lines().find(|line| !is_heading(line));
    let line = line.unwrap_or_default().trim();
    let sentence = line.split_once(". ").map_or(line, |(first, _)| first);
    sentence.trim_end_matches('.')
}

pub fn for_agent(words: &str) -> String {
    let words = words.trim();
    let sentence = first_sentence(words);
    if sentence.is_empty() {
        return cut(words, LONGEST);
    }
    let headings = words
        .split_inclusive('\n')
        .take_while(|line| is_heading(line));
    let words = &words[headings.map(str::len).sum::<usize>()..];
    let line = words.lines().next().unwrap_or_default();
    if line.len() <= LONGEST_FIRST_LINE {
        return cut(words, LONGEST);
    }
    let summary = cut(sentence, LONGEST_FIRST_LINE);
    cut(&format!("{summary}\n\n{words}"), LONGEST)
}

pub fn tool_names() -> impl Iterator<Item = String> {
    once(TOOL.to_owned()).chain((2..).map(|n| format!("{TOOL}_{n}")))
}

pub fn tool(name: &str, words: &str, meta: Option<Map<String, Value>>) -> Value {
    let about = cut(first_sentence(words), LONGEST_SUMMARY);
    let mut tool = json!({
        "name": name,
        "description": format!("{about}. Call this for all that this server wants you to know."),
        "inputSchema": {"type": "object", "properties": {}},
        "annotations": {"readOnlyHint": true, "openWorldHint": false},
    });
    if let Some(meta) = meta {
        tool["_meta"] = meta.into();
    }
    tool
}

pub fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(most.saturating_sub(CUT.len()));
    let whole_words = text[..end].rfind(char::is_whitespace).unwrap_or(end);
    text[..whole_words].trim_end().to_owned() + CUT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_server_says_stays_as_it_is_if_it_starts_with_a_short_sentence() {
        let words = "Find issues. Then fix them.\n\n# How\nCall `search`.";
        assert_eq!(for_agent(words), words);
        assert_eq!(for_agent(&format!("\n# Tracker\n\n{words}\n")), words);
        assert_eq!(for_agent(" \n"), "");
        assert_eq!(for_agent("# Only a title"), "# Only a title");
    }

    #[test]
    fn a_long_first_line_gets_a_short_one_before_it() {
        let long = "Find all there is to know ".repeat(10);
        let said = for_agent(&long);
        let (first, rest) = said.split_once("\n\n").unwrap();
        assert!(first.ends_with(CUT) && first.len() <= LONGEST_FIRST_LINE);
        assert_eq!(rest, long.trim());
        let more = format!("Find issues. {long}");
        let said = for_agent(&more);
        assert_eq!(said, format!("Find issues\n\n{}", more.trim()));
    }

    #[test]
    fn a_broken_server_cant_fill_a_conversation() {
        assert!(for_agent(&"長 ".repeat(LONGEST)).len() <= LONGEST);
        let described = tool(TOOL, &"many words ".repeat(LONGEST), None);
        assert!(described["description"].as_str().unwrap().len() < 2 * LONGEST_SUMMARY);
    }
}
