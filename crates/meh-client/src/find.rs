const FEW: usize = 8;

pub fn is_many(count: usize) -> bool {
    count > FEW
}

pub fn score(typed: &str, name: &str, also: &str) -> Option<u32> {
    let typed = typed.trim().to_lowercase();
    let (name, also) = (name.to_lowercase(), also.to_lowercase());
    let starts = |text: &str, word: &str| {
        text.match_indices(word).any(|(at, _)| {
            text[..at]
                .chars()
                .next_back()
                .is_none_or(|before| !before.is_alphanumeric())
        })
    };
    let mut score = if !typed.is_empty() && name.starts_with(&typed) {
        10
    } else {
        0
    };
    for word in typed.split_whitespace() {
        score += match () {
            () if starts(&name, word) => 4,
            () if name.contains(word) => 2,
            () if starts(&also, word) => 1,
            () => return None,
        };
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_starts_with_it_is_the_best_find() {
        let found = |name, also| score(" Web ", name, also);
        assert!(found("web-shop", "") > found("the web", ""));
        assert!(found("the web", "") > found("cobweb", ""));
        assert!(found("cobweb", "") > found("api", "web team"));
        assert_eq!(found("api", "cobweb"), None);
    }

    #[test]
    fn every_word_has_to_be_somewhere() {
        assert!(score("claude work", "Claude", "me@work.example").is_some());
        assert_eq!(score("claude home", "Claude", "me@work.example"), None);
        assert_eq!(score("", "Claude", ""), Some(0));
    }
}
