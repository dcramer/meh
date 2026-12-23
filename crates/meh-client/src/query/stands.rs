#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    Is(String),
    Nobody,
    CantSay,
}

pub(super) struct Whose {
    by: Option<String>,
    was: Option<Who>,
    is_checked: bool,
}

impl Whose {
    pub fn kept(by: Option<String>) -> Self {
        Self {
            is_checked: by.is_none(),
            by,
            was: None,
        }
    }

    pub fn heard(by: Option<String>, was: Who) -> Self {
        Self {
            by,
            was: Some(was),
            is_checked: true,
        }
    }

    pub fn is_checked(&self) -> bool {
        self.is_checked
    }

    pub fn still_stands(&mut self, now: &Who) -> bool {
        let Some(by) = &self.by else {
            return true;
        };
        let is_theirs = matches!(now, Who::Is(now) if now == by);
        if is_theirs {
            self.was = None;
        }
        let is_newer = self.was.as_ref() == Some(now);
        self.is_checked = is_theirs || is_newer || *now == Who::CantSay;
        self.is_checked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(who: &str) -> Who {
        Who::Is(who.to_owned())
    }

    fn by(who: &str) -> Option<String> {
        Some(who.to_owned())
    }

    #[test]
    fn what_was_kept_shows_only_once_the_index_names_who_said_it() {
        for (now, stands) in [
            (is("a"), true),
            (is("b"), false),
            (Who::Nobody, false),
            (Who::CantSay, true),
        ] {
            let mut whose = Whose::kept(by("a"));
            assert!(!whose.is_checked());
            assert_eq!(whose.still_stands(&now), stands);
            assert_eq!(whose.is_checked(), stands);
        }
        assert!(Whose::kept(None).is_checked());
    }

    #[test]
    fn an_answer_that_was_faster_than_the_news_stays_until_there_is_some() {
        let faster = || Whose::heard(by("b"), is("a"));
        assert!(faster().still_stands(&is("a")));
        assert!(faster().still_stands(&is("b")));
        assert!(!faster().still_stands(&is("c")));
        assert!(!faster().still_stands(&Who::Nobody));
    }

    #[test]
    fn an_answer_that_was_slower_than_the_news_goes() {
        assert!(!Whose::heard(by("a"), is("a")).still_stands(&is("b")));
    }

    #[test]
    fn once_the_news_agreed_going_back_counts_as_another() {
        let mut whose = Whose::heard(by("b"), is("a"));
        assert!(whose.still_stands(&is("b")));
        assert!(!whose.still_stands(&is("a")));
    }

    #[test]
    fn what_a_thread_tries_goes_once_it_stops() {
        let mut whose = Whose::heard(by("tried"), Who::CantSay);
        assert!(whose.still_stands(&Who::CantSay));
        assert!(!whose.still_stands(&is("kept")));
    }
}
