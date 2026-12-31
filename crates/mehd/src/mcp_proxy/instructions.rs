use serde_json::{Map, Value, json};

const LONGEST: usize = 4096;
const LONGEST_MISSING: usize = 512;
const LONGEST_FIRST_LINE: usize = 250;
const LONGEST_SUMMARY: usize = 1024;
const LONGEST_ON_REQUEST: usize = 64 * 1024;
pub const TOOL: &str = "instructions";
const CUT: &str = "…";

pub struct Said<'a> {
    pub name: &'a str,
    pub prefix: String,
    pub words: &'a str,
}

fn starts(all: &[Said], locked_out: &[String]) -> String {
    let names = all.iter().map(|its| format!("{}_", its.prefix));
    let names = names.collect::<Vec<_>>().join(", ");
    let start = format!("{names}: each tool's name starts with its connector's.");
    let start = (!all.is_empty()).then(|| with_first_sentences(cut(&start, LONGEST / 2), all));
    let both: Vec<_> = start.into_iter().chain(missing(locked_out)).collect();
    both.join("\n\n")
}

fn missing(locked_out: &[String]) -> Option<String> {
    let names = cut(&locked_out.join(", "), LONGEST_MISSING);
    (!locked_out.is_empty()).then(|| {
        format!("No tools from these, since the person has to sign in to them in meh: {names}.")
    })
}

fn with_first_sentences(names: String, all: &[Said]) -> String {
    let sentences = all.iter().map(|its| (its, first_sentence(its.words)));
    let mut sentences: Vec<_> = sentences
        .filter(|(_, sentence)| !sentence.is_empty())
        .map(|(its, sentence)| format!(" {}: {sentence}.", its.name))
        .collect();
    sentences.sort_by_key(String::len);
    sentences.into_iter().fold(names, |line, sentence| {
        match line.len() + sentence.len() <= LONGEST_FIRST_LINE {
            true => line + &sentence,
            false => line,
        }
    })
}

fn first_sentence(words: &str) -> &str {
    let mut lines = words.lines().map(str::trim);
    let line = lines.find(|line| !line.is_empty() && !line.starts_with('#'));
    let line = line.unwrap_or_default();
    let sentence = line.split_once(". ").map_or(line, |(first, _)| first);
    sentence.trim_end_matches('.')
}

pub fn together(all: &[Said], locked_out: &[String]) -> String {
    up_to(LONGEST, all, locked_out)
}

pub fn on_request(all: &[Said], locked_out: &[String]) -> String {
    up_to(LONGEST_ON_REQUEST, all, locked_out)
}

fn up_to(longest: usize, all: &[Said], locked_out: &[String]) -> String {
    let start = starts(all, locked_out);
    let title = |its: &Said| format!("\n\n# {}\n", its.name);
    let speak: Vec<_> = all
        .iter()
        .filter(|its| !its.words.trim().is_empty())
        .collect();
    let titles: usize = speak.iter().map(|its| title(its).len()).sum();
    let lengths = speak.iter().map(|its| its.words.trim().len()).collect();
    let most = longest_that_fits(lengths, longest.saturating_sub(start.len() + titles));
    let mut text = start;
    for its in all.iter().filter(|its| !its.words.trim().is_empty()) {
        text += &title(its);
        text += &cut(its.words.trim(), most);
    }
    text
}

pub fn tool(
    all: &[Said],
    locked_out: &[String],
    meta: Option<Map<String, Value>>,
) -> Option<Value> {
    let speak = all
        .iter()
        .map(|its| (its, first_sentence(its.words)))
        .filter(|(_, sentence)| !sentence.is_empty());
    let speak: Vec<_> = speak.collect();
    let missing = missing(locked_out).map(|missing| format!("\n{missing}"));
    if speak.is_empty() && missing.is_none() {
        return None;
    }
    let missing = missing.unwrap_or_default();
    let intro = "What the person's connectors want you to know. Call this for all of it.";
    let start = |its: &Said| format!("\n- {}_: ", its.prefix);
    let starts: usize = speak.iter().map(|(its, _)| start(its).len()).sum();
    let lengths = speak.iter().map(|(_, sentence)| sentence.len()).collect();
    let most = longest_that_fits(
        lengths,
        LONGEST_SUMMARY.saturating_sub(intro.len() + starts + missing.len()),
    );
    let lines = speak
        .iter()
        .map(|(its, sentence)| start(its) + &cut(sentence, most));
    let description = intro.to_owned() + &lines.collect::<String>() + &missing;
    let mut tool = json!({
        "name": TOOL,
        "description": cut(&description, LONGEST_SUMMARY),
        "inputSchema": {"type": "object", "properties": {}},
        "annotations": {"readOnlyHint": true, "openWorldHint": false},
    });
    if let Some(meta) = meta {
        tool["_meta"] = meta.into();
    }
    Some(tool)
}

fn longest_that_fits(mut lengths: Vec<usize>, mut left: usize) -> usize {
    lengths.sort_unstable();
    let mut most = 0;
    for (at, &length) in lengths.iter().enumerate() {
        most = left / (lengths.len() - at);
        if length > most {
            break;
        }
        left -= length;
        most = length;
    }
    most
}

fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(most.saturating_sub(CUT.len()));
    let whole_words = text[..end].rfind(char::is_whitespace).unwrap_or(end);
    format!("{}{CUT}", text[..whole_words].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHAT_CODEX_LISTS: usize = 247;

    fn said<'a>(name: &'a str, words: &'a str) -> Said<'a> {
        let prefix = name.to_ascii_lowercase();
        Said {
            name,
            prefix,
            words,
        }
    }

    #[test]
    fn the_connectors_come_first_and_then_what_each_says() {
        let both = [
            said("Sentry", "Find the issue first.\n"),
            said("Linear", ""),
        ];
        let all = together(&both, &[]);
        let expected = "sentry_, linear_: each tool's name starts with its connector's. \
                        Sentry: Find the issue first.\n\n\
                        # Sentry\nFind the issue first.";
        assert_eq!(all, expected);
    }

    #[test]
    fn the_only_line_codex_shows_has_each_first_sentence_that_fits() {
        let long = format!("Use it for {}. Then stop.", "issues, ".repeat(30));
        let all = [
            said("Tracker", &long),
            said(
                "Board",
                "Call `check_in` before any work. Skip it for questions.",
            ),
            said("Docs", "Search first\nThen read"),
        ];
        let text = together(&all, &[]);
        let expected = "tracker_, board_, docs_: each tool's name starts with its connector's. \
                        Docs: Search first. Board: Call `check_in` before any work.";
        assert_eq!(text.lines().next(), Some(expected));
        assert!(expected.len() <= WHAT_CODEX_LISTS);
        assert!(text.contains(long.trim()), "{text}");
    }

    #[test]
    fn a_tool_has_the_first_sentence_of_each_for_agents_that_dont_get_instructions() {
        let both = [
            said("Board", "Call `check_in` before any work. Then go on."),
            said("Quiet", ""),
            said("Docs", "Search first\nThen read"),
        ];
        let meta = Map::from_iter([("maker/alwaysLoad".to_owned(), json!(true))]);
        let tool = tool(&both, &[], Some(meta)).unwrap();
        let expected = "What the person's connectors want you to know. Call this for all of it.\n\
                        - board_: Call `check_in` before any work\n- docs_: Search first";
        assert_eq!(tool["description"], expected);
        assert_eq!(tool["_meta"], json!({"maker/alwaysLoad": true}));
        assert!(super::tool(&both[1..2], &[], None).is_none());
    }

    #[test]
    fn that_tool_also_says_which_need_a_sign_in() {
        let tool = tool(&[], &["mild".to_owned()], None).unwrap();
        let expected = "What the person's connectors want you to know. Call this for all of it.\n\
                        No tools from these, since the person has to sign in to them in meh: mild.";
        assert_eq!(tool["description"], expected);
    }

    #[test]
    fn whats_asked_for_isnt_cut() {
        let much = "all about boards ".repeat(1000);
        let all = [said("Board", &much), said("Docs", &much)];
        assert!(!together(&all, &[]).contains(much.trim()));
        assert_eq!(on_request(&all, &[]).matches(much.trim()).count(), 2);
    }

    #[test]
    fn a_heading_isnt_the_first_sentence() {
        assert_eq!(
            first_sentence("# Linear\n\nSearch first. Then go."),
            "Search first"
        );
        assert_eq!(first_sentence("# Linear"), "");
    }

    #[test]
    fn that_tool_stays_short_and_names_each_however_many_there_are() {
        let long = format!("Use é for {}. Then stop.", "issues, ".repeat(300));
        let names: Vec<_> = (0..12).map(|n| format!("Tracker{n}")).collect();
        let mut all: Vec<_> = names.iter().map(|name| said(name, &long)).collect();
        all.push(said("Board", "Call `check_in` first."));
        let tool = tool(&all, &[], None).unwrap();
        let text = tool["description"].as_str().unwrap();
        assert!(text.len() <= LONGEST_SUMMARY, "{}", text.len());
        assert!(
            names
                .iter()
                .all(|name| text.contains(&name.to_ascii_lowercase()))
        );
        assert!(text.ends_with("- board_: Call `check_in` first"), "{text}");
    }

    #[test]
    fn one_that_needs_a_sign_in_is_named_so_the_agent_knows_why_it_has_no_tools() {
        let missing = "No tools from these, since the person has to sign in to them in meh: mild.";
        let mild = ["mild".to_owned()];
        assert_eq!(together(&[], &mild), missing);
        let expected =
            format!("linear_: each tool's name starts with its connector's.\n\n{missing}");
        assert_eq!(together(&[said("Linear", "")], &mild), expected);
    }

    #[test]
    fn one_that_says_a_lot_leaves_room_for_the_others() {
        let much = "all about boards ".repeat(1000);
        let names: Vec<_> = (0..12).map(|n| format!("Tracker{n}")).collect();
        let mut all: Vec<_> = names.iter().map(|name| said(name, &much)).collect();
        all.push(said("Notes", "Look first."));
        let text = together(&all, &[]);
        assert!(text.len() <= LONGEST, "{}", text.len());
        assert!(text.len() > LONGEST * 9 / 10, "{}", text.len());
        assert!(text.ends_with("# Notes\nLook first."), "{text}");
        assert!(text[..WHAT_CODEX_LISTS].contains("notes_"), "{text}");
        assert_eq!(text.matches(CUT).count(), 12);
    }
}
