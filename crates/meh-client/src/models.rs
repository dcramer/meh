use meh_proto::profile::Model;

const SHORT: usize = 6;
const MOST_UP_FRONT: usize = 8;

pub fn newest_and_older(models: &[Model]) -> (Vec<&Model>, Vec<&Model>) {
    if models.len() <= SHORT {
        return (models.iter().collect(), vec![]);
    }
    let named: Vec<_> = models.iter().map(|model| read(&model.name)).collect();
    let is_newest = |(line, version): &(Vec<String>, Vec<u64>)| {
        let same = named.iter().filter(|(other, _)| other == line);
        same.map(|(_, other)| other).all(|other| other <= version)
    };
    let mut room = MOST_UP_FRONT;
    let (newest, older): (Vec<_>, Vec<_>) = models.iter().zip(&named).partition(|(_, named)| {
        let fits = room > 0 && is_newest(named);
        room -= usize::from(fits);
        fits
    });
    let only = |all: Vec<(_, _)>| all.into_iter().map(|(model, _)| model).collect();
    (only(newest), only(older))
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

    fn split(names: &[&str]) -> (Vec<String>, Vec<String>) {
        let models: Vec<_> = names
            .iter()
            .map(|name| Model {
                id: name.to_lowercase(),
                name: (*name).to_owned(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: false,
            })
            .collect();
        let (newest, older) = newest_and_older(&models);
        let names = |all: Vec<&Model>| all.into_iter().map(|model| model.name.clone()).collect();
        (names(newest), names(older))
    }

    #[test]
    fn only_the_newest_of_each_line_is_up_front() {
        let (newest, older) = split(&[
            "Default (recommended)",
            "Fable 5.2",
            "Opus 5.5",
            "Haiku 5.5",
            "Opus 5",
            "Fable 5",
            "Opus 4.8",
            "monaka-lune",
        ]);
        let front = [
            "Default (recommended)",
            "Fable 5.2",
            "Opus 5.5",
            "Haiku 5.5",
            "monaka-lune",
        ];
        assert_eq!(newest, front);
        assert_eq!(older, ["Opus 5", "Fable 5", "Opus 4.8"]);
    }

    #[test]
    fn what_doesnt_fit_up_front_is_with_the_older_ones() {
        let names: Vec<_> = ('a'..='k').map(|name| name.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let (newest, older) = split(&names);
        assert_eq!(newest, names[..8]);
        assert_eq!(older, names[8..]);
    }

    #[test]
    fn a_variant_is_a_line_of_its_own_and_a_note_isnt() {
        let (newest, older) = split(&[
            "GPT-5.9",
            "GPT-5.10",
            "GPT-5.9-Codex",
            "GPT-5.9-Codex-Mini",
            "Opus 5.5",
            "Opus 5.5 (1M context)",
            "Opus 5 (1M context)",
        ]);
        let front = [
            "GPT-5.10",
            "GPT-5.9-Codex",
            "GPT-5.9-Codex-Mini",
            "Opus 5.5",
            "Opus 5.5 (1M context)",
        ];
        assert_eq!(newest, front);
        assert_eq!(older, ["GPT-5.9", "Opus 5 (1M context)"]);
    }

    #[test]
    fn a_short_list_stays_whole() {
        let names = ["Opus 5.5", "Opus 5", "Opus 4.8"];
        assert_eq!(split(&names), (names.map(str::to_owned).to_vec(), vec![]));
    }
}
