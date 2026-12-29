use crate::{
    content::Block,
    event::{Step, StepKind, StepStatus},
    goal, step_summary,
};

const MOST: usize = 160;
const MOST_OF_A_QUESTION: usize = 1200;
pub const REPLY_EXCERPT_LIMIT: usize = 400;
pub const REPLY_SELECTION_LIMIT: usize = 2_000;

pub fn given(title: &str) -> Option<&str> {
    Some(title.trim()).filter(|title| !title.is_empty())
}

pub fn title(its: Option<&str>, content: &[Block]) -> String {
    let its = its.and_then(given);
    its.map_or_else(|| title_from(content), str::to_owned)
}

fn title_from(content: &[Block]) -> String {
    const MAX: usize = 48;
    let text = content.iter().find_map(|block| match block {
        Block::Text { text } => text.lines().map(str::trim).find(|line| !line.is_empty()),
        _ => None,
    });
    let Some(line) = text else {
        return "New thread".to_owned();
    };
    let line = goal::in_words(line);
    let end = line
        .match_indices(['.', '?', '!'])
        .map(|(at, _)| at + 1)
        .find(|&end| line[end..].chars().next().is_none_or(char::is_whitespace));
    let sentence = line[..end.unwrap_or(line.len())].trim_end_matches(['.', '!']);
    if sentence.chars().count() <= MAX {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(MAX).collect();
    let words = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(words, _)| words);
    format!("{}…", words.trim_end_matches([',', ';', ':']))
}

pub fn question(asked: &str) -> Option<String> {
    let all = sentences(asked);
    let asks = all.iter().rfind(|one| one.ends_with('?'));
    asks.or(all.first()).map(|one| short(one))
}

pub fn whole_question(asked: &str) -> String {
    let lines = asked.lines().map(|line| plain(line.trim_end()));
    let whole = lines.collect::<Vec<_>>().join("\n");
    let whole = whole.trim();
    if whole.chars().count() <= MOST_OF_A_QUESTION {
        return whole.to_owned();
    }
    let cut: String = whole.chars().take(MOST_OF_A_QUESTION).collect();
    format!("{}…", cut.trim_end())
}

pub fn said(content: &[Block]) -> Option<String> {
    let text = |block: &Block| match block {
        Block::Text { text } => sentences(text).pop(),
        _ => None,
    };
    content.iter().rev().find_map(text).map(|one| short(&one))
}

pub fn opens_with(content: &[Block]) -> Option<String> {
    let text = |block: &Block| match block {
        Block::Text { text } => sentences(text).into_iter().next(),
        _ => None,
    };
    content.iter().find_map(text).map(|one| short(&one))
}

pub fn asked(content: &[Block]) -> String {
    let texts = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(paragraphs(text).join(" ")),
        _ => None,
    });
    let words = texts.collect::<Vec<_>>().join(" ");
    let words: Vec<_> = words.split_whitespace().collect();
    short(&words.join(" "))
}

pub fn reply_opening(content: &[Block]) -> Option<(String, bool)> {
    let joined: Vec<_> = content
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let raw = joined.join("\n\n");
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let prose: Vec<_> = paragraphs(raw)
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let cleaned = if prose.is_empty() {
        raw.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with("~~~"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        prose.join(" ")
    };
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    let (excerpt, cut) = clamp_chars(cleaned, REPLY_EXCERPT_LIMIT);
    let raw_longer = raw.chars().count() > REPLY_EXCERPT_LIMIT;
    Some((excerpt, cut || raw_longer))
}

pub fn reply_selection(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (excerpt, _) = clamp_chars(trimmed, REPLY_SELECTION_LIMIT);
    Some(excerpt)
}

fn clamp_chars(text: &str, max: usize) -> (String, bool) {
    let mut indices = text.char_indices();
    let Some((cut_at, _)) = indices.nth(max) else {
        return (text.to_owned(), false);
    };
    let prefix = &text[..cut_at];
    let trimmed = prefix
        .rsplit_once(|c: char| c.is_whitespace())
        .filter(|(head, _)| head.chars().count() >= max / 2)
        .map_or(prefix, |(head, _)| head)
        .trim_end();
    (format!("{trimmed}…"), true)
}

pub fn result(step: &Step) -> Option<String> {
    let tests = step.brief.and_then(|brief| brief.tests);
    let tests = tests.or_else(|| step_summary::tests_in(step));
    if let Some(tests) = tests {
        let failed = (tests.failed > 0).then(|| format!("{} failed", tests.failed));
        let passed = (tests.passed > 0).then(|| format!("{} passed", tests.passed));
        let both: Vec<_> = failed.into_iter().chain(passed).collect();
        return Some(both.join(", "));
    }
    if step.kind != StepKind::Run && step.status != StepStatus::Failed {
        return None;
    }
    let text = step.result.iter().rev().find_map(|block| match block {
        Block::Text { text } => text.lines().rev().map(str::trim).find(|it| has_words(it)),
        _ => None,
    });
    text.map(short)
}

fn has_words(line: &str) -> bool {
    line.chars().any(char::is_alphanumeric)
}

pub fn line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(short(line))
}

pub fn subject(step: &Step) -> Option<String> {
    line(&step.subject).map(|line| line.trim_end_matches(['\\', ' ']).to_owned())
}

pub fn step(step: &Step) -> Option<String> {
    let subject = subject(step)?;
    let doing = match step.kind {
        StepKind::Read => "Reading",
        StepKind::Search => "Searching for",
        StepKind::Edit => "Editing",
        StepKind::Run => "Running",
        StepKind::Other => "Using",
    };
    Some(short(&format!("{doing} {subject}")))
}

fn short(text: &str) -> String {
    if text.chars().count() <= MOST {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MOST).collect();
    let words = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(words, _)| words);
    format!("{words}…")
}

fn sentences(text: &str) -> Vec<String> {
    paragraphs(text).iter().flat_map(|one| split(one)).collect()
}

fn paragraphs(text: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut in_code = false;
    let mut folds = 0_usize;
    for line in text.lines().map(str::trim) {
        let is_fence = line.starts_with("```") || line.starts_with("~~~");
        in_code ^= is_fence;
        let is_folded = folds > 0 || line.starts_with("<details");
        if is_folded && !in_code {
            folds += line.matches("<details").count();
            folds = folds.saturating_sub(line.matches("</details>").count());
        }
        let is_rule = line.len() > 2 && line.chars().all(|c| matches!(c, '-' | '*' | '_'));
        if is_fence || in_code || is_folded || line.is_empty() || line.starts_with('|') || is_rule {
            all.push(String::new());
            continue;
        }
        let said = unmarked(line);
        if said.len() != line.len() {
            all.push(String::new());
        }
        if let Some(last) = all.last_mut() {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(said);
        }
    }
    all.iter().map(|one| plain(one)).collect()
}

pub fn unmarked(line: &str) -> &str {
    let rest = line.trim_start_matches(['#', '>']);
    if rest.len() != line.len() && rest.starts_with(' ') {
        return rest.trim_start();
    }
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let numbered = (number.len() != line.len())
        .then(|| number.strip_prefix(". ").or(number.strip_prefix(") ")))
        .flatten();
    let bullet = ["- ", "* ", "+ "].iter().find_map(|b| line.strip_prefix(b));
    numbered.or(bullet).unwrap_or(line).trim_start()
}

pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        let link = rest[at + 1..].split_once("](").and_then(|(name, after)| {
            let (_, after) = after.split_once(')')?;
            (!name.contains(['[', ']'])).then_some((name, after))
        });
        let Some((name, after)) = link else {
            out.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
            continue;
        };
        out.push_str(&rest[..at]);
        out.push_str(name);
        rest = after;
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

fn split(paragraph: &str) -> Vec<String> {
    let mut all = vec![];
    let mut start = 0;
    let mut letters = paragraph.char_indices().peekable();
    while let Some((_, c)) = letters.next() {
        if !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        while letters
            .next_if(|(_, c)| {
                matches!(
                    c,
                    '.' | '!' | '?' | '"' | '\'' | '”' | '’' | ')' | '*' | '_'
                )
            })
            .is_some()
        {}
        if let Some(&(at, next)) = letters.peek()
            && next.is_whitespace()
        {
            all.push(&paragraph[start..at]);
            start = at;
        }
    }
    all.push(&paragraph[start..]);
    all.into_iter()
        .map(|one| one.trim().to_owned())
        .filter(|one| !one.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(text: &str) -> Option<String> {
        said(&[Block::Text { text: text.into() }])
    }

    #[test]
    fn a_thread_is_called_what_it_was_given_or_else_what_was_asked() {
        let asked = [Block::text("\nFix the race. It fails on Mondays.")];
        assert_eq!(title(Some(" Mondays "), &asked), "Mondays");
        for nothing in [None, Some(""), Some(" \n")] {
            assert_eq!(title(nothing, &asked), "Fix the race");
            assert_eq!(title(nothing, &[]), "New thread");
        }
    }

    #[test]
    fn a_whole_question_keeps_its_lines() {
        assert_eq!(
            whole_question("Drop `old`?\n\n- **Yes:** it's unused\n- **No**\n"),
            "Drop old?\n\n- Yes: it's unused\n- No"
        );
        let long = whole_question(&"word ".repeat(1000));
        assert!(long.ends_with("word…"), "{long}");
        assert!(long.chars().count() <= MOST_OF_A_QUESTION + 1);
    }

    #[test]
    fn a_question_is_the_part_that_asks() {
        let gist = |text| question(text).unwrap();
        assert_eq!(
            gist("11 queries in `billing` were never checked. How should I fix them?"),
            "How should I fix them?"
        );
        assert_eq!(
            gist("Which one?\n\n- Keep it. It works.\n- Drop it."),
            "Which one?"
        );
        assert_eq!(
            gist("Pick a color. Any will do."),
            "Pick a color.",
            "nothing in it asks"
        );
        assert_eq!(question("  \n"), None);
    }

    #[test]
    fn what_was_said_is_its_last_sentence_without_the_markup() {
        let gist = |text| last(text).unwrap();
        assert_eq!(
            gist("Ten are fine. **Fixing** `due.rs` now."),
            "Fixing due.rs now."
        );
        assert_eq!(
            gist("See [the log](https://a.b/c) and v0.9.1 of [x]."),
            "See the log and v0.9.1 of [x]."
        );
        assert_eq!(
            gist("It builds.\n\n```rust\nfn main() {}\n```\n"),
            "It builds."
        );
        assert_eq!(gist("Done:\n1. One thing\n2. Another"), "Another");
        assert_eq!(gist("One line\nwrapped here"), "One line wrapped here");
        assert_eq!(last("| a | b |\n| - | - |\n"), None, "only a table");
        assert_eq!(
            gist("It works.\n\n<details><summary>Log</summary>\n\nA line.\n\n</details>"),
            "It works."
        );
        assert_eq!(
            gist("<details>\n```\n</details>\n```\nA line.\n</details>\nDone."),
            "Done."
        );
    }

    #[test]
    fn a_long_one_ends_at_a_word() {
        let gist = last(&"wörd ".repeat(90)).unwrap();
        assert!(gist.ends_with("wörd…") && gist.chars().count() <= MOST + 1);
    }

    #[test]
    fn a_step_says_what_it_is_doing() {
        let running = |subject: &str| Step {
            id: "1".into(),
            kind: StepKind::Run,
            subject: subject.into(),
            status: StepStatus::Running,
            files: vec![],
            result: vec![],
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: None,
        };
        assert_eq!(
            step(&running("cargo test \\\n  -p auth")).as_deref(),
            Some("Running cargo test")
        );
        assert_eq!(step(&running("")), None);
    }

    #[test]
    fn titles_are_short() {
        let title = |text: &str| title(None, &[Block::text(text)]);
        assert_eq!(title("\n Fix the race. Then test it."), "Fix the race");
        assert_eq!(title("Why is CI red?"), "Why is CI red?");
        assert_eq!(
            title("Make index.html teal. Then commit."),
            "Make index.html teal"
        );
        let long = title("Two concurrent requests can both see an expired token and refresh");
        assert_eq!(long, "Two concurrent requests can both see an expired…");
    }

    #[test]
    fn reply_opening_clamps_long_text_and_falls_back_for_code_only_messages() {
        assert_eq!(reply_opening(&[]), None);
        assert_eq!(reply_opening(&[Block::text("   \n  ")]), None);
        let short = reply_opening(&[Block::text("Short **answer** with `code`.")]).unwrap();
        assert_eq!(short, ("Short answer with code.".to_owned(), false));

        let long_text = "word ".repeat(120);
        let (excerpt, cut) = reply_opening(&[Block::text(&long_text)]).unwrap();
        assert!(cut);
        assert!(excerpt.ends_with('…'));
        assert!(excerpt.chars().count() <= REPLY_EXCERPT_LIMIT + 1);

        let code_only = "```rust\nfn main() {\n    println!(\"hi\");\n}\n```";
        let (excerpt, cut) = reply_opening(&[Block::text(code_only)]).unwrap();
        assert!(!cut);
        assert!(excerpt.contains("fn main()"));
        assert!(!excerpt.contains("```"));
    }

    #[test]
    fn reply_selection_trims_and_clamps_at_selection_limit() {
        assert_eq!(reply_selection("   \n\t "), None);
        assert_eq!(
            reply_selection("  line one\nline two  ").as_deref(),
            Some("line one\nline two")
        );
        let long = "a ".repeat(1500);
        let clamped = reply_selection(&long).unwrap();
        assert!(clamped.ends_with('…'));
        assert!(clamped.chars().count() <= REPLY_SELECTION_LIMIT + 1);
    }
}
