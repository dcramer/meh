use meh_link::shared::State;
use std::cmp::Reverse;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words {
    all: Vec<String>,
    replaced: Vec<(String, String)>,
}

impl Words {
    pub fn of(state: &State) -> Self {
        let replaced = state.words.iter().flat_map(|(word, of)| {
            let heard = of.heard_as.iter();
            heard.map(|heard| (lowercase(heard), word.clone()))
        });
        let mut replaced: Vec<_> = replaced.collect();
        replaced.sort_by_key(|(heard, _)| Reverse(heard.len()));
        Self {
            all: state.words.keys().cloned().collect(),
            replaced,
        }
    }

    pub fn hints(&self) -> Vec<String> {
        self.all.clone()
    }

    pub fn correct(&self, said: &str) -> String {
        let mut correct = String::with_capacity(said.len());
        let (mut rest, mut is_inside) = (said, false);
        while let Some(letter) = rest.chars().next() {
            let found = (!is_inside).then(|| self.starts(rest)).flatten();
            let (with, after) = found.unwrap_or_else(|| rest.split_at(letter.len_utf8()));
            is_inside = found.is_some() || is_in_a_word(letter);
            correct.push_str(with);
            rest = after;
        }
        correct
    }

    fn starts<'a>(&'a self, said: &'a str) -> Option<(&'a str, &'a str)> {
        self.replaced.iter().find_map(|(heard, word)| {
            let after = after(said, heard)?;
            (!goes_on(after)).then_some((word.as_str(), after))
        })
    }
}

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn is_in_a_word(letter: char) -> bool {
    let has_no_spaces = matches!(
        letter,
        '\u{e00}'..='\u{eff}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
    );
    letter.is_alphanumeric() && !has_no_spaces
}

fn goes_on(after: &str) -> bool {
    let Some(ending) = after.strip_prefix(['\'', '’']) else {
        return after.starts_with(is_in_a_word);
    };
    let end = ending.find(|it| !is_in_a_word(it));
    let ending = &ending[..end.unwrap_or(ending.len())];
    !ending.is_empty() && !ending.eq_ignore_ascii_case("s")
}

fn after<'a>(said: &'a str, lowercase: &str) -> Option<&'a str> {
    let mut wanted = lowercase.chars().peekable();
    for (at, letter) in said.char_indices() {
        if wanted.peek().is_none() {
            return Some(&said[at..]);
        }
        if !letter.to_lowercase().all(|it| wanted.next() == Some(it)) {
            return None;
        }
    }
    wanted.next().is_none().then_some("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::words::Word;

    fn words(all: &[(&str, &[&str])]) -> Words {
        let mut state = State::default();
        for (word, heard_as) in all {
            let heard_as = heard_as.iter().map(|&it| it.to_owned()).collect();
            state.words.insert((*word).to_owned(), Word { heard_as });
        }
        Words::of(&state)
    }

    #[test]
    fn whats_heard_becomes_what_you_meant() {
        let words = words(&[
            ("Cramer", &["Kramer", "Kraner"]),
            ("Sentry", &["century", "sentry"]),
            ("GitHub Actions", &["get hub actions"]),
            ("GitHub", &["get hub"]),
            ("Élodie", &["ÉLODY"]),
            ("Juan", &["won", "don"]),
            ("克莱默", &["克萊默"]),
            ("Nikos", &["ΝΙΚΟΣ"]),
        ]);
        for (said, correct) in [
            ("Ask Kramer, or KRANER.", "Ask Cramer, or Cramer."),
            ("Kramer's century", "Cramer's Sentry"),
            ("(kramer)-sentry", "(Cramer)-Sentry"),
            ("Kramers and centuryold", "Kramers and centuryold"),
            ("Get hub, get hub actions", "GitHub, GitHub Actions"),
            ("élody est là", "Élodie est là"),
            ("I don't, we won’t", "I don't, we won’t"),
            ("won's and 'won'", "Juan's and 'Juan'"),
            ("问克萊默一下, 问Kramer一下", "问克莱默一下, 问Cramer一下"),
            ("ΝΙΚΟΣ", "Nikos"),
            ("", ""),
            ("Nothing to do", "Nothing to do"),
        ] {
            assert_eq!(words.correct(said), correct);
        }
    }

    #[test]
    fn one_replacement_never_leads_to_another() {
        let words = words(&[("Kramer", &["Cramer"]), ("Cramer", &["Kramer"])]);
        assert_eq!(words.correct("Kramer Cramer"), "Cramer Kramer");
    }

    #[test]
    fn a_word_alone_is_only_a_hint() {
        let words = words(&[("Will", &[])]);
        assert_eq!(words.correct("it will"), "it will");
        assert_eq!(words.hints(), ["Will"]);
    }
}
