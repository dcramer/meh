use crate::shared::repositories::LastRead;
use meh_daemon_common::packs::listed::{Listed, Version};
use meh_link::api::github::GitHub;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const AS_IT_WAS: &str = "as it was";
pub(super) const WITH_ITS_ACCOUNT: &str = "with its account";
pub(super) const CHANGED_SINCE: &str = "it changed just now. Look at it again";
pub(super) const CAN_CHANGE: &str =
    "its files can change at any time, so nobody can say yes to them";
pub(super) const NOT_LISTED: &str = "its source doesn't have that skill any more";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Source {
    pub mark: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub leads_to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<AtGitHub>,
    pub is_trusted: bool,
    pub takes_all: bool,
    pub listed: Option<Listed>,
    pub entries: BTreeMap<String, Entry>,
    pub waits_since_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct AtGitHub {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub is_private: bool,
    pub looked_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Entry {
    pub in_use: Option<InUse>,
    pub coming: Option<Coming>,
    pub failed: Option<Failed>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Failed {
    pub why: String,
    pub sum: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct InUse {
    pub is: Version,
    pub mark: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Coming {
    pub is: Version,
    pub by: By,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum By {
    Person,
    Trust,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Waits {
    IsNew,
    HasChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wanted<'a> {
    pub id: &'a str,
    pub is: &'a Version,
}

pub(super) fn mark(id: u64, is_private: bool, github: &GitHub) -> Option<String> {
    let who = github.who.as_deref().filter(|_| github.is_signed_in());
    match is_private {
        true => Some(format!("{id}/{}", who?)),
        false => Some(id.to_string()),
    }
}

impl AtGitHub {
    pub fn last_read(&self) -> LastRead {
        LastRead {
            id: self.id,
            name: self.name.clone(),
            commit: self.commit.clone(),
            needed_sign_in: self.is_private,
        }
    }

    pub fn mark(&self, github: &GitHub) -> Option<String> {
        mark(self.id, self.is_private, github)
    }
}

impl Entry {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Source {
    pub fn is_empty(&self) -> bool {
        let lists_nothing = |its: &Listed| its.skills.is_empty() && !its.has_more;
        let is_plain = !self.is_trusted && !self.takes_all;
        is_plain && self.entries.is_empty() && self.listed.as_ref().is_none_or(lists_nothing)
    }

    pub fn lacks_its_account(&self, github: &GitHub) -> bool {
        self.at.as_ref().is_some_and(|at| {
            let was_read_with_it = self.listed.is_some() || !at.is_private;
            !was_read_with_it || at.mark(github).as_ref() != Some(&self.mark)
        })
    }

    pub fn is_on(&self, id: &str) -> bool {
        self.given(id).is_some()
    }

    pub fn given(&self, id: &str) -> Option<&Version> {
        let in_use = self.entries.get(id)?.in_use.as_ref()?;
        (in_use.mark == self.mark).then_some(&in_use.is)
    }

    pub fn all_given(&self) -> impl Iterator<Item = (&str, &Version)> {
        let ids = self.entries.keys();
        ids.filter_map(|id| Some((id.as_str(), self.given(id)?)))
    }

    pub fn now(&self, id: &str) -> Option<&Version> {
        self.listed.as_ref()?.skills.get(id)
    }

    pub fn called<'a>(&'a self, id: &'a str) -> &'a str {
        let in_use = self.entries.get(id).and_then(|its| its.in_use.as_ref());
        let known = self.now(id).or(in_use.map(|in_use| &in_use.is));
        known.map_or(id, |known| &known.name)
    }

    pub fn has_had(&self, id: &str, is: &Version) -> bool {
        let in_use = self.entries.get(id).and_then(|its| its.in_use.as_ref());
        in_use.is_some_and(|in_use| in_use.is == *is)
    }

    pub fn is_gone(&self, id: &str) -> bool {
        let listed = self.listed.as_ref();
        self.is_on(id) && listed.is_some_and(|listed| listed.gone.contains(id))
    }

    pub fn cant_be_used(&self, id: &str) -> bool {
        self.now(id).is_some_and(Version::can_change)
    }

    pub fn waits(&self, id: &str) -> Option<Waits> {
        let now = self.now(id).filter(|now| !now.can_change())?;
        let Some(entry) = self.entries.get(id) else {
            return self.takes_all.then_some(Waits::IsNew);
        };
        if entry.coming.is_some() {
            return None;
        }
        match &entry.in_use {
            Some(in_use) if in_use.mark != self.mark => None,
            Some(in_use) => (in_use.is.sum != now.sum).then_some(Waits::HasChanged),
            None => Some(Waits::HasChanged),
        }
    }

    fn waiting(&self) -> BTreeSet<(&str, &str)> {
        let listed = self.listed.iter().flat_map(|its| &its.skills);
        let listed = listed.filter(|(id, _)| self.waits(id).is_some());
        let failed = self.entries.iter();
        let failed = failed.filter_map(|(id, its)| Some((id.as_str(), &*its.failed.as_ref()?.why)));
        let listed = listed.map(|(id, its)| (id.as_str(), its.sum.as_str()));
        listed.chain(failed).collect()
    }

    pub fn notes_what_waits(&mut self, before: &Self, now_ms: u64) {
        if !self.waiting().is_subset(&before.waiting()) {
            self.waits_since_ms = now_ms;
        }
    }

    pub fn wanted(&self) -> impl Iterator<Item = Wanted<'_>> {
        self.entries.iter().filter_map(|(id, entry)| {
            let coming = entry.coming.as_ref().map(|coming| &coming.is);
            let in_use = entry.in_use.as_ref();
            let in_use = in_use.filter(|its| entry.failed.is_none() || its.mark == self.mark);
            let is = coming.or(in_use.map(|in_use| &in_use.is))?;
            Some(Wanted { id, is })
        })
    }

    pub fn is_now_from(&mut self, mark: String) {
        if self.mark == mark {
            return;
        }
        for entry in self.entries.values_mut() {
            if entry.in_use.is_some() {
                entry.failed = None;
            }
        }
        self.mark = mark;
        self.listed = None;
        self.leaves_what_trust_wanted();
    }

    pub fn was_from(&mut self, mark: &str) {
        let in_use = self.entries.values_mut();
        let in_use = in_use.filter_map(|entry| entry.in_use.as_mut());
        for in_use in in_use.filter(|its| its.mark == AS_IT_WAS) {
            mark.clone_into(&mut in_use.mark);
        }
    }

    pub fn leads_to(&mut self, leads_to: String) {
        if !self.leads_to.is_empty() && self.leads_to != leads_to {
            self.is_trusted = false;
            self.leaves_what_trust_wanted();
        }
        self.leads_to = leads_to;
    }

    fn leaves_what_trust_wanted(&mut self) {
        for entry in self.entries.values_mut() {
            entry.coming.take_if(|coming| coming.by == By::Trust);
        }
        self.entries.retain(|_, entry| !entry.is_empty());
    }

    pub fn not_in(&self, listed: &Listed) -> BTreeSet<String> {
        let ids = self.entries.keys().filter(|_| !listed.has_more);
        let missing = ids.filter(|id| !listed.skills.contains_key(*id));
        missing.cloned().collect()
    }

    pub fn lists(&mut self, mut listed: Listed) {
        let before = self.listed.take().unwrap_or_default().gone;
        let still = before
            .into_iter()
            .filter(|id| self.entries.contains_key(id) && !listed.skills.contains_key(id));
        let still: Vec<_> = still.collect();
        listed.gone.extend(still);
        self.listed = Some(listed);
        self.settles();
    }

    pub fn settles(&mut self) {
        let Self {
            listed: Some(listed),
            entries,
            mark,
            ..
        } = self
        else {
            return;
        };
        for (id, entry) in entries {
            let now = listed.skills.get(id);
            entry
                .coming
                .take_if(|coming| coming.by == By::Trust && Some(&coming.is) != now);
            let is_on = entry.in_use.as_ref().is_some_and(|its| its.mark == *mark);
            if let Some(now) = now.filter(|_| is_on) {
                entry.failed.take_if(|failed| failed.sum != now.sum);
            }
        }
        self.entries.retain(|_, entry| !entry.is_empty());
        if !self.is_trusted {
            return;
        }
        let listed = self.listed.iter().flat_map(|its| &its.skills);
        let comes = listed.filter(|(id, _)| self.goes_live_itself(id));
        let comes: Vec<_> = comes.map(|(id, is)| (id.clone(), is.clone())).collect();
        for (id, is) in comes {
            let by = By::Trust;
            let entry = self.entries.entry(id).or_default();
            entry.coming = Some(Coming { is, by });
            entry.failed = None;
        }
    }

    fn goes_live_itself(&self, id: &str) -> bool {
        match self.waits(id) {
            Some(Waits::IsNew) => true,
            Some(Waits::HasChanged) => self.is_on(id) && !self.has_failed(id),
            None => false,
        }
    }

    fn has_failed(&self, id: &str) -> bool {
        let failed = self.entries.get(id).and_then(|its| its.failed.as_ref());
        failed.is_some_and(|failed| self.now(id).is_some_and(|now| now.sum == failed.sum))
    }

    pub fn is_trusted(&mut self, is_trusted: bool) {
        self.is_trusted = is_trusted;
        if !is_trusted {
            self.leaves_what_trust_wanted();
        }
        self.settles();
    }

    pub fn takes_all(&mut self, takes_all: bool) {
        self.takes_all = takes_all;
        if !takes_all {
            self.leaves_new_ones();
        }
        self.settles();
    }

    fn leaves_new_ones(&mut self) {
        self.entries.retain(|_, entry| {
            let is_trusts = |coming: &Coming| coming.by == By::Trust;
            entry.in_use.is_some() || !entry.coming.as_ref().is_some_and(is_trusts)
        });
    }

    pub fn yes(&mut self, id: &str, sum: &str) -> Result<(), &'static str> {
        let now = self.now(id).ok_or(NOT_LISTED)?;
        if now.can_change() {
            return Err(CAN_CHANGE);
        }
        if now.sum != sum {
            return Err(CHANGED_SINCE);
        }
        if self.given(id).is_some_and(|given| given.sum == sum) {
            if let Some(entry) = self.entries.get_mut(id) {
                (entry.coming, entry.failed) = (None, None);
            }
            return Ok(());
        }
        let coming = Coming {
            is: now.clone(),
            by: By::Person,
        };
        let entry = self.entries.entry(id.to_owned()).or_default();
        entry.coming = Some(coming);
        entry.failed = None;
        Ok(())
    }

    pub fn off(&mut self, id: &str) {
        if self.takes_all {
            self.takes_all = false;
            self.leaves_new_ones();
        }
        self.entries.remove(id);
    }

    pub fn comes_by_trust(&self, id: &str) -> bool {
        let coming = self.entries.get(id).and_then(|its| its.coming.as_ref());
        coming.is_some_and(|coming| coming.by == By::Trust)
    }

    pub fn has_come(&mut self, id: &str, is: &Version, mark: &str) -> bool {
        if self.mark != mark {
            return false;
        }
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        let coming = entry.coming.as_ref().map(|coming| &coming.is);
        if coming.or(entry.in_use.as_ref().map(|in_use| &in_use.is)) != Some(is) {
            return false;
        }
        self.puts_in_use(id, is);
        self.settles();
        true
    }

    pub fn puts_in_use(&mut self, id: &str, is: &Version) {
        let entry = Entry {
            in_use: Some(InUse {
                is: is.clone(),
                mark: self.mark.clone(),
            }),
            ..Entry::default()
        };
        self.entries.insert(id.to_owned(), entry);
        self.entries.retain(|other, entry| {
            let in_use = entry.in_use.as_ref();
            other == id || in_use.is_none_or(|in_use| in_use.is.name != is.name)
        });
    }

    pub fn uses_name_for_another(&self, id: &str, name: &str) -> bool {
        let mut others = self.entries.iter().filter(|(other, _)| *other != id);
        others.any(|(_, entry)| {
            let in_use = entry.in_use.as_ref().map(|its| &its.is);
            let coming = entry.coming.as_ref().map(|its| &its.is);
            in_use.into_iter().chain(coming).any(|its| its.name == name)
        })
    }

    pub fn cant_come(&mut self, id: &str, is: &Version, mark: &str, why: String) -> bool {
        let is_wanted = self.mark == mark && self.wanted().any(|its| its.id == id && its.is == is);
        if let Some(entry) = self.entries.get_mut(id).filter(|_| is_wanted) {
            if entry.coming.take().is_none() {
                let lost = entry.in_use.as_mut().filter(|its| its.mark == mark);
                lost.into_iter().for_each(|its| its.mark.clear());
            }
            let sum = is.sum.clone();
            entry.failed = Some(Failed { why, sum });
        }
        self.settles();
        is_wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(sum: &str) -> Version {
        Version {
            name: "ship".into(),
            sum: sum.into(),
            ..Version::default()
        }
    }

    fn listed(all: &[(&str, &str)]) -> Listed {
        let skills = all.iter().map(|(id, sum)| {
            let name = (*id).to_owned();
            let its = Version {
                name: name.clone(),
                ..version(sum)
            };
            (name, its)
        });
        Listed {
            skills: skills.collect(),
            ..Listed::default()
        }
    }

    fn source() -> Source {
        let mut source = Source::default();
        source.is_now_from("mine".into());
        source.lists(listed(&[("ship", "1"), ("tidy", "1")]));
        source.yes("ship", "1").unwrap();
        comes(&mut source);
        source
    }

    fn comes(source: &mut Source) {
        let mark = source.mark.clone();
        let lacks = |its: &Wanted| source.given(its.id) != Some(its.is);
        let wanted: Vec<_> = source
            .wanted()
            .filter(lacks)
            .map(|its| (its.id.to_owned(), its.is.clone()))
            .collect();
        for (id, is) in wanted {
            assert!(source.has_come(&id, &is, &mark));
        }
    }

    fn on(source: &Source) -> Vec<(&str, &str)> {
        source.all_given().map(|(id, is)| (id, &*is.sum)).collect()
    }

    #[test]
    fn a_new_version_waits_and_the_old_one_stays_on_until_its_files_are_here() {
        let mut source = source();
        source.lists(listed(&[("ship", "2"), ("tidy", "1")]));
        assert_eq!(source.waits("ship"), Some(Waits::HasChanged));
        assert_eq!(on(&source), [("ship", "1")]);
        assert_eq!(source.yes("ship", "1"), Err(CHANGED_SINCE));
        source.yes("ship", "2").unwrap();
        assert_eq!(
            (on(&source), source.waits("ship")),
            (vec![("ship", "1")], None)
        );
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "2")]);
    }

    #[test]
    fn trust_and_all_decide_what_goes_live_by_itself() {
        for (is_trusted, takes_all, after, waiting) in [
            (false, false, vec![("ship", "1")], vec!["ship"]),
            (true, false, vec![("ship", "2")], vec![]),
            (
                false,
                true,
                vec![("ship", "1")],
                vec!["new", "ship", "tidy"],
            ),
            (
                true,
                true,
                vec![("new", "1"), ("ship", "2"), ("tidy", "1")],
                vec![],
            ),
        ] {
            let mut source = source();
            source.is_trusted(is_trusted);
            source.takes_all(takes_all);
            source.lists(listed(&[("new", "1"), ("ship", "2"), ("tidy", "1")]));
            comes(&mut source);
            assert_eq!(on(&source), after, "{is_trusted} {takes_all}");
            let ids = ["new", "ship", "tidy"].into_iter();
            let waits: Vec<_> = ids.filter(|id| source.waits(id).is_some()).collect();
            assert_eq!(waits, waiting, "{is_trusted} {takes_all}");
        }
    }

    #[test]
    fn turning_trust_on_takes_what_waits_and_off_stops_only_whats_coming() {
        let mut source = source();
        source.lists(listed(&[("ship", "2")]));
        source.is_trusted(true);
        assert!(source.entries["ship"].coming.is_some());
        source.is_trusted(false);
        assert_eq!(source.entries["ship"].coming, None);
        assert_eq!(on(&source), [("ship", "1")]);
        assert_eq!(source.waits("ship"), Some(Waits::HasChanged));
    }

    #[test]
    fn what_trust_wanted_ends_if_its_author_takes_it_back() {
        let mut source = source();
        source.is_trusted(true);
        source.lists(listed(&[("ship", "2")]));
        let second = version("2");
        source.lists(listed(&[("ship", "1")]));
        assert!(!source.has_come("ship", &second, "mine"));
        assert_eq!(on(&source), [("ship", "1")]);
    }

    #[test]
    fn turning_one_off_ends_all_and_keeps_the_others() {
        let mut source = source();
        source.is_trusted(true);
        source.takes_all(true);
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "1"), ("tidy", "1")]);
        source.off("tidy");
        source.settles();
        assert!(!source.takes_all);
        assert_eq!(on(&source), [("ship", "1")]);
        assert_eq!(source.entries.len(), 1);
    }

    #[test]
    fn another_sign_in_lets_approvals_sleep_until_it_gives_the_same_files() {
        let mut source = source();
        source.is_trusted(true);
        source.is_now_from("anybodys".into());
        assert_eq!(on(&source), []);
        source.lists(listed(&[("ship", "2")]));
        assert_eq!(source.waits("ship"), None, "trust never updates one asleep");
        assert!(!source.has_come("ship", &version("1"), "mine"));
        assert!(source.has_come("ship", &version("1"), "anybodys"));
        assert_eq!(on(&source), [("ship", "1")]);

        source.is_now_from("mine".into());
        assert!(source.cant_come("ship", &version("1"), "mine", "it's gone".into()));
        assert_eq!(on(&source), []);
        assert_eq!(
            source.entries["ship"].failed.as_ref().unwrap().why,
            "it's gone"
        );
    }

    #[test]
    fn one_thats_gone_stays_on_and_a_short_list_says_nothing() {
        let mut source = source();
        source.lists(Listed {
            has_more: true,
            ..Listed::default()
        });
        assert!(source.is_on("ship") && !source.is_gone("ship"));
        source.lists(Listed {
            gone: ["ship".to_owned()].into(),
            ..Listed::default()
        });
        assert!(source.is_on("ship") && source.is_gone("ship"));
        source.off("ship");
        assert!(source.entries.is_empty());
    }

    #[test]
    fn one_whose_copy_was_lost_waits_for_a_review_again() {
        let mut source = source();
        let entry = source.entries.get_mut("ship").unwrap();
        *entry = Entry {
            failed: Some(Failed::default()),
            ..Entry::default()
        };
        source.is_trusted(true);
        assert_eq!(source.waits("ship"), Some(Waits::HasChanged));
        assert_eq!(
            source.entries["ship"].coming, None,
            "trust can't bring it back"
        );
        source.yes("ship", "1").unwrap();
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "1")]);
    }

    #[test]
    fn nobody_can_say_yes_to_files_that_can_change_at_any_time() {
        let mut source = source();
        source.lists(listed(&[("live", ""), ("ship", "")]));
        assert_eq!(source.yes("live", ""), Err(CAN_CHANGE));
        source.is_trusted(true);
        source.takes_all(true);
        assert_eq!((source.waits("live"), source.waits("ship")), (None, None));
        assert_eq!(
            on(&source),
            [("ship", "1")],
            "what was approved is still the same"
        );
    }

    #[test]
    fn all_turns_on_what_was_seen_and_only_what_came_since_waits() {
        let mut source = source();
        source.lists(listed(&[("new", "1"), ("ship", "1"), ("tidy", "1")]));
        source.takes_all(true);
        source.yes("tidy", "1").unwrap();
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "1"), ("tidy", "1")]);
        assert_eq!(source.waits("new"), Some(Waits::IsNew));
        source.takes_all(false);
        assert_eq!(on(&source), [("ship", "1"), ("tidy", "1")]);
        assert_eq!(source.waits("new"), None);
    }

    #[test]
    fn a_copy_that_cant_be_had_again_turns_its_skill_off_and_isnt_tried_forever() {
        let mut source = source();
        source.is_trusted(true);
        assert!(source.cant_come("ship", &version("1"), "mine", "it's gone".into()));
        assert_eq!((on(&source), source.wanted().count()), (vec![], 0));
        source.lists(listed(&[("ship", "2")]));
        assert_eq!(source.wanted().count(), 0, "trust doesn't bring it back");
        source.yes("ship", "2").unwrap();
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "2")]);
    }

    #[test]
    fn a_new_version_that_cant_be_had_leaves_the_old_one_on() {
        let mut source = source();
        source.lists(listed(&[("ship", "2")]));
        source.yes("ship", "2").unwrap();
        assert!(source.cant_come("ship", &version("2"), "mine", "it's gone".into()));
        assert_eq!(on(&source), [("ship", "1")]);
        let wanted: Vec<_> = source.wanted().map(|its| &*its.is.sum).collect();
        assert_eq!(wanted, ["1"], "that copy may still be lost");

        source.is_trusted(true);
        assert_eq!(source.entries["ship"].coming, None, "it was just tried");
        source.lists(listed(&[("ship", "3")]));
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "3")]);
        assert_eq!(source.entries["ship"].failed, None);
    }

    #[test]
    fn what_failed_is_only_said_while_its_the_newest() {
        let failed = |source: &Source| source.entries["ship"].failed.is_some();
        let fails = |source: &mut Source| {
            assert!(source.cant_come("ship", &version("2"), "mine", "it's gone".into()));
        };
        for (then, waits) in [("3", Some(Waits::HasChanged)), ("1", None)] {
            let mut before = source();
            before.lists(listed(&[("ship", "2")]));
            before.yes("ship", "2").unwrap();
            let mut after = before.clone();

            fails(&mut before);
            assert!(failed(&before));
            before.lists(listed(&[("ship", then)]));
            assert_eq!((failed(&before), before.waits("ship")), (false, waits));

            after.lists(listed(&[("ship", then)]));
            fails(&mut after);
            assert_eq!((failed(&after), after.waits("ship")), (false, waits));
        }
    }

    #[test]
    fn what_was_on_before_this_was_kept_stays_on_where_its_source_is_now() {
        let mut source = source();
        source.mark.clear();
        source
            .entries
            .get_mut("ship")
            .unwrap()
            .in_use
            .as_mut()
            .unwrap()
            .mark = AS_IT_WAS.into();
        let mut signed_out = source.clone();
        source.was_from("mine");
        source.is_now_from("mine".into());
        assert_eq!(on(&source), [("ship", "1")]);

        signed_out.was_from(WITH_ITS_ACCOUNT);
        signed_out.was_from("anybodys");
        signed_out.is_now_from("anybodys".into());
        assert_eq!(on(&signed_out), [], "somebody else may have signed in");
        assert_eq!(signed_out.wanted().count(), 1, "until it gives the same");
    }

    #[test]
    fn what_another_account_cant_get_is_still_there_for_the_one_that_had_it() {
        let mut source = source();
        source.is_now_from("danas".into());
        assert!(source.cant_come("ship", &version("1"), "danas", "it's private".into()));
        assert_eq!(source.wanted().count(), 0);
        source.is_now_from("mine".into());
        assert_eq!(on(&source), [("ship", "1")]);
    }

    #[test]
    fn a_version_that_came_out_while_another_was_on_its_way_follows_by_trust() {
        let mut source = source();
        source.lists(listed(&[("ship", "2")]));
        source.yes("ship", "2").unwrap();
        source.is_trusted(true);
        source.lists(listed(&[("ship", "3")]));
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "2")]);
        comes(&mut source);
        assert_eq!(on(&source), [("ship", "3")]);
    }

    #[test]
    fn trust_ends_where_it_leads_somewhere_else_and_not_with_another_account() {
        let mut source = source();
        source.leads_to("acme".into());
        source.is_trusted(true);
        source.is_now_from("anybodys".into());
        source.leads_to("acme".into());
        assert!(source.is_trusted);
        source.leads_to("dana".into());
        assert!(!source.is_trusted);
    }
}
