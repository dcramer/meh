const LONGEST: usize = 240;
pub const LONGEST_FOR_AGENTS: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub name: String,
    pub description: String,
}

pub fn about(sheet: &str) -> About {
    let whole = whole(sheet);
    About {
        description: shortened(&whole.description),
        ..whole
    }
}

pub fn for_agents(sheet: &str) -> About {
    let whole = whole(sheet);
    About {
        description: for_agents_at_most(&whole.description),
        ..whole
    }
}

pub fn whole(sheet: &str) -> About {
    let mut lines = sheet.trim_start_matches('\u{feff}').lines().peekable();
    let mut about = About::default();
    if lines.next().map(str::trim_end) != Some("---") {
        return about;
    }
    while let Some(line) = lines.next().filter(|line| line.trim_end() != "---") {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let its = match key {
            "name" => &mut about.name,
            "description" => &mut about.description,
            _ => continue,
        };
        let mut words = vec![value.trim()];
        while let Some(more) =
            lines.next_if(|line| line.starts_with([' ', '\t']) || line.is_empty())
        {
            words.push(more.trim());
        }
        *its = said(&words);
    }
    about
}

fn said(words: &[&str]) -> String {
    let is_a_block = words[0].starts_with(['>', '|']);
    let words = &words[usize::from(is_a_block)..];
    let text = words.iter().flat_map(|line| line.split_whitespace());
    let text = text.collect::<Vec<_>>().join(" ");
    if is_a_block {
        return text;
    }
    if text.starts_with('"') {
        let read = serde_json::from_str(&text);
        return read.unwrap_or_else(|_| text.trim_matches('"').to_owned());
    }
    if let Some(quoted) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return quoted.replace("''", "'");
    }
    text.split(" #")
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn shortened(text: &str) -> String {
    at_most(LONGEST, text)
}

pub fn for_agents_at_most(text: &str) -> String {
    at_most(LONGEST_FOR_AGENTS, text)
}

fn at_most(longest: usize, text: &str) -> String {
    if text.chars().count() <= longest {
        return text.to_owned();
    }
    let kept: String = text.chars().take(longest - 1).collect();
    let kept = kept
        .rsplit_once(' ')
        .map_or(kept.as_str(), |(kept, _)| kept);
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_read_however_its_written() {
        for (written, said) in [
            ("Ships it: fast # really", "Ships it: fast"),
            ("\"Ships \\\"it\\\"\"", "Ships \"it\""),
            ("'Ships it''s'", "Ships it's"),
            (">-\n  Ships\n  it\n\n  now", "Ships it now"),
            ("|\n  Ships\n  it", "Ships it"),
            ("Ships\n  it", "Ships it"),
            ("", ""),
        ] {
            let sheet = format!("---\nname: ship\ndescription: {written}\nmore: x\n---\nname: no");
            let about = about(&sheet);
            assert_eq!(
                (about.name.as_str(), about.description.as_str()),
                ("ship", said)
            );
        }
    }

    #[test]
    fn only_a_header_says_anything() {
        assert_eq!(about(""), About::default());
        assert_eq!(about("Ship.\nname: ship"), About::default());
        assert_eq!(about("---\nmetadata:\n  name: x\n---\n"), About::default());
    }

    #[test]
    fn a_long_description_ends_between_words() {
        let about = about(&format!("---\ndescription: {}\n---", "word ".repeat(100)));
        assert!(about.description.ends_with("word…"));
        assert!(about.description.chars().count() <= LONGEST);
    }
}
