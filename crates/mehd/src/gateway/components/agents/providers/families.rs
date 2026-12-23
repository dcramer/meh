use meh_link::api::provider_keys::{Family, KeysModel, ListedModel};
use meh_proto::extension::version_in;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const KINDS_SHOWN_FIRST: usize = 8;
const SHORTEST: usize = 2;

fn how_new(model: &ListedModel) -> (Option<u64>, Vec<u32>) {
    match model.came_ms {
        Some(came_ms) => (Some(came_ms), vec![]),
        None => (None, version_in(&model.name)),
    }
}

pub(super) fn of(models: impl Iterator<Item = KeysModel>) -> Vec<Family> {
    let mut all: BTreeMap<String, Family> = BTreeMap::new();
    for model in models {
        let name = family_of(&model.is);
        let its = all.entry(name.to_lowercase()).or_default();
        if its.name.is_empty() {
            its.name = name;
        }
        its.models.push(model);
    }
    let mut all: Vec<_> = all.into_values().collect();
    for family in &mut all {
        family
            .models
            .sort_by_cached_key(|its| Reverse(how_new(&its.is)));
        let mut kinds = BTreeSet::new();
        for model in &mut family.models {
            let is_newest = kinds.insert(kind_of(&model.is.name));
            model.is_older = !is_newest || kinds.len() > KINDS_SHOWN_FIRST;
        }
    }
    all
}

fn kind_of(name: &str) -> String {
    let is_version = |c: char| c.is_ascii_digit() || c == '.';
    let words = name.split(|c: char| !c.is_alphanumeric() && c != '.');
    let words = words.filter(|word| !word.chars().all(is_version));
    words.collect::<Vec<_>>().join(" ").to_lowercase()
}

fn family_of(model: &ListedModel) -> String {
    let letters = model.name.chars().take_while(|c| c.is_alphabetic());
    let word: String = letters.collect();
    if word.chars().count() >= SHORTEST {
        return word;
    }
    let maker = model.made_by.as_ref().or(model.maker.as_ref());
    maker.cloned().unwrap_or_else(|| model.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, came_ms: u64) -> KeysModel {
        KeysModel {
            is: ListedModel {
                id: name.to_owned(),
                name: name.to_owned(),
                made_by: Some("Acme".to_owned()),
                came_ms: Some(came_ms),
                ..ListedModel::default()
            },
            agents: [].into(),
            is_older: false,
        }
    }

    #[test]
    fn a_family_shows_the_newest_of_each_kind_and_folds_the_rest() {
        let gpt = ["GPT-5.4", "GPT-5.4 Mini", "GPT-5.5", "GPT-5.5 Pro"];
        let gpt = (1..).zip(gpt).map(|(at, name)| model(name, at));
        let others = [
            model("Claude Opus 5.6", 9),
            model("o3", 1),
            model("Qwen3.5", 2),
        ];
        let all = of(gpt.chain(others));
        let names: Vec<_> = all.iter().map(|its| &*its.name).collect();
        assert_eq!(names, ["Acme", "Claude", "GPT", "Qwen"]);
        let gpt = &all[2].models;
        let said = gpt.iter().map(|its| (&*its.is.name, its.is_older));
        let said: Vec<_> = said.collect();
        let expected = [
            ("GPT-5.5 Pro", false),
            ("GPT-5.5", false),
            ("GPT-5.4 Mini", false),
            ("GPT-5.4", true),
        ];
        assert_eq!(said, expected);
    }

    #[test]
    fn the_newest_is_known_by_its_version_if_nobody_says_when_it_came() {
        let names = ["Claude Opus 5", "Claude Opus 5.6", "Claude Opus 4.8"];
        let models = names.map(|name| {
            let mut its = model(name, 0);
            its.is.came_ms = None;
            its
        });
        let all = of(models.into_iter());
        let said = all[0].models.iter();
        let said: Vec<_> = said.map(|its| (&*its.is.name, its.is_older)).collect();
        assert_eq!(
            said,
            [(names[1], false), (names[0], true), (names[2], true)]
        );
    }

    #[test]
    fn of_two_that_came_at_once_the_one_named_first_is_the_newest() {
        let names = ["GPT-4o", "GPT-4o (2024-05-13)"];
        let all = of(names.map(|name| model(name, 7)).into_iter());
        let said = all[0].models.iter();
        let said: Vec<_> = said.map(|its| (&*its.is.name, its.is_older)).collect();
        assert_eq!(said, [(names[0], false), (names[1], true)]);
    }

    #[test]
    fn only_so_many_kinds_are_shown_at_once() {
        let kinds = ('a'..='j').zip(1..);
        let all = of(kinds.map(|(kind, at)| model(&format!("Claude 5 {kind}"), at)));
        let older = all[0].models.iter().filter(|its| its.is_older);
        assert_eq!(older.count(), 10 - KINDS_SHOWN_FIRST);
    }
}
