use meh_link::api::provider_keys::{Family, KeysModel, ListedModel};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const KINDS_SHOWN_FIRST: usize = 8;
const SHORTEST: usize = 2;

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
            .sort_by_key(|its| Reverse(its.is.came_ms.unwrap_or_default()));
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
    fn only_so_many_kinds_are_shown_at_once() {
        let kinds = ('a'..='j').zip(1..);
        let all = of(kinds.map(|(kind, at)| model(&format!("Claude 5 {kind}"), at)));
        let older = all[0].models.iter().filter(|its| its.is_older);
        assert_eq!(older.count(), 10 - KINDS_SHOWN_FIRST);
    }
}
