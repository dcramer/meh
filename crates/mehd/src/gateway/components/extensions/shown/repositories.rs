use super::{
    super::repositories::{Entry, trouble},
    LONGEST_NAME, Listed, Shown,
    asking::repository_url,
    button, in_one_line, says,
};
use meh_link::api::extensions::{
    RemoveRepository,
    shown::{Button, Does, Question, Repository, Row, Says, Tone},
};
use meh_proto::{
    extension::{ExtensionId, Kept, own_id},
    words,
};
use std::collections::BTreeSet;

const EMPTY: &str = "Add a GitHub repository to get more extensions.";

pub(super) fn summary(all: &[Repository]) -> Says {
    if all.is_empty() {
        return says(Tone::Note, EMPTY);
    }
    let unreadable = all
        .iter()
        .find(|it| it.says.as_ref().is_some_and(|it| it.tone == Tone::NeedsYou));
    if let Some(it) = unreadable {
        return says(Tone::NeedsYou, format!("Couldn't read {}", it.name));
    }
    let names: Vec<_> = all.iter().map(|it| it.name.as_str()).collect();
    says(Tone::Note, names.join(", "))
}

pub(super) fn row_id(repository: &str, extension: &str) -> String {
    format!("{repository}:{extension}")
}

fn count(how_many: usize, what: &str) -> Option<String> {
    match how_many {
        0 => None,
        1 => Some(format!("1 {what}")),
        _ => Some(format!("{how_many} {what}s")),
    }
}

impl Shown {
    pub(super) fn repository_of(&self, extension: &str) -> Option<String> {
        let kept = self.index.state.extensions.get(extension)?;
        Some(kept.source.as_ref()?.repository.clone())
    }

    pub(super) fn unusable(&self) -> impl Iterator<Item = Row> {
        let catalogs = self.catalogs.values();
        catalogs.flat_map(|catalog| {
            let entries = catalog.entries.iter().filter_map(|entry| {
                let why = entry.unusable.as_ref()?;
                let is_kept = || {
                    let kept = self.index.state.extensions.get(&own_id(&entry.name))?;
                    Some(kept.source.as_ref()?.id == catalog.id)
                };
                let is_listed_already = is_kept() == Some(true);
                (!is_listed_already).then(|| Row {
                    id: row_id(&catalog.name, &entry.folder),
                    name: in_one_line(&entry.title, LONGEST_NAME),
                    icon: entry.icon.clone().unwrap_or_else(|| "puzzle".to_owned()),
                    repository: Some(catalog.name.clone()),
                    says: if entry.needs_a_newer_meh {
                        super::Stands::NeedsANewerMeh.why_idle()
                    } else {
                        Some(says(Tone::Failed, why))
                    },
                    ..Row::default()
                })
            });
            entries.collect::<Vec<_>>()
        })
    }

    pub(super) fn why_it_isnt_updated(&self, id: ExtensionId, kept: &Kept) -> Option<String> {
        let source = kept.source.as_ref()?;
        let mut catalogs = self.catalogs.iter();
        let (repository, catalog) = catalogs.find(|(_, its)| its.id == source.id)?;
        let name = &catalog.name;
        if let Some(why) = trouble(&self.work, repository) {
            return Some(format!("{name} couldn't be read: {why}"));
        }
        match catalog.entry(id.as_str()) {
            None => Some(format!(
                "It's gone from {name}, so it isn't updated any more"
            )),
            Some(Entry {
                unusable: Some(why),
                ..
            }) => Some(format!("Its newest version can't be used: {why}")),
            Some(_) => None,
        }
    }

    pub(super) fn repositories(&self) -> Vec<Repository> {
        let all = self.skills.iter().map(|(repository, skills)| {
            let catalog = self.catalogs.get(repository);
            let entries = catalog.map_or(0, |its| its.entries.len());
            let brings: Vec<_> = [count(entries, "extension"), count(*skills, "skill")]
                .into_iter()
                .flatten()
                .collect();
            let name = catalog.map_or(repository, |its| &its.name);
            let trouble = trouble(&self.work, repository);
            Repository {
                repository: repository.clone(),
                name: name.clone(),
                url: repository_url(name),
                says: match (trouble, catalog) {
                    (Some(why), _) => Some(says(Tone::NeedsYou, why)),
                    (None, None) => Some(says(Tone::Working, "Looking")),
                    (None, Some(_)) => None,
                },
                about: match (brings.is_empty(), catalog) {
                    (true, Some(_)) => "Nothing for meh in it".to_owned(),
                    _ => brings.join(", "),
                },
                remove: self.if_it_may(self.removes_repository(repository, name)),
            }
        });
        all.collect()
    }

    fn its_extensions(&self, repository: &str) -> BTreeSet<String> {
        let id = self.catalogs.get(repository).map(|its| its.id);
        super::offered::its_extensions(&self.index.state, id, repository)
    }

    fn removes_repository(&self, repository: &str, name: &str) -> Button {
        let extensions = self.its_extensions(repository);
        let named = extensions.iter().filter_map(|id| {
            let kept = self.index.state.extensions.get(id)?;
            Some(Listed::of(id, kept).name)
        });
        let named: Vec<_> = named.collect();
        let skills = self.skills.get(repository).copied().unwrap_or_default();
        let goes = match (&named[..], skills) {
            ([], 0) => "Nothing you use is from it.".to_owned(),
            ([], _) => "Its skills go too.".to_owned(),
            ([_], 0) => format!("{} goes too, with its sign-in and notes.", named[0]),
            (_, 0) => format!(
                "{} go too, with their sign-ins and notes.",
                words::all(&named)
            ),
            _ => format!(
                "{} and its skills go too, on all your devices. So do their sign-ins and notes.",
                named.join(", ")
            ),
        };
        let asks = Question {
            title: format!("Remove {name}?"),
            text: goes,
            button: "Remove repository".to_owned(),
            ..Question::default()
        };
        let does = Does::RemovesRepository(RemoveRepository {
            repository: repository.to_owned(),
            extensions,
        });
        Button {
            asks: Some(asks),
            ..button("Remove", format!("Remove {name}"), does)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_still_loading_doesnt_hide_one_that_cant_be_read() {
        let repository = |name: &str, tone| Repository {
            name: name.into(),
            says: Some(Says {
                tone,
                ..Says::default()
            }),
            ..Repository::default()
        };
        let mut all = [
            repository("a/one", Tone::Working),
            repository("b/two", Tone::NeedsYou),
        ];
        assert_eq!(summary(&all), says(Tone::NeedsYou, "Couldn't read b/two"));
        all[1].says = None;
        assert_eq!(summary(&all), says(Tone::Note, "a/one, b/two"));
        assert_eq!(summary(&[]), says(Tone::Note, EMPTY));
    }
}
