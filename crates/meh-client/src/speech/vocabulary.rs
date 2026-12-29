mod dictionary;
mod phonetics;

use dictionary::{is_common, is_english, is_ordinary, is_small};
use meh_link::shared::State;
use phonetics::Sound;
use std::cmp::Reverse;

const ALIKE_PERCENT: usize = 6;
const TOO_SHORT_TO_TELL: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vocabulary {
    hints: Vec<String>,
    all: Vec<Yours>,
    replaced: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Yours {
    word: String,
    letters: String,
    sound: Option<Sound>,
    parts: usize,
}

struct Heard<'a> {
    letters: String,
    parts: usize,
    after: &'a str,
}

impl Yours {
    fn new(word: &str) -> Self {
        let letters = letters(word);
        Self {
            sound: sound(&letters),
            parts: word.split(joins).count(),
            word: word.to_owned(),
            letters,
        }
    }
}

impl Vocabulary {
    pub fn of(state: &State) -> Self {
        let sayable = state.words.keys().filter(|it| !is_in_signs(it));
        let replaced = state.words.iter().flat_map(|(word, of)| {
            let heard = of.heard_as.iter();
            heard.map(|heard| (lowercase(heard), word.clone()))
        });
        let with_signs = state.words.keys().filter(|it| has_signs(it));
        let as_spelled = with_signs.map(|it| (lowercase(it), it.clone()));
        let mut replaced: Vec<_> = replaced.chain(as_spelled).collect();
        replaced.sort_by_key(|(heard, _)| Reverse(heard.len()));
        Self {
            all: sayable.map(|it| Yours::new(it)).collect(),
            hints: state.words.keys().cloned().collect(),
            replaced,
        }
    }

    pub fn hints(&self) -> Vec<String> {
        self.hints.clone()
    }

    pub fn correct(&self, said: &str) -> String {
        if self.hints.is_empty() {
            return said.to_owned();
        }
        let knows_the_sounds = is_english(said);
        let mut correct = String::with_capacity(said.len());
        let (mut rest, mut is_inside) = (said, false);
        while let Some(letter) = rest.chars().next() {
            let before = &said[..said.len() - rest.len()];
            let found = (!is_inside)
                .then(|| {
                    self.starts(rest)
                        .or_else(|| self.meant(before, rest, knows_the_sounds))
                })
                .flatten();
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

    fn meant<'a>(
        &'a self,
        before: &str,
        said: &'a str,
        knows_the_sounds: bool,
    ) -> Option<(&'a str, &'a str)> {
        if is_an_ending(before) {
            return None;
        }
        let most = self.all.iter().map(|it| it.parts).max()? + 1;
        let heard = self.heard(said, most);
        for heard in heard.iter().rev() {
            let mut same = self.all.iter().filter(|it| it.letters == heard.letters);
            let (Some(yours), another) = (same.next(), same.next()) else {
                continue;
            };
            let is_kept = heard.parts == 1 && is_common(&heard.letters);
            let is_yours = !is_kept && another.is_none();
            return is_yours.then_some((&*yours.word, heard.after));
        }
        if !knows_the_sounds {
            return None;
        }
        let is_a_name = is_a_name(before, said);
        let near = heard.iter().filter_map(|heard| {
            if heard.parts == 1 && is_ordinary(&heard.letters) && !is_a_name {
                return None;
            }
            let (apart, yours) = self.nearest(heard)?;
            Some((apart, heard.parts, yours, heard.after))
        });
        let (.., yours, after) = near.min_by_key(|(apart, parts, ..)| (*apart, *parts))?;
        Some((&*yours.word, after))
    }

    fn heard<'a>(&self, said: &'a str, most: usize) -> Vec<Heard<'a>> {
        let mut all: Vec<Heard<'a>> = vec![];
        let mut rest = said;
        while all.len() < most {
            let end = rest.find(|it| !is_in_a_word(it)).unwrap_or(rest.len());
            let (part, after) = rest.split_at(end);
            let its = letters(part);
            let is_first = all.is_empty();
            let is_its_own = !is_first
                && (is_small(&its)
                    || self.starts(rest).is_some()
                    || (part.starts_with(char::is_uppercase) && !is_ordinary(&its)));
            if part.is_empty() || goes_on(after) || is_its_own {
                break;
            }
            let before = all.last().map_or("", |it| &*it.letters);
            all.push(Heard {
                letters: format!("{before}{its}"),
                parts: all.len() + 1,
                after,
            });
            let Some(next) = after.strip_prefix(joins).filter(|_| !is_small(&its)) else {
                break;
            };
            rest = next;
        }
        all
    }

    fn nearest(&self, heard: &Heard<'_>) -> Option<(usize, &Yours)> {
        let sound = sound(&heard.letters)?;
        let near = self.all.iter().filter_map(|yours| {
            Some((yours.sound.as_ref()?.is_like(&sound, ALIKE_PERCENT)?, yours))
        });
        let mut near: Vec<_> = near.collect();
        near.sort_by_key(|(apart, _)| *apart);
        match near[..] {
            [(first, _), (second, _), ..] if first == second => None,
            _ => near.first().copied(),
        }
    }
}

fn is_sign(letter: char) -> bool {
    !letter.is_alphanumeric() && !joins(letter)
}

fn has_signs(word: &str) -> bool {
    word.contains(is_sign)
}

fn is_in_signs(word: &str) -> bool {
    word.starts_with(is_sign) || word.ends_with(is_sign)
}

fn joins(letter: char) -> bool {
    letter == ' ' || letter == '-'
}

fn is_an_ending(before: &str) -> bool {
    let word = before.strip_suffix(['\'', '’']);
    word.is_some_and(|it| it.ends_with(is_in_a_word))
}

fn is_a_name(before: &str, said: &str) -> bool {
    let is_in_a_sentence = before
        .trim_end_matches(' ')
        .ends_with(|it: char| it.is_alphanumeric() || it == ',');
    is_in_a_sentence && said.starts_with(char::is_uppercase)
}

fn letters(text: &str) -> String {
    let kept = text.chars().filter(|it| it.is_alphanumeric());
    kept.flat_map(char::to_lowercase).map(plain).collect()
}

fn plain(letter: char) -> char {
    match letter {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì'..='ï' | 'ī' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

fn sound(letters: &str) -> Option<Sound> {
    let is_told =
        letters.len() >= TOO_SHORT_TO_TELL && letters.bytes().all(|it| it.is_ascii_lowercase());
    is_told.then(|| Sound::of(letters))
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
    use meh_link::shared::vocabulary::VocabularyEntry;

    fn words(all: &[(&str, &[&str])]) -> Vocabulary {
        let mut state = State::default();
        for (word, heard_as) in all {
            let heard_as = heard_as.iter().map(|&it| it.to_owned()).collect();
            state
                .words
                .insert((*word).to_owned(), VocabularyEntry { heard_as });
        }
        Vocabulary::of(&state)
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
    fn a_word_alone_is_enough_for_what_sounds_like_it() {
        let words = words(&[
            ("Cramer", &[]),
            ("GitHub Actions", &[]),
            ("GitHub", &[]),
            ("Kaylee", &[]),
            ("Sentry", &[]),
            ("Supabase", &[]),
            ("Vercel", &[]),
            ("Will", &[]),
            ("Zoë", &[]),
        ]);
        assert_eq!(words.hints()[0], "Cramer");
        for (said, correct) in [
            (
                "Ask Kramer, or Kreamer's boss.",
                "Ask Cramer, or Kreamer's boss.",
            ),
            ("Kramer's page is on Versal", "Cramer's page is on Vercel"),
            ("open sentry, or Centry", "open Sentry, or Sentry"),
            (
                "Look it up in Century, please",
                "Look it up in Sentry, please",
            ),
            (
                "Move it to super base a day later",
                "Move it to Supabase a day later",
            ),
            ("Is superbase down?", "Is Supabase down?"),
            (
                "Kayleigh uses git hub actions",
                "Kaylee uses GitHub Actions",
            ),
            ("It's on get hub now", "It's on GitHub now"),
            ("Tell Zoe that zoë called", "Tell Zoë that Zoë called"),
            ("Blender's entry", "Blender's entry"),
            ("It will take a century", "It will take a century"),
            ("Century is a long time", "Century is a long time"),
            (
                "The 19th century. Century two",
                "The 19th century. Century two",
            ),
            (
                "Ask Kelly and Haley at the center",
                "Ask Kelly and Haley at the center",
            ),
            ("Add creamer, I don't mind", "Add creamer, I don't mind"),
            (
                "Ich habe gestern mit Kramer gesprochen",
                "Ich habe gestern mit Kramer gesprochen",
            ),
        ] {
            assert_eq!(words.correct(said), correct);
        }
    }

    #[test]
    fn signs_are_part_of_a_word_and_never_doubled() {
        let words = words(&[
            ("C#", &["c sharp"]),
            ("C++", &[]),
            (".env", &[]),
            ("Yahoo!", &[]),
            ("Next.js", &[]),
        ]);
        for (said, correct) in [
            (
                "We use C#, c++ and c sharp here",
                "We use C#, C++ and C# here",
            ),
            ("Plan C is in .ENV", "Plan C is in .env"),
            ("Yahoo! Or yahoo?", "Yahoo! Or yahoo?"),
            (
                "next.js, nextjs and next js",
                "Next.js, Next.js and Next.js",
            ),
        ] {
            assert_eq!(words.correct(said), correct);
        }
    }

    #[test]
    fn small_words_and_names_arent_joined_into_yours() {
        let words = words(&[
            ("Adam", &[]),
            ("Arun", &[]),
            ("Devin", &[]),
            ("iPhone", &[]),
            ("Redis", &[]),
            ("Sentry", &[]),
            ("Supabase", &[]),
            ("Acme", &["base"]),
        ]);
        for said in [
            "The button in red is broken",
            "I did a run this morning",
            "Ask the dev in charge",
            "If I phone you, we built a dam",
            "I sent Rey the file",
        ] {
            assert_eq!(words.correct(said), said);
        }
        assert_eq!(words.correct("a super base"), "a super Acme");
    }

    #[test]
    fn two_that_sound_alike_are_both_left_as_heard() {
        let both = words(&[("Cramer", &[]), ("Kramer", &[])]);
        assert_eq!(both.correct("Kramer and Cramer"), "Kramer and Cramer");
        assert_eq!(both.correct("Ask Craymer now"), "Ask Craymer now");
        let both = words(&[("Next.js", &[]), ("NextJS", &[])]);
        assert_eq!(both.correct("NextJS and Next.js"), "NextJS and Next.js");
    }
}
