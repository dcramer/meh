use super::model::{Source, Waits};
use meh_daemon_common::packs::{frontmatter::shortened, listed::Version};
use meh_link::{
    api::skill_sources::{Review, SkillIsNow, SkillSource, SourceSkill, ToReview},
    shared::SkillOrigin,
    text_sanitize,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type WantedSince = BTreeMap<String, u64>;

impl Source {
    fn review(&self, id: &str, wanted: &WantedSince) -> Option<Review> {
        let entry = self.entries.get(id);
        if let Some(failed) = entry.and_then(|entry| entry.failed.as_ref()) {
            let because = failed.why.clone();
            return Some(Review::Again { because });
        }
        if let Some(waits) = self.waits(id) {
            return Some(match waits {
                Waits::IsNew => Review::IsNew,
                Waits::HasChanged => Review::HasChanged,
            });
        }
        let since_ms = *wanted.get(id).filter(|_| entry.is_none())?;
        Some(Review::Wanted { since_ms })
    }

    pub fn is_now(&self, id: &str) -> SkillIsNow {
        let entry = self.entries.get(id);
        let is_coming = entry.is_some_and(|its| {
            its.coming.is_some() || (its.in_use.is_some() && its.failed.is_none())
        });
        match () {
            () if self.is_on(id) => SkillIsNow::On,
            () if is_coming => SkillIsNow::Coming,
            () if self.cant_be_used(id) => SkillIsNow::CantBeUsed,
            () => SkillIsNow::Off,
        }
    }

    fn skill(&self, id: &str, wanted: &WantedSince, held_up: Option<&String>) -> SourceSkill {
        let entry = self.entries.get(id);
        let now = self.listed.as_ref().and_then(|its| its.skills.get(id));
        let had = entry.and_then(|its| Some(&its.in_use.as_ref()?.is));
        let coming = entry.and_then(|its| Some(&its.coming.as_ref()?.is));
        let shown = self.given(id).or(now).or(coming).or(had);
        let shown = shown.cloned().unwrap_or_else(|| Version {
            name: id.to_owned(),
            ..Version::default()
        });
        let is = self.is_now(id);
        SourceSkill {
            id: id.to_owned(),
            name: shown.name,
            about: shortened(&text_sanitize::on_one_line(&shown.about)),
            is,
            sum: now.map(|its| its.sum.clone()).filter(|sum| !sum.is_empty()),
            review: self.review(id, wanted),
            is_gone: self.is_gone(id),
            is_updating: coming.is_some() && self.is_on(id),
            held_up_by: held_up
                .filter(|_| coming.is_some() || is == SkillIsNow::Coming)
                .cloned(),
            was_on: had.is_some(),
        }
    }

    pub fn shown(
        &self,
        from: SkillOrigin,
        name: String,
        wanted: &WantedSince,
        held_up: Option<&String>,
    ) -> SkillSource {
        let listed = self.listed.iter().flat_map(|its| its.skills.keys());
        let ids: BTreeSet<_> = listed.chain(self.entries.keys()).collect();
        let skills = ids.into_iter().map(|id| self.skill(id, wanted, held_up));
        let mut skills: Vec<_> = skills.collect();
        skills.sort_by(|a, b| (&a.review, &a.name).cmp(&(&b.review, &b.name)));
        skills.sort_by_key(|skill| skill.review.is_none());
        SkillSource {
            review: to_review(&skills),
            from,
            name,
            is_trusted: self.is_trusted,
            takes_all: self.takes_all,
            waits_since_ms: self.waits_since_ms,
            has_more: self.listed.as_ref().is_some_and(|its| its.has_more),
            lacks_its_account: false,
            skills,
        }
    }
}

fn to_review(skills: &[SourceSkill]) -> Option<ToReview> {
    let first = skills.first()?;
    let is = first.review.clone()?;
    let kind = std::mem::discriminant(&is);
    let alike = skills.iter().filter_map(|skill| skill.review.as_ref());
    let alike = alike.filter(|other| std::mem::discriminant(*other) == kind);
    Some(ToReview {
        count: alike.count() as u64,
        first: first.id.clone(),
        is,
    })
}

pub(super) fn in_order(mut all: Vec<SkillSource>) -> Vec<SkillSource> {
    all.sort_by_cached_key(|its| (its.review.is_none(), its.name.to_lowercase()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::packs::listed::Listed;

    fn version(name: &str, sum: &str) -> (String, Version) {
        let its = Version {
            name: name.into(),
            sum: sum.into(),
            ..Version::default()
        };
        (name.to_owned(), its)
    }

    fn listed(all: &[(&str, &str)]) -> Listed {
        Listed {
            skills: all.iter().map(|(name, sum)| version(name, sum)).collect(),
            ..Listed::default()
        }
    }

    fn from() -> SkillOrigin {
        SkillOrigin::Repository("acme/skills".into())
    }

    fn shown(source: &Source, wanted: &[&str]) -> SkillSource {
        let wanted = wanted.iter().map(|id| ((*id).to_owned(), 5)).collect();
        source.shown(
            from(),
            "acme/skills".into(),
            &wanted,
            Some(&"it's off".into()),
        )
    }

    fn is(shown: &SkillSource, id: &str) -> (SkillIsNow, Option<Review>) {
        let its = shown.skill(id).unwrap();
        (its.is, its.review.clone())
    }

    #[test]
    fn a_click_shows_that_its_coming_and_a_new_version_that_it_needs_a_review() {
        let mut source = Source::default();
        source.is_now_from("mine".into());
        source.lists(listed(&[("ship", "1"), ("tidy", "1")]));
        assert_eq!(shown(&source, &[]).review, None);
        source.yes("ship", "1").unwrap();
        let its = shown(&source, &[]);
        assert_eq!(is(&its, "ship"), (SkillIsNow::Coming, None));
        let held_up = |its: &SkillSource, id| its.skill(id).unwrap().held_up_by.clone();
        assert_eq!(held_up(&its, "ship").as_deref(), Some("it's off"));
        assert_eq!(held_up(&its, "tidy"), None, "nothing of it is coming");
        let (_, first) = version("ship", "1");
        assert!(source.has_come("ship", &first, "mine"));
        source.lists(listed(&[("ship", "2"), ("tidy", "1")]));
        let its = shown(&source, &["tidy"]);
        assert_eq!(is(&its, "ship"), (SkillIsNow::On, Some(Review::HasChanged)));
        assert_eq!(its.how_many_on(), 1);
        let review = its.review.unwrap();
        assert_eq!(review.first, "tidy", "an agent waits for that one");
        assert_eq!(review.is, Review::Wanted { since_ms: 5 });
    }

    #[test]
    fn one_that_failed_comes_first_and_says_why() {
        let mut source = Source::default();
        source.is_now_from("mine".into());
        source.lists(listed(&[("ship", "1"), ("tidy", "1")]));
        source.takes_all(true);
        source.yes("tidy", "1").unwrap();
        let (_, tidy) = version("tidy", "1");
        assert!(source.cant_come("tidy", &tidy, "mine", "it's gone".into()));
        let its = shown(&source, &[]);
        let review = its.review.clone().unwrap();
        let because = "it's gone".to_owned();
        assert_eq!((review.is, review.count), (Review::Again { because }, 1));
        assert_eq!(is(&its, "ship"), (SkillIsNow::Off, Some(Review::IsNew)));
    }

    #[test]
    fn sources_that_need_you_come_first() {
        let named = |name: &str, needs: bool| SkillSource {
            name: name.into(),
            review: needs.then(|| ToReview {
                is: Review::IsNew,
                first: "ship".into(),
                count: 1,
            }),
            ..shown(&Source::default(), &[])
        };
        let all = in_order(vec![named("b", false), named("Z", true), named("A", false)]);
        let names: Vec<_> = all.iter().map(|its| &*its.name).collect();
        assert_eq!(names, ["Z", "A", "b"]);
    }
}
