use crate::words;
use meh_link::{
    api::{
        Index,
        projects::{ConfirmRepository, RefuseRepository},
    },
    shared::same_remote,
};
use meh_proto::{
    id::{DeviceId, ProjectId},
    pr::github_repository,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub project: ProjectId,
    pub had_by: Option<ProjectId>,
    remote: String,
    say_so: Vec<(DeviceId, String)>,
}

pub fn questions(index: &Index) -> Vec<Question> {
    let mut all: Vec<Question> = vec![];
    for one in &index.repositories_to_confirm {
        let says = (one.device, one.remote.clone());
        let is_it = |its: &&mut Question| {
            its.project == one.project && same_remote(&its.remote, &one.remote)
        };
        match all.iter_mut().find(is_it) {
            Some(its) => its.say_so.push(says),
            None => all.push(Question {
                project: one.project,
                had_by: one.had_by,
                remote: one.remote.clone(),
                say_so: vec![says],
            }),
        }
    }
    all
}

pub fn question(index: &Index, project: ProjectId) -> Option<Question> {
    let mut all = questions(index).into_iter();
    all.find(|question| question.project == project)
}

impl Question {
    pub fn repository(&self) -> String {
        github_repository(&self.remote).unwrap_or_else(|| self.remote.clone())
    }

    pub fn words(&self) -> String {
        format!("Is this {}?", self.repository())
    }

    pub fn detail(&self, index: &Index) -> String {
        let name = |(device, _): &(DeviceId, String)| index.state.device_name(*device);
        let who: Vec<_> = self.say_so.iter().map(name).collect();
        let say = if who.len() == 1 { "says" } else { "say" };
        let says = format!("{} {say} so", words::all(&who));
        let other = self.had_by.and_then(|id| index.state.projects.get(&id));
        let Some(other) = other else {
            return says;
        };
        let group = other.group.as_ref();
        let within = group.map(|group| format!(" in {group}"));
        let within = within.unwrap_or_default();
        format!("{says}, but {}{within} has it already", other.name)
    }

    pub fn yes(&self) -> ConfirmRepository {
        ConfirmRepository {
            project: self.project,
            remote: self.remote.clone(),
        }
    }

    pub fn no(&self) -> Vec<RefuseRepository> {
        let refuses = |(device, remote): &(DeviceId, String)| RefuseRepository {
            project: self.project,
            device: *device,
            remote: remote.clone(),
        };
        self.say_so.iter().map(refuses).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::projects::RepositoryToConfirm,
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Project},
    };

    struct Known {
        index: Index,
        devices: [DeviceId; 2],
        project: ProjectId,
    }

    impl Known {
        fn new() -> Self {
            let mut index = Index::default();
            let devices = [("atlas", 1), ("studio", 2)].map(|(name, at)| {
                let id = DeviceId::made_at(at);
                let key = DeviceKey::generate().public();
                let device = Device::new(name.into(), DeviceKind::Computer, key);
                index.state.devices.insert(id, device);
                id
            });
            Self {
                index,
                devices,
                project: ProjectId::made_at(1),
            }
        }

        fn says(&mut self, device: usize, remote: &str, had_by: Option<ProjectId>) {
            let its = RepositoryToConfirm {
                project: self.project,
                device: self.devices[device],
                remote: remote.into(),
                had_by,
            };
            self.index.repositories_to_confirm.push(its);
        }
    }

    #[test]
    fn devices_that_say_the_same_are_one_question_and_no_answers_each() {
        let mut known = Known::new();
        assert_eq!(question(&known.index, known.project), None);
        let [https, ssh] = ["https://github.com/acme/web", "git@github.com:acme/web.git"];
        known.says(0, https, None);
        known.says(1, ssh, None);
        let all = questions(&known.index);
        let [one] = &all[..] else {
            panic!("{all:?}");
        };
        assert_eq!(one.words(), "Is this acme/web?");
        assert_eq!(one.detail(&known.index), "atlas and studio say so");
        assert_eq!(one.yes().remote, https);
        let no = one.no().into_iter().map(|no| (no.device, no.remote));
        let both = known
            .devices
            .into_iter()
            .zip([https, ssh].map(str::to_owned));
        assert_eq!(no.collect::<Vec<_>>(), both.collect::<Vec<_>>());
    }

    #[test]
    fn it_names_the_project_that_has_it_and_all_of_an_address_that_isnt_githubs() {
        let mut known = Known::new();
        let other = ProjectId::made_at(2);
        let site = Project {
            name: "site".into(),
            group: Some("Client".into()),
            ..Project::default()
        };
        known.index.state.projects.insert(other, site);
        let elsewhere = "https://github.com.evil.example/acme/web";
        known.says(0, elsewhere, Some(other));
        let one = question(&known.index, known.project).unwrap();
        assert_eq!(one.words(), format!("Is this {elsewhere}?"));
        let detail = "atlas says so, but site in Client has it already";
        assert_eq!(one.detail(&known.index), detail);
    }
}
