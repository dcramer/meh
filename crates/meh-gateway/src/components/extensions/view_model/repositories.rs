use super::{
    super::repositories::{Entry, trouble},
    ExtensionSummary, ExtensionViewModel, MAX_NAME_LEN, button,
    prompts::repository_url,
    status_text, truncate_single_line,
};
use meh_link::api::{
    background_jobs::{JobKey, JobKind},
    extensions::{
        RemoveRepository,
        view_model::{Button, ExtensionAction, ExtensionRow, Repository, StatusBadge, Tone},
    },
    permissions::Question,
};
use meh_link::copy::sentence;
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, own_id},
    formatting,
};
use std::collections::BTreeSet;

const EMPTY_REPOSITORIES_HINT: &str = "Add a GitHub repository to get more extensions.";

pub(super) fn repositories_summary(all: &[Repository]) -> StatusBadge {
    if all.is_empty() {
        return status_text(Tone::Note, EMPTY_REPOSITORIES_HINT);
    }
    let unreadable = all
        .iter()
        .find(|repo| repo.says.as_ref().is_some_and(|s| s.tone == Tone::NeedsYou));
    if let Some(repo) = unreadable {
        return status_text(Tone::NeedsYou, format!("Couldn't read {}", repo.name));
    }
    let names: Vec<_> = all.iter().map(|repo| repo.name.as_str()).collect();
    status_text(Tone::Note, names.join(", "))
}

pub(super) fn row_id(repository: &str, extension: &str) -> String {
    format!("{repository}:{extension}")
}

fn format_count(count: usize, noun: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("1 {noun}")),
        _ => Some(format!("{count} {noun}s")),
    }
}

impl ExtensionViewModel {
    pub(super) fn source_repository(&self, extension: &str) -> Option<String> {
        let kept = self.index.state.extensions.get(extension)?;
        Some(kept.source.as_ref()?.repository.clone())
    }

    pub(super) fn unusable_rows(&self) -> impl Iterator<Item = ExtensionRow> {
        let catalogs = self.catalogs.values();
        catalogs.flat_map(|catalog| {
            let entries = catalog.entries.iter().filter_map(|entry| {
                let why = entry.unusable.as_ref()?;
                let is_installed_from_catalog = || {
                    let kept = self.index.state.extensions.get(&own_id(&entry.name))?;
                    Some(kept.source.as_ref()?.id == catalog.id)
                };
                let already_listed = is_installed_from_catalog() == Some(true);
                (!already_listed).then(|| ExtensionRow {
                    id: row_id(&catalog.name, &entry.folder),
                    name: truncate_single_line(&entry.title, MAX_NAME_LEN),
                    icon: entry
                        .icon
                        .clone()
                        .unwrap_or_else(|| meh_proto::icons::UNKNOWN.to_owned()),
                    repository: Some(catalog.name.clone()),
                    says: if entry.needs_a_newer_meh {
                        super::Compatibility::NeedsNewerMeh.status_message()
                    } else {
                        Some(status_text(Tone::Failed, why))
                    },
                    ..ExtensionRow::default()
                })
            });
            entries.collect::<Vec<_>>()
        })
    }

    pub(super) fn update_blocked_reason(
        &self,
        id: ExtensionId,
        kept: &InstalledExtension,
    ) -> Option<String> {
        let source = kept.source.as_ref()?;
        let mut catalogs = self.catalogs.iter();
        let (repository, catalog) = catalogs.find(|(_, catalog)| catalog.id == source.id)?;
        let name = &catalog.name;
        if let Some(why) = trouble(&self.work, repository) {
            return Some(format!("{name} couldn't be read: {why}"));
        }
        match catalog.entry(id.as_str()) {
            None => Some(format!("Removed from {name}, so it no longer gets updates")),
            Some(Entry {
                unusable: Some(why),
                ..
            }) => Some(format!("The latest version can't be used: {why}")),
            Some(_) => None,
        }
    }

    pub(super) fn repository_items(&self) -> Vec<Repository> {
        let all = self.skills.iter().map(|(repository, skills)| {
            let catalog = self.catalogs.get(repository);
            let entries = catalog.map_or(0, |catalog| catalog.entries.len());
            let contents: Vec<_> = [
                format_count(entries, "extension"),
                format_count(*skills, "skill"),
            ]
            .into_iter()
            .flatten()
            .collect();
            let name = catalog.map_or(repository, |catalog| &catalog.name);
            let for_skills = JobKey::new(JobKind::Skills, repository);
            let for_skills = self.work.get(&for_skills);
            let error = trouble(&self.work, repository);
            let error = error.or_else(|| for_skills?.trouble.as_ref());
            let has_skills_to_read = self.index.state.skills.contains_key(repository)
                && for_skills.is_none_or(|its| its.last_ms.is_none());
            let is_found = !contents.is_empty() || !has_skills_to_read;
            let catalog = catalog.filter(|_| is_found);
            Repository {
                repository: repository.clone(),
                name: name.clone(),
                url: repository_url(name),
                extensions: entries as u64,
                skills: *skills as u64,
                says: match (error, catalog) {
                    (Some(why), _) => Some(status_text(Tone::NeedsYou, sentence(why))),
                    (None, None) => Some(status_text(Tone::Working, "Looking")),
                    (None, Some(_)) => None,
                },
                about: match (contents.is_empty(), catalog) {
                    (true, Some(_)) => "No skills or extensions".to_owned(),
                    _ => contents.join(", "),
                },
                remove: self.if_admin(self.remove_repository_button(repository, name)),
            }
        });
        all.collect()
    }

    fn repository_extensions(&self, repository: &str) -> BTreeSet<String> {
        let id = self.catalogs.get(repository).map(|catalog| catalog.id);
        super::offered::its_extensions(&self.index.state, id, repository)
    }

    fn remove_repository_button(&self, repository: &str, name: &str) -> Button {
        let extensions = self.repository_extensions(repository);
        let named = extensions.iter().filter_map(|id| {
            let kept = self.index.state.extensions.get(id)?;
            Some(ExtensionSummary::from_kept(id, kept).name)
        });
        let named: Vec<_> = named.collect();
        let skills = self.skills.get(repository).copied().unwrap_or_default();
        let text = match (&named[..], skills) {
            ([], 0) => "You aren't using anything from this repository.".to_owned(),
            ([], _) => "This also removes its skills.".to_owned(),
            ([_], 0) => format!(
                "This also removes {}, with its sign-in and notes.",
                named[0]
            ),
            (_, 0) => format!(
                "This also removes {}, with their sign-ins and notes.",
                formatting::all(&named)
            ),
            _ => format!(
                "This also removes {} and the repository's skills from all your devices, with their sign-ins and notes.",
                named.join(", ")
            ),
        };
        let asks = Question {
            title: format!("Remove {name}?"),
            text,
            button: "Remove repository".to_owned(),
            ..Question::default()
        };
        let does = ExtensionAction::RemovesRepository(RemoveRepository {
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
    use super::{super::super::repositories::Catalog, *};
    use meh_link::api::{Index, background_jobs::JobStatus};
    use std::sync::Arc;

    #[test]
    fn a_repository_says_why_its_skills_cant_be_read() {
        let mut model = ExtensionViewModel::with_offers(Index::default(), vec![], vec![], false);
        model.skills.insert("acme/big".into(), 0);
        let catalog = Arc::new(Catalog::default());
        model.catalogs.insert("acme/big".into(), catalog);
        let says = |model: &ExtensionViewModel| model.repository_items().remove(0).says;
        assert_eq!(says(&model), None);
        let listed = meh_link::shared::Skills::default();
        model.index.state.skills.insert("acme/big".into(), listed);
        let looking = status_text(Tone::Working, "Looking");
        assert_eq!(says(&model), Some(looking), "its skills aren't read yet");
        model.skills.insert("acme/big".into(), 2);
        assert_eq!(says(&model), None);
        assert_eq!(model.repository_items()[0].skills, 2);
        let why = JobStatus {
            trouble: Some("its skills are bigger than 32 MB".into()),
            ..JobStatus::default()
        };
        let key = JobKey::new(JobKind::Skills, "acme/big");
        model.work.insert(key, why);
        let words = "Its skills are bigger than 32 MB.";
        assert_eq!(says(&model), Some(status_text(Tone::NeedsYou, words)));
    }

    #[test]
    fn unreadable_repository_takes_priority_over_loading_in_summary() {
        let repo = |name: &str, tone| Repository {
            name: name.into(),
            says: Some(StatusBadge {
                tone,
                ..StatusBadge::default()
            }),
            ..Repository::default()
        };
        let mut all = [repo("a/one", Tone::Working), repo("b/two", Tone::NeedsYou)];
        assert_eq!(
            repositories_summary(&all),
            status_text(Tone::NeedsYou, "Couldn't read b/two")
        );
        all[1].says = None;
        assert_eq!(
            repositories_summary(&all),
            status_text(Tone::Note, "a/one, b/two")
        );
        assert_eq!(
            repositories_summary(&[]),
            status_text(Tone::Note, EMPTY_REPOSITORIES_HINT)
        );
    }
}
