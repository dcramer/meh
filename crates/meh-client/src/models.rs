use meh_proto::profile::Model;

const SHORT: usize = 6;
const MOST_UP_FRONT: usize = 8;

pub fn up_front_and_more(models: &[Model]) -> (Vec<&Model>, Vec<&Model>) {
    if models.len() <= SHORT {
        return (models.iter().collect(), vec![]);
    }
    let mut room = MOST_UP_FRONT;
    models.iter().partition(|model| {
        let fits = room > 0 && !model.is_older;
        room -= usize::from(fits);
        fits
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(names: &[&str], is_older: impl Fn(&str) -> bool) -> [Vec<String>; 2] {
        let model = |name: &&str| Model {
            id: name.to_lowercase(),
            name: (*name).to_owned(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            is_older: is_older(name),
        };
        let models: Vec<_> = names.iter().map(model).collect();
        let (front, more) = up_front_and_more(&models);
        [front, more].map(|all| all.into_iter().map(|model| model.name.clone()).collect())
    }

    #[test]
    fn what_its_agent_calls_older_isnt_up_front() {
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let [front, more] = split(&names, |name| ["b", "g"].contains(&name));
        assert_eq!(front, ["a", "c", "d", "e", "f"]);
        assert_eq!(more, ["b", "g"]);
    }

    #[test]
    fn every_model_is_somewhere_also_from_a_mehd_that_doesnt_say_whats_older() {
        let names: Vec<_> = ('a'..='k').map(|name| name.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let [front, more] = split(&names, |_| false);
        assert_eq!(front, names[..8]);
        assert_eq!(more, names[8..]);
    }

    #[test]
    fn a_short_list_stays_whole() {
        let names = ["Opus 5.5", "Opus 5", "Opus 4.8"];
        let [front, more] = split(&names, |name| name != "Opus 5.5");
        assert_eq!(front, names);
        assert!(more.is_empty());
    }
}
