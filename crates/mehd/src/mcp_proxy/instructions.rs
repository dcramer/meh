const LONGEST: usize = 4096;
const LONGEST_MISSING: usize = 512;
const LONGEST_FIRST_LINE: usize = 250;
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
    let missing = cut(&locked_out.join(", "), LONGEST_MISSING);
    let missing = (!locked_out.is_empty()).then(|| {
        format!("No tools from these, since the person has to sign in to them in meh: {missing}.")
    });
    let both: Vec<_> = start.into_iter().chain(missing).collect();
    both.join("\n\n")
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
    let line = words.trim().lines().next().unwrap_or_default().trim_end();
    let sentence = line.split_once(". ").map_or(line, |(first, _)| first);
    sentence.trim_end_matches('.')
}

pub fn together(all: &[Said], locked_out: &[String]) -> String {
    let start = starts(all, locked_out);
    let title = |its: &Said| format!("\n\n# {}\n", its.name);
    let mut speak: Vec<_> = all
        .iter()
        .filter(|its| !its.words.trim().is_empty())
        .collect();
    speak.sort_by_key(|its| its.words.trim().len());
    let titles: usize = speak.iter().map(|its| title(its).len()).sum();
    let mut left = LONGEST.saturating_sub(start.len() + titles);
    let mut most = 0;
    for (at, its) in speak.iter().enumerate() {
        most = left / (speak.len() - at);
        let takes = its.words.trim().len();
        if takes > most {
            break;
        }
        left -= takes;
        most = takes;
    }
    let mut text = start;
    for its in all.iter().filter(|its| !its.words.trim().is_empty()) {
        text += &title(its);
        text += &cut(its.words.trim(), most);
    }
    text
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
