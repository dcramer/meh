const LONGEST: usize = 4096;
const CUT: &str = "…";

pub struct Said<'a> {
    pub name: &'a str,
    pub prefix: String,
    pub words: &'a str,
}

pub fn together(all: &[Said]) -> String {
    let names = all.iter().map(|its| format!("{}_", its.prefix));
    let names = names.collect::<Vec<_>>().join(", ");
    let start = format!("{names}: each tool's name starts with its connector's.");
    let start = cut(&start, LONGEST / 2);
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
        let all = together(&[
            said("Sentry", "Find the issue first.\n"),
            said("Linear", ""),
        ]);
        let expected = "sentry_, linear_: each tool's name starts with its connector's.\n\n\
                        # Sentry\nFind the issue first.";
        assert_eq!(all, expected);
    }

    #[test]
    fn one_that_says_a_lot_leaves_room_for_the_others() {
        let much = "all about boards ".repeat(1000);
        let names: Vec<_> = (0..12).map(|n| format!("Tracker{n}")).collect();
        let mut all: Vec<_> = names.iter().map(|name| said(name, &much)).collect();
        all.push(said("Notes", "Look first."));
        let text = together(&all);
        assert!(text.len() <= LONGEST, "{}", text.len());
        assert!(text.len() > LONGEST * 9 / 10, "{}", text.len());
        assert!(text.ends_with("# Notes\nLook first."), "{text}");
        assert!(text[..WHAT_CODEX_LISTS].contains("notes_"), "{text}");
        assert_eq!(text.matches(CUT).count(), 12);
    }
}
