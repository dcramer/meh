use meh_link::api::provider_keys::{Family, KeysModel, ListedModel};
use std::{cmp::Reverse, collections::BTreeMap};

const SHOWN_FIRST: usize = 5;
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
        for older in family.models.iter_mut().skip(SHOWN_FIRST) {
            older.is_older = true;
        }
    }
    all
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
    fn a_family_shows_its_newest_first_and_folds_the_rest() {
        let gpt = (1..=7).map(|at| model(&format!("GPT-{at}"), at));
        let others = [
            model("Claude Opus 5.6", 9),
            model("o3", 1),
            model("Qwen3.5", 2),
        ];
        let all = of(gpt.chain(others));
        let names: Vec<_> = all.iter().map(|its| &*its.name).collect();
        assert_eq!(names, ["Acme", "Claude", "GPT", "Qwen"]);
        let gpt = &all[2].models;
        assert_eq!(gpt[0].is.name, "GPT-7");
        let older: Vec<_> = gpt.iter().filter(|its| its.is_older).collect();
        assert_eq!(older.len(), 2);
        assert_eq!(older[1].is.name, "GPT-1");
    }
}
