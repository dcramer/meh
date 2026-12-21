use super::Menu;
use meh_link::api::{SkillsThere, WantSkills, Whose};

#[derive(Default)]
pub struct Offers {
    naming: Option<(Whose, usize)>,
    as_of: u64,
    of: Option<Whose>,
    there: SkillsThere,
}

impl Offers {
    pub fn follow(&mut self, naming: Option<(Whose, usize)>, as_of: u64) -> Option<WantSkills> {
        if (&self.naming, self.as_of) == (&naming, as_of) {
            return None;
        }
        (self.naming, self.as_of) = (naming, as_of);
        let (of, _) = self.naming.clone()?;
        if self.of.as_ref() != Some(&of) {
            (self.of, self.there) = (Some(of.clone()), SkillsThere::default());
        }
        Some(WantSkills { of, wait: false })
    }

    pub fn keep_up(&mut self, as_of: u64) -> Option<WantSkills> {
        self.follow(self.naming.clone(), as_of)
    }

    pub fn hear(&mut self, asked: WantSkills, there: SkillsThere) -> Option<WantSkills> {
        if self.of.as_ref() != Some(&asked.of) {
            return None;
        }
        let is_more_coming = there.is_looking && !asked.wait;
        self.there = there;
        is_more_coming.then_some(WantSkills {
            wait: true,
            ..asked
        })
    }

    pub fn fail(&mut self, asked: &WantSkills) {
        if self.of.as_ref() == Some(&asked.of) {
            self.naming = None;
        }
    }

    pub fn menu(&self, of: &Whose, text: &str, cursor: usize) -> Option<Menu> {
        let is_its = self.of.as_ref() == Some(of);
        is_its
            .then(|| Menu::read(text, cursor, &self.there))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{id::ThreadId, skills::Skill};

    fn thread() -> Whose {
        let thread = ThreadId::made_at(1);
        Whose::Thread { thread }
    }

    fn there(name: &str, is_looking: bool) -> SkillsThere {
        let skill = Skill {
            name: name.to_owned(),
            about: String::new(),
            ..Skill::default()
        };
        SkillsThere {
            off: vec![],
            skills: vec![skill],
            is_all: !is_looking,
            is_looking,
        }
    }

    fn offered(offers: &Offers, of: &Whose) -> Option<String> {
        let menu = offers.menu(of, "/", 1)?;
        menu.choices.first().map(|choice| choice.written.clone())
    }

    #[test]
    fn each_name_you_begin_asks_once_and_waits_for_what_the_agent_says() {
        let (mut offers, one) = (Offers::default(), thread());
        let naming = || Some((one.clone(), 0));
        let asked = offers.follow(naming(), 0).unwrap();
        assert!(!asked.wait);
        assert_eq!(offers.follow(naming(), 0), None, "you're still typing it");
        let given = there("acme-skills:ship", true);
        let rest = offers.hear(asked, given).unwrap();
        assert_eq!(offered(&offers, &one).unwrap(), "/acme-skills:ship ");
        assert!(rest.wait);
        assert_eq!(offers.hear(rest, there("acme-skills:ship", false)), None);
        assert_eq!(offered(&offers, &one).unwrap(), "/acme-skills:ship ");

        assert_eq!(offers.follow(None, 0), None);
        assert!(offers.follow(naming(), 0).is_some());
        assert_eq!(
            offered(&offers, &one).unwrap(),
            "/acme-skills:ship ",
            "until it answers"
        );
    }

    #[test]
    fn its_asked_again_once_the_gateway_says_skills_changed() {
        let (mut offers, one) = (Offers::default(), thread());
        assert_eq!(offers.keep_up(1), None, "nobody names one");
        let asked = offers.follow(Some((one.clone(), 0)), 1).unwrap();
        offers.hear(asked, there("ship", false));
        assert_eq!(offers.keep_up(1), None);
        let again = offers.keep_up(2).unwrap();
        assert_eq!(
            offered(&offers, &one).unwrap(),
            "/ship ",
            "until it answers"
        );
        offers.hear(again, there("test", false));
        assert_eq!(offered(&offers, &one).unwrap(), "/test ");
        assert_eq!(offers.follow(Some((one, 0)), 2), None);
    }

    #[test]
    fn another_threads_skills_are_never_offered() {
        let (mut offers, one, two) = (Offers::default(), thread(), thread());
        let asked = offers.follow(Some((one.clone(), 0)), 0).unwrap();
        offers.follow(Some((two.clone(), 0)), 0).unwrap();
        assert_eq!(offers.hear(asked, there("ship", true)), None);
        assert_eq!(offered(&offers, &one), None);
        assert_eq!(offered(&offers, &two), None);
    }

    #[test]
    fn a_question_that_failed_is_asked_again_as_you_type_on() {
        let (mut offers, one) = (Offers::default(), thread());
        let naming = || Some((one.clone(), 0));
        let asked = offers.follow(naming(), 0).unwrap();
        offers.fail(&asked);
        let asked = offers.follow(naming(), 0).unwrap();
        let rest = offers.hear(asked, there("ship", true)).unwrap();
        offers.fail(&rest);
        assert!(offered(&offers, &one).is_some(), "what it said stays");
        assert!(offers.follow(naming(), 0).is_some());

        let old = WantSkills {
            of: thread(),
            wait: false,
        };
        offers.fail(&old);
        assert_eq!(offers.follow(naming(), 0), None, "it was about another");
    }

    #[test]
    fn an_agent_that_never_answers_isnt_asked_over_and_over() {
        let (mut offers, one) = (Offers::default(), thread());
        let asked = offers.follow(Some((one, 0)), 0).unwrap();
        let rest = offers.hear(asked, there("ship", true)).unwrap();
        assert_eq!(offers.hear(rest, there("ship", true)), None);
    }
}
