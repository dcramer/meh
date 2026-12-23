use meh_link::api::agents::EVERY_DEVICE_TAKES;
use meh_proto::profile::Model;

pub fn chosen(model: &str) -> Option<&str> {
    (!model.is_empty() && model != EVERY_DEVICE_TAKES).then_some(model)
}

pub fn mark_older_by_name(models: &mut [Model]) {
    let named: Vec<_> = models.iter().map(|model| read(&model.name)).collect();
    for (model, (line, version)) in models.iter_mut().zip(&named) {
        let mut same = named.iter().filter(|(other, _)| other == line);
        model.is_older = same.any(|(_, other)| other > version);
    }
}

fn read(name: &str) -> (Vec<String>, Vec<u64>) {
    let name = name.to_lowercase();
    let bare = name.split(" (").next().unwrap_or_default();
    let (mut line, mut version) = (vec![], vec![]);
    for word in bare.split([' ', '-']) {
        let numbers: Result<Vec<u64>, _> = word.split('.').map(str::parse).collect();
        match numbers {
            Ok(numbers) => version.extend(numbers),
            Err(_) => line.push(word.to_owned()),
        }
    }
    (line, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn older(names: &[&str]) -> Vec<String> {
        let model = |name: &&str| Model {
            id: name.to_lowercase(),
            name: (*name).to_owned(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            is_older: false,
        };
        let mut models: Vec<_> = names.iter().map(model).collect();
        mark_older_by_name(&mut models);
        let older = models.into_iter().filter(|model| model.is_older);
        older.map(|model| model.name).collect()
    }

    #[test]
    fn all_but_the_newest_of_each_line_are_older() {
        let older = older(&[
            "Default (recommended)",
            "Fable 5.2",
            "Opus 5.5",
            "Haiku 5.5",
            "Opus 5",
            "Fable 5",
            "Opus 4.8",
            "monaka-lune",
        ]);
        assert_eq!(older, ["Opus 5", "Fable 5", "Opus 4.8"]);
    }

    #[test]
    fn a_variant_is_a_line_of_its_own_and_a_note_isnt() {
        let older = older(&[
            "GPT-5.9",
            "GPT-5.10",
            "GPT-5.9-Codex",
            "GPT-5.9-Codex-Mini",
            "Opus 5.5",
            "Opus 5.5 (1M context)",
            "Opus 5 (1M context)",
        ]);
        assert_eq!(older, ["GPT-5.9", "Opus 5 (1M context)"]);
    }
}
