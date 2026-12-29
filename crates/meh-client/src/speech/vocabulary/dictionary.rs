use std::sync::LazyLock;

static COMMON: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("common.txt").lines().collect());
static OTHERS: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("ordinary.txt").lines().collect());

const ONLY_ENGLISH: [&str; 10] = [
    "the", "and", "to", "it", "that", "this", "with", "you", "your", "my",
];
const SMALL: [&str; 62] = [
    "a", "i", "an", "am", "as", "at", "be", "by", "do", "go", "he", "if", "in", "is", "it", "me",
    "my", "no", "of", "oh", "on", "or", "so", "to", "up", "us", "we", "all", "and", "any", "are",
    "but", "can", "did", "for", "had", "has", "her", "him", "his", "how", "its", "let", "not",
    "our", "out", "she", "the", "too", "was", "who", "why", "you", "from", "have", "that", "them",
    "then", "they", "this", "were", "with",
];

pub fn is_common(word: &str) -> bool {
    COMMON.binary_search(&word).is_ok()
}

pub fn is_ordinary(word: &str) -> bool {
    word.len() < 2 || is_common(word) || OTHERS.binary_search(&word).is_ok()
}

pub fn is_small(word: &str) -> bool {
    SMALL.contains(&word)
}

pub fn is_english(text: &str) -> bool {
    let words = text.split(|it: char| !it.is_alphabetic() && !"'’".contains(it));
    let words = words.filter(|it| it.starts_with(char::is_lowercase) && !it.contains(['\'', '’']));
    let words: Vec<_> = words.collect();
    if words.iter().any(|it| ONLY_ENGLISH.contains(it)) {
        return true;
    }
    let unknown = words.iter().filter(|it| !is_ordinary(it)).count();
    unknown < 2 || unknown * 2 < words.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_in_order_so_each_can_be_found() {
        assert!(COMMON.is_sorted() && OTHERS.is_sorted());
        assert!(
            ["will", "go", "century"]
                .map(is_common)
                .iter()
                .all(|it| *it)
        );
        assert!(
            ["sentry", "colour", "color"]
                .map(is_ordinary)
                .iter()
                .all(|it| *it)
        );
        assert!(!["sentry", "kramer"].map(is_common).iter().any(|it| *it));
        assert!(!is_ordinary("kramer"));
    }

    #[test]
    fn another_language_is_told_apart() {
        for (text, is) in [
            ("Ask Kramer to review it", true),
            ("Kramer", true),
            ("I don't know, he's in Versal", true),
            ("Ich habe gestern mit Kramer gesprochen", false),
            ("J'ai parlé avec Kramer hier soir", false),
            ("Вчера я говорил с ним", false),
            ("Ho parlato con Tory del piano", false),
            ("Hij zegt dat Cramer in de tent is", false),
            ("Update the repo config on Superbase", true),
            ("Is superbase down", true),
        ] {
            assert_eq!(is_english(text), is, "{text}");
        }
    }
}
